use std::collections::BTreeSet;
use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use futures_core::Stream;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::timeout;

/// Bound on short adb calls (shell queries, forward add/remove).
pub const ADB_CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on `adb push` of the helper jar.
pub const ADB_PUSH_TIMEOUT: Duration = Duration::from_secs(60);
/// Bound on the synchronous forward removal done from `Drop` (cancelled start / dropped session).
pub const ADB_DROP_TIMEOUT: Duration = Duration::from_secs(2);
/// Bound on `pm install` / `pm uninstall` (package verification can take a while).
pub const ADB_INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// A shell command's exit status and its stdout and stderr together (`pm` reports failures on
/// either, depending on the failure).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellOutput {
    pub success: bool,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Adb {
    /// `None`: the adb [`crate::adb_locate::program`] finds at each spawn.
    program: Option<OsString>,
    serial: String,
}

impl Adb {
    /// Runs the adb `adb_locate` finds (`LANTERN_ADB`, PATH, then fixed fallbacks), looked up
    /// again at every spawn.
    pub fn new(serial: impl Into<String>) -> Self {
        Self {
            program: None,
            serial: serial.into(),
        }
    }

    /// Uses `program` instead of the located adb (tests substitute a recording fake).
    pub fn with_program(program: impl Into<OsString>, serial: impl Into<String>) -> Self {
        Self {
            program: Some(program.into()),
            serial: serial.into(),
        }
    }

