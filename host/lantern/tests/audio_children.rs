//! lanternd's audio children die with it: a test process that holds a PC player (a stub
//! `pw-cat` that never reads, so only the death signal can end it) is killed with SIGKILL, and
//! the stub must be gone within 2 s. The owner is this test binary re-executed with
//! `--exact owner_holds_a_player --ignored`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use lantern::audio::{Audio, AudioConfig, Programs, WindowMeta, BLOCK_BYTES};

const OWNER_DIR: &str = "LANTERN_AUDIO_OWNER_DIR";

/// Records its pid in `pids`, then sleeps without reading stdin.
const PW_CAT: &str = "#!/bin/sh\necho $$ >> '@DIR@/pids'\nexec sleep 60\n";

fn alive(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat.rsplit(')').next().unwrap_or("").trim_start();
            !state.starts_with('Z') && !state.starts_with('X')
        }
        Err(_) => false,
    }
}

fn pids(dir: &Path) -> Vec<i32> {
    std::fs::read_to_string(dir.join("pids"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

fn wait(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Kills the owner and any stub still alive, and removes the scratch dir.
struct Guard {
    dir: PathBuf,
    owner: Option<std::process::Child>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(owner) = &mut self.owner {
            let _ = owner.kill();
            let _ = owner.wait();
        }
        for pid in pids(&self.dir) {
            let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if alive(pid) && cmd.starts_with(b"sleep\0") {
                // SAFETY: plain kill(2) of this test's own stub.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn children_die_when_their_owner_is_killed() {
    let dir = std::env::temp_dir().join(format!("au-owner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut guard = Guard {
        dir: dir.clone(),
        owner: None,
    };
    let stub = dir.join("pw-cat");
    std::fs::write(&stub, PW_CAT.replace("@DIR@", dir.to_str().unwrap())).unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let owner = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "owner_holds_a_player",
            "--ignored",
            "--nocapture",
        ])
        .env(OWNER_DIR, &dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let owner = guard.owner.insert(owner);
    assert!(
        wait(Duration::from_secs(10), || pids(&dir).len() == 1),
        "the owner never started its player"
    );
    let stub_pid = pids(&dir)[0];
    assert!(alive(stub_pid));
    owner.kill().unwrap(); // SIGKILL: no destructor, no kill_on_drop runs
    owner.wait().unwrap();
    assert!(
        wait(Duration::from_secs(2), || !alive(stub_pid)),
        "the player outlived its owner"
    );
}

/// The owner: holds a PC player started from the stub and sleeps until killed.
#[test]
#[ignore = "run by children_die_when_their_owner_is_killed"]
fn owner_holds_a_player() {
    let Some(dir) = std::env::var_os(OWNER_DIR) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut config = AudioConfig::from_env(dir.join("run"));
        config.programs = Programs::in_dir(&dir);
        config.sink = None;
        config.source = None;
        let mut audio = Audio::new(config);
        audio.opened(
            1,
            WindowMeta {
                app: "Tone".into(),
                phone: "Phone".into(),
            },
        );
        audio.sound(1, &[0u8; BLOCK_BYTES], Instant::now());
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(audio);
    });
}
