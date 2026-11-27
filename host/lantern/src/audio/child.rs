//! The audio module's only way to start a program. Every fork happens on one spawner thread
//! that is started once and lives as long as the process: `PR_SET_PDEATHSIG` follows the thread
//! that forked, and tokio's worker and blocking threads come and go (a worker that ran
//! `block_in_place` exits after its keep-alive), so a child forked on a caller's thread could be
//! killed while lanternd lives. On the spawner thread the death signal fires only when the
//! process dies (lanternd killed with `-9` included). A child whose parent already changed
//! between the fork and the `prctl` exits at once instead of running unowned.
//!
//! The spawner only forks (`std::process`) and reaps. The requester gets a [`Child`] whose pipes
//! and exit (a pidfd) are registered with the requester's own runtime, so they never wait on the
//! spawner. Dropping a [`Child`] kills it and hands it to the spawner to be reaped. Callers never
//! wait on a fork: [`submit`] only queues the request.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use tokio::io::unix::AsyncFd;
use tokio::io::AsyncReadExt;
use tokio::process::{ChildStdin, ChildStdout};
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

/// A running audio child. Its stdin/stdout (when piped) and its exit are driven by the runtime
/// that received it. Dropped while running: killed (SIGKILL) and reaped by the spawner.
#[derive(Debug)]
pub struct Child {
    inner: Option<std::process::Child>,
    exit: Option<AsyncFd<OwnedFd>>,
    status: Option<ExitStatus>,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
}

impl Child {
    /// Wraps a fresh child on the calling (async) context's runtime.
    fn adopt(mut raw: Raw) -> io::Result<Child> {
        let mut child = raw.0.take().expect("a forked child");
        let stdin = child.stdin.take().map(ChildStdin::from_std).transpose();
        let stdout = child.stdout.take().map(ChildStdout::from_std).transpose();
        let exit = exit_fd(child.id());
        let mut this = Child {
            inner: Some(child),
            exit: None,
            status: None,
            stdin: None,
            stdout: None,
        };
        // On any error `this` is dropped: killed and reaped.
        this.stdin = stdin?;
        this.stdout = stdout?;
        this.exit = Some(exit?);
        Ok(this)
    }

    pub fn id(&self) -> Option<u32> {
        self.inner.as_ref().map(|c| c.id())
    }

    /// Sends SIGKILL unless it has been reaped.
    pub fn start_kill(&mut self) -> io::Result<()> {
        match (&mut self.inner, self.status) {
            (Some(child), None) => child.kill(),
            _ => Ok(()),
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            if let Some(child) = &mut self.inner {
                self.status = child.try_wait()?;
            }
        }
        Ok(self.status)
    }

    /// Waits (without blocking a thread) for the exit and reaps the child.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            let exit = self.exit.as_ref().expect("a pidfd");
            exit.readable().await?.clear_ready();
        }
    }

    /// Reads stdout to its end, then waits for the exit.
    pub async fn wait_with_output(mut self) -> io::Result<Output> {
        drop(self.stdin.take());
        let mut stdout = Vec::new();
        if let Some(mut out) = self.stdout.take() {
            out.read_to_end(&mut stdout).await?;
        }
        let status = self.wait().await?;
        Ok(Output {
            status,
            stdout,
            stderr: Vec::new(),
        })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let Some(mut child) = self.inner.take() else {
            return;
        };
        if self.status.is_some() {
            return; // reaped
        }
        let _ = child.kill();
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        let _ = spawner().send(Job::Reap(child));
    }
}

/// The child's pidfd registered (readable at its exit) with the current runtime.
fn exit_fd(pid: u32) -> io::Result<AsyncFd<OwnedFd>> {
    let fd = pidfd(pid)?;
    // SAFETY: an `OwnedFd` stays open and refers to the same pidfd until the `AsyncFd` drops it.
    Ok(unsafe { AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE) }?)
}

fn pidfd(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: pidfd_open(2) with flags 0; on success the fd is ours to own.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh fd just returned by the kernel.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

struct Request {
    program: PathBuf,
    args: Vec<OsString>,
    stdin: Stdio,
    stdout: Stdio,
    stop: Option<Arc<Stop>>,
    reply: oneshot::Sender<io::Result<Raw>>,
}

/// A forked child on its way to its requester: killed and reaped if it is dropped there (a
/// requester that was aborted meanwhile drops the reply unread).
struct Raw(Option<std::process::Child>);

impl Drop for Raw {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = spawner().send(Job::Reap(child));
        }
    }
}

enum Job {
    Spawn(Request),
    Reap(std::process::Child),
}

fn spawner() -> &'static mpsc::UnboundedSender<Job> {
    static SPAWNER: OnceLock<mpsc::UnboundedSender<Job>> = OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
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
                    while let Some(job) = rx.recv().await {
                        match job {
                            Job::Spawn(req) => {
                                tokio::spawn(serve(req));
                            }
                            Job::Reap(child) => {
                                tokio::spawn(reap(child));
                            }
                        }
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
        fork_here(&req.program, &req.args, req.stdin, req.stdout).map(|c| Raw(Some(c)))
    };
    // A requester that is gone drops the reply here: the `Raw` kills and reaps the child.
    let _ = req.reply.send(result);
}

/// Waits for a killed child's exit (its pidfd) and reaps it.
async fn reap(mut child: std::process::Child) {
    if let Ok(fd) = exit_fd(child.id()) {
        loop {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            match fd.readable().await {
                Ok(mut ready) => ready.clear_ready(),
                Err(_) => break,
            }
        }
    }
    let _ = child.wait();
}

fn fork_here(
    program: &Path,
    args: &[OsString],
    stdin: Stdio,
    stdout: Stdio,
) -> io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(Stdio::null());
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
/// spawner thread and returns at once; the future (awaited on the runtime that will drive the
/// child) yields the child.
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
    let sent = spawner().send(Job::Spawn(req)).is_ok();
    async move {
        if !sent {
            return Err(io::Error::other("the audio spawner is gone"));
        }
        let child = rx
            .await
            .unwrap_or_else(|_| Err(io::Error::other("the audio spawner is gone")))?;
        Child::adopt(child)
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