    fn program(&self) -> OsString {
        self.program
            .clone()
            .unwrap_or_else(crate::adb_locate::program)
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    fn command(&self) -> Command {
        let mut command = Command::new(self.program());
        command
            .arg("-s")
            .arg(&self.serial)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        crate::adb_server::apply(&mut command);
        command
    }

    /// Runs one adb invocation with a hard deadline; the child is killed on timeout or when the
    /// caller's future is dropped.
    async fn run(&self, mut command: Command, limit: Duration) -> Result<String> {
        let output = timeout(limit, command.output())
            .await
            .map_err(|_| anyhow!("adb -s {} timed out after {limit:?}", self.serial))?
            .context("run adb")?;
        if !output.status.success() {
            bail!(
                "adb -s {} failed ({}): {}",
                self.serial,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        String::from_utf8(output.stdout).context("adb output is not UTF-8")
    }

    pub async fn shell(&self, args: &[&str]) -> Result<String> {
        let mut command = self.command();
        command.arg("shell").args(args);
        self.run(command, ADB_CALL_TIMEOUT).await
    }

    /// Like [`Adb::shell`], but a failing command is not an error: its status and output are
    /// returned. Only a failure to run adb at all (spawn, deadline) is an error.
    pub async fn shell_output(&self, args: &[&str], limit: Duration) -> Result<ShellOutput> {
        let mut command = self.command();
        command.arg("shell").args(args);
        let output = timeout(limit, command.output())
            .await
            .map_err(|_| anyhow!("adb -s {} timed out after {limit:?}", self.serial))?
            .context("run adb")?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok(ShellOutput {
            success: output.status.success(),
            text,
        })
    }

    /// Pushes `bytes` to `remote` through a fresh, exclusively created host temp file named
    /// `<stem>-<pid>-<nonce>` (unique per call, so concurrent pushes never share one). The temp
    /// file is removed afterwards, also when the future is dropped mid-push.
    pub async fn push_bytes(&self, bytes: &[u8], stem: &str, remote: &str) -> Result<()> {
        let local = TempFile::create(stem, bytes)?;
        self.push(&local.0.to_string_lossy(), remote).await
    }

    pub async fn push(&self, local: &str, remote: &str) -> Result<()> {
        let mut command = self.command();
        command.arg("push").arg(local).arg(remote);
        self.run(command, ADB_PUSH_TIMEOUT).await.map(|_| ())
    }

    /// `adb forward tcp:0 localabstract:<name>`: adb picks a free local port and prints it, so
    /// no port is guessed (a port freed by a probe listener can be taken by another phone's
    /// start before adb binds it). Returns that port.
    pub async fn forward_any(&self, abstract_name: &str) -> Result<u16> {
        let mut command = self.command();
        command
            .arg("forward")
            .arg("tcp:0")
            .arg(format!("localabstract:{abstract_name}"));
        let out = self.run(command, ADB_CALL_TIMEOUT).await?;
        parse_forward_port(&out).with_context(|| {
            format!(
                "adb -s {} forward tcp:0 printed no port: {:?}",
                self.serial,
                out.trim()
            )
        })
    }

    pub async fn remove_forward(&self, local_tcp: u16) -> Result<()> {
        let mut command = self.command();
        command
            .arg("forward")
            .arg("--remove")
            .arg(format!("tcp:{local_tcp}"));
        self.run(command, ADB_CALL_TIMEOUT).await.map(|_| ())
    }

    /// Removes this serial's leftover `localabstract:lantern-*` forwards, which a daemon that was
    /// killed (SIGKILL, crash) could not remove itself. Best effort: failures are only logged.
    /// Call it before creating this session's forward.
    pub async fn remove_stale_lantern_forwards(&self) {
        let mut command = self.command();
        command.arg("forward").arg("--list");
        let list = match self.run(command, ADB_CALL_TIMEOUT).await {
            Ok(list) => list,
            Err(error) => {
                tracing::warn!(%error, "could not list adb forwards");
                return;
            }
        };
        for local in stale_lantern_forwards(&list, &self.serial) {
            let mut command = self.command();
            command.arg("forward").arg("--remove").arg(&local);
            match self.run(command, ADB_CALL_TIMEOUT).await {
                Ok(_) => tracing::info!(local, "removed stale lantern forward"),
                Err(error) => tracing::warn!(%error, local, "could not remove stale forward"),
            }
        }
    }

    /// Forward removal for `Drop` paths, which cannot await. Bounded by `ADB_DROP_TIMEOUT`; the
    /// adb client is killed if it has not finished by then.
    pub fn remove_forward_blocking(&self, local_tcp: u16) {
        let mut command = std::process::Command::new(self.program());
        command
            .arg("-s")
            .arg(&self.serial)
            .arg("forward")
            .arg("--remove")
            .arg(format!("tcp:{local_tcp}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::adb_server::apply_std(&mut command);
        let child = command.spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                tracing::warn!(%error, port = local_tcp, "could not spawn adb forward --remove");
                return;
            }
        };
        let deadline = std::time::Instant::now() + ADB_DROP_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    tracing::warn!(port = local_tcp, "adb forward --remove timed out; killed");
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
            }
        }
    }

    pub fn spawn_shell(&self, cmd: &str) -> Result<Child> {
        let child = self
            .command()
            .arg("shell")
            .arg(cmd)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("spawn adb shell")?;
        Ok(child)
    }
}

/// A host temp file, removed on drop.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn create(stem: &str, bytes: &[u8]) -> Result<Self> {
        use rand::RngCore;
        use std::io::Write;
        let mut nonce = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("{stem}-{}-{nonce}", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("create {}", path.display()))?;
        let temp = Self(path);
        file.write_all(bytes)
            .with_context(|| format!("write {}", temp.0.display()))?;
        Ok(temp)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The port `adb forward tcp:0 …` printed: its last line that is, trimmed, a number in
/// `1..=65535`. adb prints its server start-up lines (`* daemon started successfully`) first
/// when it had to start the server.
pub fn parse_forward_port(out: &str) -> Option<u16> {
    out.lines()
        .rev()
        .find_map(|line| line.trim().parse::<u16>().ok().filter(|port| *port != 0))
}

/// `adb devices` output (undo-setup picks the phone from it). Serial-less, like
/// `track-devices`; bounded by `limit`.
pub fn devices_text(limit: Duration) -> Result<String> {
    devices_text_with(crate::adb_locate::program(), limit)
}

/// [`devices_text`] with an explicit adb. Past `limit` the client is killed and reaped and an
/// error is returned. The exit status is not checked: the caller parses whatever was listed.
pub fn devices_text_with(program: impl AsRef<std::ffi::OsStr>, limit: Duration) -> Result<String> {
    use std::io::Read;
    let program = program.as_ref();
    let mut command = std::process::Command::new(program);
    command
        .arg("devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::adb_server::apply_std(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("run {} devices", program.to_string_lossy()))?;
    // Read on a thread so a full pipe can't stall the child, and a grandchild that keeps the
    // pipe open (a freshly started adb server) can't stall us past the deadline.
    let mut stdout = child.stdout.take().context("adb devices stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("adb devices timed out after {limit:?}");
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("wait for adb devices");
            }
        }
    }
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    let out = rx
        .recv_timeout(left)
        .map_err(|_| anyhow!("adb devices output not closed within {limit:?}"))?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// The local specs (`tcp:<port>`) of `serial`'s forwards to a `localabstract:lantern-*` socket in
/// `adb forward --list` output. The list covers every device, one `serial local remote` per line.
pub fn stale_lantern_forwards(list: &str, serial: &str) -> Vec<String> {
    list.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            match (fields.next(), fields.next(), fields.next()) {
                (Some(owner), Some(local), Some(remote))
                    if owner == serial && remote.starts_with("localabstract:lantern-") =>
                {
                    Some(local.to_owned())
                }
                _ => None,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    Online(String),
    Offline(String),
    /// A full device list from adb has been reported (its edges come first).
    Listed,
}

/// One `serial\tstate` entry of a track-devices device list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub serial: String,
    pub state: String,
}

/// Reassembles `adb track-devices` output into complete device lists.
///
/// The wire format is a repeated `<4 hex digit length N><N bytes>` message, each payload being the
/// *full* current device list (`serial\tstate\n` per device). A removed device is not reported
/// as offline; it is simply absent, so an unplug of the only device is the 4 bytes `0000` with no
/// newline. Messages are not line-aligned and may be split across reads.
#[derive(Debug, Default)]
pub struct TrackDevicesDecoder {
    buf: Vec<u8>,
}

impl TrackDevicesDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<DeviceEntry>>> {
        self.buf.extend_from_slice(bytes);
        let mut lists = Vec::new();
        while self.buf.len() >= 4 {
            let prefix = &self.buf[..4];
            if !prefix.iter().all(u8::is_ascii_hexdigit) {
                bail!(
                    "adb track-devices: bad length prefix {:?}",
                    String::from_utf8_lossy(prefix)
                );
            }
            let len = usize::from_str_radix(std::str::from_utf8(prefix)?, 16)?;
            if self.buf.len() < 4 + len {
                break;
            }
            let payload: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            lists.push(parse_device_list(&String::from_utf8_lossy(&payload)));
        }
        Ok(lists)
    }
}

