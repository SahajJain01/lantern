//! lanternd's side of window audio: per window, a `pw-cat --playback` child that plays the
//! window app's sound as its own PipeWire stream, a `pw-cat --record` child that feeds the PC's
//! default input to the app while it records, and one shared `pipewire -c <conf>` echo canceller
//! child for the captures that want it.
//!
//! Nothing here waits on a child: `sound` only queues into a ring the player's own task drains,
//! captures run in their own tasks, and every outcome reaches the owner as an [`AudioEvent`]
//! through [`Audio::next_event`] / [`Audio::on_event`]. Every child is started through
//! [`child::spawn`] (killed on drop and when lanternd dies). Logs carry window ids, child
//! numbers, counts and states, never a sample.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

mod capture;
pub mod child;
mod echo;
mod player;
pub mod ring;

pub use capture::{capture_args, is_monitor};
pub use echo::echo_conf;
pub use player::player_args;

pub const RATE: u32 = 48_000;
/// 10 ms of s16le stereo at 48 kHz.
pub const BLOCK_BYTES: usize = 1920;
/// The player's ring: 100 ms of blocks, the oldest dropped.
pub const PLAYER_RING: usize = 10;
/// A player write pending this long, or a capture that produced nothing this long, is killed.
pub const STUCK: Duration = Duration::from_secs(2);
/// A window's player or capture is (re)started at most this often after a failure.
pub const RESTART_EVERY: Duration = Duration::from_secs(60);
/// How long a capture waits for the echo canceller's source to appear.
pub const EC_READY: Duration = Duration::from_secs(3);
/// The limit of one `pactl` call.
pub const TOOL_LIMIT: Duration = Duration::from_secs(2);
/// The echo canceller's source node (see the conf in `echo.rs`).
pub const EC_SOURCE: &str = "lantern.echo-cancel.source";
/// Test seam: the player's `--target`.
pub const SINK_SEAM: &str = "LANTERN_DEBUG_AUDIO_SINK";
/// Test seam: the capture's `--target`, replacing the default-source read; no echo canceller.
pub const SOURCE_SEAM: &str = "LANTERN_DEBUG_AUDIO_SOURCE";
/// A directory holding `pw-cat`, `pipewire` and `pactl` (tests: stubs or a missing path).
pub const TOOLS_ENV: &str = "LANTERN_AUDIO_TOOLS";

pub const PLAYER_FAILED: &str = "the PC player stopped; Lantern restarts it within a minute";
pub const CAPTURE_FAILED: &str = "the PC microphone stopped; Lantern restarts it within a minute";
pub const NO_INPUT: &str = "the PC's default input could not be read";
pub const MONITOR_INPUT: &str =
    "the PC's default input is a monitor of an output; Lantern does not record it";
pub const MIC_SETTING_OFF: &str = "PC microphone turned off in Lantern settings";

/// The programs the audio children run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    pub pw_cat: PathBuf,
    pub pipewire: PathBuf,
    pub pactl: PathBuf,
}

impl Programs {
    /// `$LANTERN_AUDIO_TOOLS/<name>` when that is set (and not empty), else the bare names
    /// (found on PATH).
    pub fn from_env() -> Self {
        match std::env::var_os(TOOLS_ENV) {
            Some(dir) if !dir.is_empty() => Self::in_dir(Path::new(&dir)),
            _ => Programs {
                pw_cat: "pw-cat".into(),
                pipewire: "pipewire".into(),
                pactl: "pactl".into(),
            },
        }
    }

    pub fn in_dir(dir: &Path) -> Self {
        Programs {
            pw_cat: dir.join("pw-cat"),
            pipewire: dir.join("pipewire"),
            pactl: dir.join("pactl"),
        }
    }
}

/// What the audio children run, where the canceller's conf goes, the seams and the limits.
#[derive(Debug, Clone)]
pub struct AudioConfig {
    pub programs: Programs,
    /// `$XDG_RUNTIME_DIR`; the canceller's conf is `<runtime_dir>/lantern/echo-cancel.conf`.
    pub runtime_dir: PathBuf,
    pub sink: Option<String>,
    pub source: Option<String>,
    pub stuck: Duration,
    pub restart_every: Duration,
    pub ec_ready: Duration,
}

