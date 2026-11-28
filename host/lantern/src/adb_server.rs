//! Keeps the adb server out of lanternd's systemd unit.
//!
//! `lanternd.service` has no `KillMode`, so systemd's default (`control-group`) applies: a
//! stop kills every process in the unit's control group. The first adb client that finds no
//! server starts one as its own child; when that client is lanternd's `adb track-devices`, the
//! server lands in lanternd's control group and every lanternd stop ends it (with every other
//! tool's connection to the phones). Measured on the PC these rules are written for:
//!
//! - `systemd-run --user --scope --quiet --collect <cmd>` run from inside a user service puts
//!   a daemonised child into its own `run-….scope` under `app.slice`, outside the caller's
//!   unit; the scope goes away with its last process.
//! - lanternd's environment has `SYSTEMD_EXEC_PID` equal to its `MainPID`; a shell started by
//!   another service inherits a `SYSTEMD_EXEC_PID` that is not its own pid.
//! - adb (37.0.1) with `ADB_SERVER_SOCKET=tcp:127.0.0.1:<port>` and no server prints
//!   `* cannot start server on remote host` and exits 1 without starting anything (adb treats
//!   only an empty host or `localhost` as local); after a version mismatch with a running
//!   server it kills that server and again cannot start its own.
//!
//! So lanternd, only when it is its unit's main process ([`manage`], called once by the
//! daemon), starts a missing server itself through `systemd-run --scope` ([`ensure`], before
//! every `track-devices` client) and gives every adb client it runs the loopback address
//! ([`apply`]), from which no client can start a server. Every other `lantern` command, and a
//! lanternd run by hand or by a test, changes nothing.

use std::ffi::{OsStr, OsString};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// adb's own default server port.
pub const DEFAULT_PORT: u16 = 5037;
/// Bound on the connect that tells whether a server listens.
pub const PROBE_LIMIT: Duration = Duration::from_millis(500);
/// Bound on one `start-server` (through `systemd-run` or not); the starter is killed past it.
pub const START_LIMIT: Duration = Duration::from_secs(15);

/// Whether lanternd looks after the adb server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Nothing is changed: adb calls run with the environment as it is.
    Unmanaged,
    /// lanternd starts a missing server on `port` in a scope of its own, and its adb clients
    /// name `127.0.0.1:<port>`.
    Managed { port: u16 },
}

/// What `decide` reads (a value, so tests need not touch the process env). Empty = unset.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `SYSTEMD_EXEC_PID`.
    pub exec_pid: Option<OsString>,
    /// `std::process::id()`.
    pub pid: u32,
    /// `ADB_SERVER_SOCKET`.
    pub server_socket: Option<OsString>,
    /// `ANDROID_ADB_SERVER_PORT`.
    pub server_port: Option<OsString>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Self {
            exec_pid: var("SYSTEMD_EXEC_PID"),
            pid: std::process::id(),
            server_socket: var("ADB_SERVER_SOCKET"),
            server_port: var("ANDROID_ADB_SERVER_PORT"),
        }
    }
}

/// A set, non-empty value as text.
fn text(value: &Option<OsString>) -> Option<&str> {
    value
        .as_deref()
        .and_then(OsStr::to_str)
        .filter(|text| !text.is_empty())
}

/// Managed only as the unit's main process (`SYSTEMD_EXEC_PID` is this process's pid) and only
/// without an `ADB_SERVER_SOCKET` of his own. The port is `ANDROID_ADB_SERVER_PORT` when that
/// is a port number, else 5037.
pub fn decide(env: &Env) -> Policy {
    if env.server_socket.as_ref().is_some_and(|s| !s.is_empty()) {
        return Policy::Unmanaged;
    }
    let main = text(&env.exec_pid).and_then(|pid| pid.parse::<u32>().ok());
    if main != Some(env.pid) {
        return Policy::Unmanaged;
    }
    let port = text(&env.server_port)
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(DEFAULT_PORT);
    Policy::Managed { port }
}

static POLICY: OnceLock<Policy> = OnceLock::new();

/// The daemon only, once at its start: stores [`decide`]`(env)` for [`policy`] (a second call
/// keeps the first answer) and returns it.
pub fn manage(env: &Env) -> Policy {
    *POLICY.get_or_init(|| {
        let policy = decide(env);
        if let Policy::Managed { port } = policy {
            tracing::info!("adb server: managed port={port}");
        }
        policy
    })
}

/// What [`manage`] stored; `Unmanaged` before it (every command but the daemon).
pub fn policy() -> Policy {
    POLICY.get().copied().unwrap_or(Policy::Unmanaged)
}