/// Splits one device-list payload. The state is everything after the first tab, so states with
/// spaces (`no permissions (...)`) survive intact.
pub fn parse_device_list(payload: &str) -> Vec<DeviceEntry> {
    payload
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match line.split_once('\t') {
            Some((serial, state)) => DeviceEntry {
                serial: serial.trim().to_owned(),
                state: state.trim().to_owned(),
            },
            None => {
                let mut fields = line.split_whitespace();
                DeviceEntry {
                    serial: fields.next().unwrap_or_default().to_owned(),
                    state: fields.collect::<Vec<_>>().join(" "),
                }
            }
        })
        .collect()
}

/// Diffs successive full device lists into edge events. Only state `device` counts as online;
/// leaving it (to any other state, or by disappearing) is `Offline`.
#[derive(Debug, Default)]
pub struct DeviceTracker {
    online: BTreeSet<String>,
}

impl DeviceTracker {
    pub fn update(&mut self, list: &[DeviceEntry]) -> Vec<DeviceEvent> {
        let now: BTreeSet<String> = list
            .iter()
            .filter(|entry| entry.state == "device")
            .map(|entry| entry.serial.clone())
            .collect();
        let mut events: Vec<DeviceEvent> = self
            .online
            .difference(&now)
            .cloned()
            .map(DeviceEvent::Offline)
            .collect();
        events.extend(
            now.difference(&self.online)
                .cloned()
                .map(DeviceEvent::Online),
        );
        self.online = now;
        events
    }
}