impl AudioConfig {
    /// Programs from [`TOOLS_ENV`], seams from [`SINK_SEAM`] / [`SOURCE_SEAM`] (empty =
    /// unset), limits = the constants.
    pub fn from_env(runtime_dir: PathBuf) -> Self {
        let seam = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        AudioConfig {
            programs: Programs::from_env(),
            runtime_dir,
            sink: seam(SINK_SEAM),
            source: seam(SOURCE_SEAM),
            stuck: STUCK,
            restart_every: RESTART_EVERY,
            ec_ready: EC_READY,
        }
    }
}

/// Where a capture's blocks go (the hub's queue to the helper).
pub trait MicOut: Send + Sync + 'static {
    /// Takes one block; `false` = dropped. Called on the capture's task while it holds the
    /// capture's stop lock, which `recording(off)`, `close`, `mic_off` and a drop of [`Audio`]
    /// wait for (R5, A-N3): it must never block or wait, and never take a lock that the caller
    /// of [`Audio`]'s methods may hold (the hub's). A `try_send` on a channel is the intended
    /// shape.
    fn offer(&self, samples: Vec<u8>) -> bool;
}

/// What the PC streams are named after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowMeta {
    /// The app's label (the package when it has none).
    pub app: String,
    /// The phone's name.
    pub phone: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PcState {
    Idle,
    /// Started or starting: a player's start is only queued when it says `Running` (the
    /// spawner forks it later), so this never means "audibly playing".
    Running,
    Failed(&'static str),
    Refused(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoUse {
    On,
    Off,
    Unavailable,
}

/// A window's PC side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinPc {
    pub player: PcState,
    pub capture: PcState,
    /// `Some` while a capture runs: whether it records through the echo canceller.
    pub echo: Option<EchoUse>,
}

/// News from a window's player or capture task, for [`Audio::on_event`].
#[derive(Debug)]
pub enum AudioEvent {
    Player(Note),
    Capture(Note),
}

impl AudioEvent {
    /// The window the news is about.
    pub fn win(&self) -> u32 {
        match self {
            AudioEvent::Player(note) | AudioEvent::Capture(note) => note.win,
        }
    }

    /// What happened, as a word for logs (`running`, `exited`, `stuck`, `failed`, …).
    pub fn why(&self) -> &'static str {
        match self {
            AudioEvent::Player(note) | AudioEvent::Capture(note) => note.what.label(),
        }
    }
}

/// The window, the child (task) number, and what happened.
#[derive(Debug)]
pub struct Note {
    win: u32,
    n: u64,
    what: What,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    /// The player's pending write did not finish within `stuck`; it was killed.
    Stuck,
    /// The child exited (or its pipe broke).
    Exited,
    /// The capture's child runs, with this echo use.
    Running(EchoUse),
    /// The capture did not start: why.
    Refused(&'static str),
    /// The capture's child could not start or stopped.
    Failed,
    /// The child could not be started.
    NotStarted(std::io::ErrorKind),
}

impl What {
    fn label(self) -> &'static str {
        match self {
            What::Stuck => "stuck",
            What::Exited => "exited",
            What::Running(_) => "running",
            What::Refused(_) => "refused",
            What::Failed => "failed",
            What::NotStarted(_) => "not started",
        }
    }
}

/// The context a window's task needs.
#[derive(Clone)]
struct Ctx {
    config: Arc<AudioConfig>,
    events: mpsc::UnboundedSender<AudioEvent>,
}

struct Win {
    meta: WindowMeta,
    player: player::Player,
    capture: capture::Capture,
    /// `mic_off` ran while this window was open: no capture starts again for it.
    mic_blocked: bool,
}

/// Every window's PC audio children.
pub struct Audio {
    ctx: Ctx,
    echo: Arc<echo::Echo>,
    windows: HashMap<u32, Win>,
    seq: u64,
    /// Shared so that [`Audio::wait_event`]'s future owns what it waits on.
    events: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<AudioEvent>>>,
}

impl Audio {
    pub fn new(config: AudioConfig) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let config = Arc::new(config);
        Audio {
            echo: Arc::new(echo::Echo::new(&config)),
            ctx: Ctx { config, events: tx },
            windows: HashMap::new(),
            seq: 0,
            events: Arc::new(tokio::sync::Mutex::new(rx)),
        }
    }

    pub fn opened(&mut self, win: u32, meta: WindowMeta) {
        self.windows.insert(
            win,
            Win {
                meta,
                player: player::Player::new(),
                capture: capture::Capture::new(),
                mic_blocked: false,
            },
        );
    }

    /// Queues one block for the window's player, starting the player on the window's first
    /// block (and again after a failure, at most once per `restart_every`). Never blocks.
    pub fn sound(&mut self, win: u32, samples: &[u8], now: Instant) {
        let Some(w) = self.windows.get_mut(&win) else {
            return;
        };
        w.player
            .sound(&self.ctx, &mut self.seq, win, &w.meta, samples, now);
    }

    /// The window's app started (`on`) or stopped recording. `now` must be `Instant::now()`
    /// (R5, A-N2): the restart limit compares it with the failure time the capture task stamps
    /// with the real clock.
    pub fn recording(
        &mut self,
        win: u32,
        on: bool,
        echo_cancel: bool,
        mic: Arc<dyn MicOut>,
        now: Instant,
    ) {
        let Some(w) = self.windows.get_mut(&win) else {
            return;
        };
        if !on {
            w.capture.stop(win);
            return;
        }
        if w.mic_blocked {
            w.capture.state = PcState::Refused(MIC_SETTING_OFF);
            return;
        }
        w.capture.start(
            &self.ctx,
            &self.echo,
            &mut self.seq,
            win,
            &w.meta,
            echo_cancel,
            mic,
            now,
        );
    }

    /// The PC microphone setting went off: every capture ends now and none starts again for
    /// the windows open now.
    pub fn mic_off(&mut self) {
        let mut stopped = 0;
        for (win, w) in self.windows.iter_mut() {
            if w.capture.stop(*win) {
                stopped += 1;
            }
            w.capture.state = PcState::Refused(MIC_SETTING_OFF);
            w.mic_blocked = true;
        }
        tracing::info!(stopped, "audio: PC microphone turned off");
    }

    pub fn close(&mut self, win: u32) {
        let Some(mut w) = self.windows.remove(&win) else {
            return;
        };
        w.capture.stop(win);
        let (played, dropped) = w.player.stop();
        tracing::debug!(win, played, dropped, "audio: window closed");
    }

    pub fn state(&self, win: u32) -> WinPc {
        match self.windows.get(&win) {
            Some(w) => WinPc {
                player: w.player.state.clone(),
                capture: w.capture.state.clone(),
                echo: w.capture.echo,
            },
            None => WinPc {
                player: PcState::Idle,
                capture: PcState::Idle,
                echo: None,
            },
        }
    }

    /// The next news from a task. Cancel-safe; pending forever while nothing happens.
    pub async fn next_event(&mut self) -> AudioEvent {
        self.wait_event().await
    }

    /// [`Self::next_event`] as a future that borrows nothing (the owner's run loop waits on it
    /// beside its other arms). Cancel-safe; pending forever once `self` is gone.
    pub fn wait_event(&self) -> impl std::future::Future<Output = AudioEvent> + Send + 'static {
        let events = self.events.clone();
        async move {
            match events.lock().await.recv().await {
                Some(event) => event,
                // `self.ctx` held a sender: closed only after `self` dropped.
                None => std::future::pending().await,
            }
        }
    }

    /// Applies a task's news. `now` must be `Instant::now()` (see [`Self::recording`]).
    pub fn on_event(&mut self, event: AudioEvent, now: Instant) {
        match event {
            AudioEvent::Player(note) => {
                if let Some(w) = self.windows.get_mut(&note.win) {
                    w.player.on_note(&note);
                }
            }
            AudioEvent::Capture(note) => {
                if let Some(w) = self.windows.get_mut(&note.win) {
                    w.capture.on_note(&note, now);
                }
            }
        }
    }
}