/// The `ADB_SERVER_SOCKET` an adb client of a managed lanternd gets: a loopback address, which
/// adb treats as a remote host and so never starts a server for.
pub fn client_socket(policy: Policy) -> Option<String> {
    match policy {
        Policy::Managed { port } => Some(format!("tcp:127.0.0.1:{port}")),
        Policy::Unmanaged => None,
    }
}

/// Gives an adb client the server address when lanternd manages the server; else leaves
/// `command` alone.
pub fn apply(command: &mut tokio::process::Command) {
    if let Some(socket) = client_socket(policy()) {
        command.env("ADB_SERVER_SOCKET", socket);
    }
}

/// [`apply`] for a blocking command.
pub fn apply_std(command: &mut std::process::Command) {
    if let Some(socket) = client_socket(policy()) {
        command.env("ADB_SERVER_SOCKET", socket);
    }
}

/// `systemd-run --user --scope … -- <adb> -P <port> start-server`: the server adb forks
/// stays in the new scope, outside lanternd's unit.
pub fn scope_argv(adb: &OsStr, port: u16) -> Vec<OsString> {
    let mut argv: Vec<OsString> = [
        "systemd-run",
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--description=adb server (started by Lantern)",
        "--",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    argv.push(adb.to_owned());
    argv.extend(start_argv(port));
    argv
}

/// `-P <port> start-server`.
fn start_argv(port: u16) -> [OsString; 3] {
    ["-P".into(), port.to_string().into(), "start-server".into()]
}

/// What [`ensure`] found or did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ensured {
    /// lanternd does not manage the server: nothing was checked.
    Unmanaged,
    /// A server listens on the port.
    Present,
    /// Started through `systemd-run`, outside lanternd's unit.
    Started,
    /// `systemd-run` failed; started by adb directly, inside lanternd's unit.
    StartedInUnit,
    /// No server could be started.
    Failed,
}

/// The "inside lanternd's unit" warning is out for this stretch of `systemd-run` failures.
static IN_UNIT_WARNED: AtomicBool = AtomicBool::new(false);
/// The "could not be started" warning is out for this stretch of failed starts.
static FAILED_WARNED: AtomicBool = AtomicBool::new(false);

/// Before an adb client of a managed lanternd: starts the server on its port if none listens,
/// in a scope of its own, else (systemd-run missing, failing or too slow) by adb directly.
pub async fn ensure(adb: &OsStr) -> Ensured {
    let Policy::Managed { port } = policy() else {
        return Ensured::Unmanaged;
    };
    if listening(port).await {
        return Ensured::Present;
    }
    if start(&scope_argv(adb, port)).await {
        IN_UNIT_WARNED.store(false, Ordering::Relaxed);
        FAILED_WARNED.store(false, Ordering::Relaxed);
        tracing::info!(port, "adb server started outside lanternd's unit");
        return Ensured::Started;
    }
    let mut direct = vec![adb.to_owned()];
    direct.extend(start_argv(port));
    if start(&direct).await {
        FAILED_WARNED.store(false, Ordering::Relaxed);
        if !IN_UNIT_WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                port,
                "adb server started inside lanternd's unit (systemd-run failed); a lanternd stop ends it"
            );
        }
        return Ensured::StartedInUnit;
    }
    if !FAILED_WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(port, "adb server could not be started");
    }
    Ensured::Failed
}

/// Whether something accepts a connection on `127.0.0.1:<port>` within [`PROBE_LIMIT`].
async fn listening(port: u16) -> bool {
    matches!(
        tokio::time::timeout(
            PROBE_LIMIT,
            tokio::net::TcpStream::connect(("127.0.0.1", port))
        )
        .await,
        Ok(Ok(_))
    )
}

/// Runs `argv` (no stdio, no `ADB_SERVER_SOCKET`: a start-server must not be pointed at a
/// remote host) and tells whether it exited 0 within [`START_LIMIT`]. Past the limit, or when
/// the caller's future is dropped, it is killed.
async fn start(argv: &[OsString]) -> bool {
    let Some((program, args)) = argv.split_first() else {
        return false;
    };
    let child = tokio::process::Command::new(program)
        .args(args)
        .env_remove("ADB_SERVER_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(%error, program = %program.to_string_lossy(), "could not run");
            return false;
        }
    };
    match tokio::time::timeout(START_LIMIT, child.wait()).await {
        Ok(Ok(status)) => status.success(),
        Ok(Err(_)) => false,
        Err(_) => {
            tracing::debug!(program = %program.to_string_lossy(), "timed out; killed");
            let _ = child.start_kill();
            let _ = child.wait().await;
            false
        }
    }
}

#[cfg(test)]
#[path = "adb_server_tests.rs"]
mod tests;
