//! The audio module's only way to start a program. Every fork happens on one spawner thread
//! that is started once and lives as long as the process: `PR_SET_PDEATHSIG` follows the thread
//! that forked, and tokio's worker and blocking threads come and go (a worker that ran
//! `block_in_place` exits after its keep-alive), so a child forked on a caller's thread could be
//! killed while lanternd lives. On the spawner thread the death signal fires only when the
//! process dies (lanternd killed with `-9` included).
//!
//! The child is a `tokio` child, killed (and reaped) when its handle is dropped. Its pipes and
//! exit are driven by the spawner's own runtime, so they work from any runtime. A child whose
//! parent already changed between the fork and the `prctl` exits at once instead of running
//! unowned. Callers never wait on a fork: [`submit`] only queues the request.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};

use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

/// A stop flag shared by a capture and the calls that stop it. `stop` returns only after any
/// [`Stop::while_running`] section in progress has ended, so after it returns no such section
/// runs again. Sections only queue a request or hand over a block (never blocking).
#[derive(Debug, Default)]
pub struct Stop(Mutex<bool>);

impl Stop {
    pub fn stop(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }

    pub fn is_stopped(&self) -> bool {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` unless stopped; `None` when stopped.
    pub fn while_running<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let stopped = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if *stopped {
            return None;
        }
        Some(f())
    }
}

struct Request {
    program: PathBuf,
    args: Vec<OsString>,
    stdin: Stdio,
    stdout: Stdio,
    stop: Option<Arc<Stop>>,
    reply: oneshot::Sender<io::Result<Child>>,
}

fn spawner() -> &'static mpsc::UnboundedSender<Request> {
    static SPAWNER: OnceLock<mpsc::UnboundedSender<Request>> = OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (tx, mut rx) = mpsc::unbounded_channel::<Request>();
        std::thread::Builder::new()
            .name("lantern-audio-spawn".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("the audio spawner's runtime");
                // Never returns: the sender lives in the static, so `recv` never ends, and the
                // thread (the children's death-signal parent) lives as long as the process.
                rt.block_on(async move {
                    while let Some(req) = rx.recv().await {
                        tokio::spawn(serve(req));
                    }
                    std::future::pending::<()>().await
                });
            })
            .expect("the audio spawner thread");
        tx
    })
}

/// Forks one request on the spawner thread (this task runs on its current-thread runtime).
async fn serve(req: Request) {
    #[cfg(test)]
    if let Some(hold) = test_hold::get(&req.program) {
        tokio::time::sleep(hold).await;
    }
    let result = if req.stop.as_ref().is_some_and(|s| s.is_stopped()) {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        fork_here(&req.program, &req.args, req.stdin, req.stdout)
    };
    // A requester that is gone drops the child here: kill_on_drop kills and reaps it.
    let _ = req.reply.send(result);
}

fn fork_here(program: &Path, args: &[OsString], stdin: Stdio, stdout: Stdio) -> io::Result<Child> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // SAFETY: getpid is async-signal-safe; read in the parent before the fork.
    let owner = unsafe { libc::getpid() };
    // SAFETY: the closure runs between fork and exec and calls only async-signal-safe
    // functions (prctl, getppid, _exit); it allocates nothing.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0,
                0,
                0,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != owner {
                libc::_exit(1);
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// Queues the start of `program` with `args` (stdin and stdout as given, stderr to null) on the
/// spawner thread and returns at once; the future yields the child.
pub fn submit<I, S>(
    program: &Path,
    args: I,
    stdin: Stdio,
    stdout: Stdio,
) -> impl Future<Output = io::Result<Child>> + Send + 'static
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    request(program, args, stdin, stdout, None)
}

/// [`submit`] for a capture: queued only while `stop` is not set (`None` once stopped, checked
/// and queued under the flag's lock), and the spawner does not fork once it is set.
pub fn submit_unless<I, S>(
    stop: &Arc<Stop>,
    program: &Path,
    args: I,
    stdin: Stdio,
    stdout: Stdio,
) -> Option<impl Future<Output = io::Result<Child>> + Send + 'static>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    stop.while_running(|| request(program, args, stdin, stdout, Some(stop.clone())))
}

fn request<I, S>(
    program: &Path,
    args: I,
    stdin: Stdio,
    stdout: Stdio,
    stop: Option<Arc<Stop>>,
) -> impl Future<Output = io::Result<Child>> + Send + 'static
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let (reply, rx) = oneshot::channel();
    let req = Request {
        program: program.to_path_buf(),
        args: args.into_iter().map(|a| a.as_ref().to_owned()).collect(),
        stdin,
        stdout,
        stop,
        reply,
    };
    let sent = spawner().send(req).is_ok();
    async move {
        if !sent {
            return Err(io::Error::other("the audio spawner is gone"));
        }
        rx.await
            .unwrap_or_else(|_| Err(io::Error::other("the audio spawner is gone")))
    }
}

/// Starts `program` (see [`submit`]) and waits for the child.
pub async fn spawn<I, S>(program: &Path, args: I, stdin: Stdio, stdout: Stdio) -> io::Result<Child>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    submit(program, args, stdin, stdout).await
}

/// Test hook: the spawner waits this long before forking `program` (only that program's
/// requests wait; others go on).
#[cfg(test)]
pub(crate) mod test_hold {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;

    static HOLDS: Mutex<Option<HashMap<PathBuf, Duration>>> = Mutex::new(None);

    pub(crate) fn set(program: &Path, hold: Duration) {
        HOLDS
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(program.to_path_buf(), hold);
    }

    pub(super) fn get(program: &Path) -> Option<Duration> {
        HOLDS.lock().unwrap().as_ref()?.get(program).copied()
    }
}