/// The SPA JSON properties of a window's stream (Decision 9).
pub fn props(meta: &WindowMeta, node: &str) -> String {
    let app = spa_escape(&meta.app);
    let phone = spa_escape(&meta.phone);
    let node = spa_escape(node);
    format!(
        "{{ media.name=\"{app}\" application.name=\"{app} — {phone}\" \
         application.icon-name=\"smartphone\" node.name=\"{node}\" }}"
    )
}

/// `\` and `"` escaped, control characters replaced by spaces.
fn spa_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Test stand-ins for `pw-cat`, `pipewire` and `pactl`: `#!/bin/sh` scripts in a scratch dir
/// that record their argv and pid there. No test reaches the real programs.
#[cfg(test)]
pub(crate) mod stubs {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex;

    /// `pw-cat`: a start number `n` from an exclusive create of `seq.<n>` (`set -C`, i.e.
    /// O_EXCL; not `mkdir`, whose exit status is not atomic in uutils coreutils), argv to
    /// `argv.<n>`, pid to `pids`.
    /// Playback copies stdin to `in.<n>` (sleeps without reading while `no-read` exists);
    /// record emits `$STUB_BYTES` bytes (default: the number in `stub-bytes`, else 0) from
    /// `mic-bytes` (else zeros), then sleeps. With `exit-now` present it exits at once.
    const PW_CAT: &str = r#"#!/bin/sh
d='@DIR@'
[ "$1" = --probe ] && exit 0
n=1
while ! (set -C; : > "$d/seq.$n") 2>/dev/null; do [ -d "$d" ] || exit 3; n=$((n+1)); done
echo $$ >> "$d/pids"
printf '%s\n' "$@" > "$d/.argv.$n" && mv "$d/.argv.$n" "$d/argv.$n"
[ -e "$d/exit-now" ] && exit 0
case "$1" in
--playback)
  [ -e "$d/no-read" ] && exec sleep 60
  exec cat > "$d/in.$n" ;;
