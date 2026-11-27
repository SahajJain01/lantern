//! The audio module's only way to start a program: a `tokio` child that is killed when its
//! handle is dropped and, through `PR_SET_PDEATHSIG`, when the thread that started it dies
//! (lanternd killed with `-9` included). A child whose parent already changed between the fork
//! and the `prctl` exits at once instead of running unowned.
//!
//! Call it from async context on a runtime thread, never inside `spawn_blocking`: the death
//! signal follows the spawning *thread*, and a blocking-pool thread ends when idle.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Stdio;

use tokio::process::{Child, Command};

/// Starts `program` with `args`, the given stdin and stdout, stderr to null.
pub fn spawn<I, S>(program: &Path, args: I, stdin: Stdio, stdout: Stdio) -> io::Result<Child>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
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