/// A `track-devices` client that stayed up this long resets the restart backoff.
const TRACK_STABLE_AFTER: Duration = Duration::from_secs(5);

/// Streams device edges from `adb track-devices`, running the adb `adb_locate` finds. If the
/// adb client exits (e.g. the adb server was killed) or can't be started, every known device is
/// reported offline and the client is restarted with backoff; the next full list then re-reports
/// whatever is present.
pub fn track_devices() -> impl Stream<Item = DeviceEvent> {
    track_devices_from(crate::adb_locate::program)
}

/// [`track_devices`] with a fixed adb (tests).
pub fn track_devices_with(program: impl Into<OsString>) -> impl Stream<Item = DeviceEvent> {
    let program = program.into();
    track_devices_from(move || program.clone())
}

/// [`track_devices`] asking `program` for the adb before every spawn, so a failed spawn (adb
/// not installed or not found yet) re-resolves on the next try.
pub fn track_devices_from(
    program: impl Fn() -> OsString + Send + 'static,
) -> impl Stream<Item = DeviceEvent> {
    async_stream::stream! {
        let mut tracker = DeviceTracker::default();
        let mut backoff = Duration::from_millis(250);
        // A failed spawn is an error once per stretch of failures (re-armed by a spawn that
        // worked), not on every retry while adb is missing.
        let mut spawn_failing = false;
        loop {
            // One adb per turn: the server is ensured (a managed lanternd starts a missing one
            // outside its unit) for the same adb the client then runs.
            let adb = program();
            crate::adb_server::ensure(&adb).await;
            let spawned = tokio::time::Instant::now();
            let mut command = Command::new(&adb);
            command
                .arg("track-devices")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .kill_on_drop(true);
            crate::adb_server::apply(&mut command);
            let child = command.spawn();
            match child {
                Ok(mut child) => {
                    spawn_failing = false;
                    if let Some(mut stdout) = child.stdout.take() {
                        let mut decoder = TrackDevicesDecoder::default();
                        let mut buf = [0u8; 4096];
                        loop {
                            let n = match stdout.read(&mut buf).await {
                                Ok(0) => break,
                                Ok(n) => n,
                                Err(error) => {
                                    tracing::warn!(%error, "adb track-devices read failed");
                                    break;
                                }
                            };
                            let lists = match decoder.push(&buf[..n]) {
                                Ok(lists) => lists,
                                Err(error) => {
                                    tracing::warn!(%error, "adb track-devices stream corrupt");
                                    break;
                                }
                            };
                            for list in lists {
                                for event in tracker.update(&list) {
                                    yield event;
                                }
                                yield DeviceEvent::Listed;
                            }
                        }
                    }
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    tracing::warn!("adb track-devices ended; restarting");
                }
                Err(error) if !spawn_failing => {
                    spawn_failing = true;
                    tracing::error!(%error, "failed to start adb track-devices");
                }
                Err(error) => tracing::debug!(%error, "failed to start adb track-devices (again)"),
            }
            for event in tracker.update(&[]) {
                yield event;
            }
            // Only a client that stayed up resets the backoff; one that decodes a list and dies
            // at once (flapping adb) keeps backing off.
            if spawned.elapsed() >= TRACK_STABLE_AFTER {
                backoff = Duration::from_millis(250);
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(5));
        }
    }
}

#[cfg(test)]
#[path = "adb_tests.rs"]
mod tests;