--record)
  b=${STUB_BYTES:-$(cat "$d/stub-bytes" 2>/dev/null || echo 0)}
  src=/dev/zero
  [ -e "$d/mic-bytes" ] && src="$d/mic-bytes"
  head -c "$b" "$src"
  exec sleep 60 ;;
esac
exit 2
"#;

    /// `pipewire`: argv appended to `pipewire.argv`, pid to `pids` and `pipewire.pids`, its
    /// `-c` argument to `conf-path`; lists the canceller's source unless `no-ec` exists.
    const PIPEWIRE: &str = r#"#!/bin/sh
d='@DIR@'
[ "$1" = --probe ] && exit 0
echo $$ >> "$d/pids"
echo $$ >> "$d/pipewire.pids"
printf '%s\n' "$*" >> "$d/pipewire.argv"
[ "$1" = "-c" ] && printf '%s' "$2" > "$d/conf-path"
[ -e "$d/no-ec" ] || echo lantern.echo-cancel.source >> "$d/sources"
exec sleep 60
"#;

    /// `pactl`: argv appended to `pactl.argv`; `get-default-source` from `default-source`,
    /// `list short sources` from `sources`.
    const PACTL: &str = r#"#!/bin/sh
d='@DIR@'
[ "$1" = --probe ] && exit 0
printf '%s\n' "$*" >> "$d/pactl.argv"
case "$*" in
get-default-source)
  [ -e "$d/default-source" ] || exit 1
  cat "$d/default-source" ;;
"list short sources")
  [ -e "$d/sources" ] || exit 0
  while read -r s; do printf '1\t%s\tPipeWire\ts16le 2ch 48000Hz\tSUSPENDED\n' "$s"; done < "$d/sources" ;;
*) exit 1 ;;
esac
"#;

    pub(crate) struct Stubs {
        pub(crate) dir: PathBuf,
    }

    impl Stubs {
        pub(crate) fn new() -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("au-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let stubs = Stubs { dir };
            for (name, text) in [("pw-cat", PW_CAT), ("pipewire", PIPEWIRE), ("pactl", PACTL)] {
                let path = stubs.dir.join(name);
                let dir = stubs.dir.to_str().unwrap();
                std::fs::write(&path, text.replace("@DIR@", dir)).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            for name in ["pw-cat", "pipewire", "pactl"] {
                stubs.probe(name);
            }
            stubs
        }

        /// Runs the fresh stub once (`--probe`) until it starts. Another test thread that forks
        /// while this one writes the script holds a write handle on it until that child execs;
        /// running the script then fails with ETXTBSY. Once one run started no writer is left.
        fn probe(&self, name: &str) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match std::process::Command::new(self.dir.join(name))
                    .arg("--probe")
                    .status()
                {
                    Ok(status) if status.success() => return,
                    Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {}
                    other => panic!("stub {name} probe: {other:?}"),
                }
                assert!(Instant::now() < deadline, "stub {name} stayed busy");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// Stubs, the scratch runtime dir, no seams, `stuck` long enough that no test meets
        /// it by accident.
        pub(crate) fn config(&self) -> AudioConfig {
            AudioConfig {
                programs: Programs::in_dir(&self.dir),
                runtime_dir: self.dir.join("run"),
                sink: None,
                source: None,
                stuck: Duration::from_secs(30),
                restart_every: RESTART_EVERY,
                ec_ready: EC_READY,
            }
        }

        pub(crate) fn write(&self, name: &str, content: impl AsRef<[u8]>) {
            std::fs::write(self.dir.join(name), content).unwrap();
        }

        pub(crate) fn read(&self, name: &str) -> Option<Vec<u8>> {
            std::fs::read(self.dir.join(name)).ok()
        }

        /// `pw-cat` starts so far.
        pub(crate) fn starts(&self) -> usize {
            (1..)
                .take_while(|n| self.dir.join(format!("seq.{n}")).exists())
                .count()
        }

        /// The argv of `pw-cat` start `n` (1-based), once it is complete.
        pub(crate) fn argv(&self, n: usize) -> Option<Vec<String>> {
            let text = std::fs::read_to_string(self.dir.join(format!("argv.{n}"))).ok()?;
            Some(text.lines().map(str::to_owned).collect())
        }

        pub(crate) fn all_argv(&self) -> Vec<Vec<String>> {
            (1..=self.starts()).filter_map(|n| self.argv(n)).collect()
        }

        fn pid_file(&self, name: &str) -> Vec<i32> {
            std::fs::read_to_string(self.dir.join(name))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect()
        }

        /// Every long-running stub's pid so far.
        pub(crate) fn pids(&self) -> Vec<i32> {
            self.pid_file("pids")
        }

        pub(crate) fn pipewire_pids(&self) -> Vec<i32> {
            self.pid_file("pipewire.pids")
        }

        /// The stubs' recorded argv never name a monitor (Global Constraints' anti-goal).
        pub(crate) fn assert_no_monitor(&self) {
            for argv in self.all_argv() {
                assert!(
                    !argv.iter().any(|a| a.contains(".monitor")),
                    "a capture named a monitor: {argv:?}"
                );
            }
        }
    }

    impl Drop for Stubs {
        fn drop(&mut self) {
            for pid in self.pids() {
                // Only a live stub (they `exec` sleep or cat): never a recycled pid.
                let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                if alive(pid) && (cmd.starts_with(b"sleep\0") || cmd.starts_with(b"cat\0")) {
                    // SAFETY: plain kill(2) on a pid a stub of this test recorded.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
            // A stub still starting may write one more file while the dir is removed.
            for _ in 0..50 {
                if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// The process exists and is not a zombie.
    pub(crate) fn alive(pid: i32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => {
                let state = stat.rsplit(')').next().unwrap_or("").trim_start();
                !state.starts_with('Z') && !state.starts_with('X')
            }
            Err(_) => false,
        }
    }

    /// Waits (letting the runtime's tasks run) until `cond` holds or `limit` passes.
    pub(crate) async fn wait(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if cond() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Feeds `audio`'s events back to it until `cond` holds or `limit` passes.
    pub(crate) async fn pump(
        audio: &mut Audio,
        limit: Duration,
        mut cond: impl FnMut(&Audio) -> bool,
    ) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if cond(audio) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let step = left.min(Duration::from_millis(20));
            if let Ok(event) = tokio::time::timeout(step, audio.next_event()).await {
                audio.on_event(event, Instant::now());
            }
        }
    }

    pub(crate) fn meta() -> WindowMeta {
        WindowMeta {
            app: "Tone".into(),
            phone: "Phone".into(),
        }
    }

    pub(crate) fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// A `MicOut` that keeps (accept) or drops every block and counts the offers.
    #[derive(Default)]
    pub(crate) struct Mic {
        pub(crate) drop_all: bool,
        pub(crate) offers: AtomicUsize,
        pub(crate) blocks: Mutex<Vec<Vec<u8>>>,
    }

    impl MicOut for Mic {
        fn offer(&self, samples: Vec<u8>) -> bool {
            self.offers.fetch_add(1, Ordering::SeqCst);
            if self.drop_all {
                return false;
            }
            self.blocks.lock().unwrap().push(samples);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_escape_quotes_and_controls() {
        let meta = WindowMeta {
            app: "a\"b\\c\nd".into(),
            phone: "P".into(),
        };
        let p = props(&meta, "lantern-sound-3");
        assert!(p.contains(r#"media.name="a\"b\\c d""#), "{p}");
        assert!(p.contains(r#"application.name="a\"b\\c d — P""#), "{p}");
        assert!(p.contains(r#"application.icon-name="smartphone""#), "{p}");
        assert!(p.contains(r#"node.name="lantern-sound-3""#), "{p}");
        assert!(p.starts_with("{ ") && p.ends_with(" }"), "{p}");
    }

    #[test]
    fn programs_in_dir() {
        let p = Programs::in_dir(Path::new("/x"));
        assert_eq!(p.pw_cat, Path::new("/x/pw-cat"));
        assert_eq!(p.pipewire, Path::new("/x/pipewire"));
        assert_eq!(p.pactl, Path::new("/x/pactl"));
    }

    /// R5 (A-N1): when the spawner thread cannot be created the start fails like a missing
    /// program (`Failed`, the next try within `restart_every`), never a panic in the caller.
    #[test]
    fn a_missing_spawner_fails_the_start_and_never_panics() {
        let stubs = stubs::Stubs::new();
        let config = stubs.config();
        child::test_gone::set(&config.programs.pw_cat);
        stubs::rt().block_on(async {
            let mut config = config;
            config.source = Some("lantern-test-source".into());
            let mut audio = Audio::new(config);
            audio.opened(3, stubs::meta());
            audio.sound(3, &[0u8; BLOCK_BYTES], Instant::now());
            let mic: Arc<dyn MicOut> = Arc::new(stubs::Mic::default());
            audio.recording(3, true, false, mic, Instant::now());
            let failed = stubs::pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).player == PcState::Failed(PLAYER_FAILED)
                    && a.state(3).capture == PcState::Failed(CAPTURE_FAILED)
            })
            .await;
            assert!(failed, "{:?}", audio.state(3));
            assert_eq!(stubs.starts(), 0);
        });
    }

    /// R5: the owner's waiter is a 'static future (the hub's run loop holds it beside its other
    /// arms) that yields the same events as `next_event`.
    #[test]
    fn event_waiter_is_owned_and_yields_events() {
        let stubs = stubs::Stubs::new();
        stubs.write("exit-now", "");
        stubs::rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, stubs::meta());
            audio.sound(3, &[0u8; BLOCK_BYTES], Instant::now());
            let wait = audio.wait_event();
            fn owned<F: std::future::Future + Send + 'static>(f: F) -> F {
                f
            }
            let event = tokio::time::timeout(Duration::from_secs(5), owned(wait))
                .await
                .expect("no event");
            assert_eq!(event.win(), 3);
            audio.on_event(event, Instant::now());
            assert_eq!(audio.state(3).player, PcState::Failed(PLAYER_FAILED));
        });
    }
}
