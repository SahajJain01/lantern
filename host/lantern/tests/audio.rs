//! Window audio in lanternd (Task 5): per window a PC player of the app's sound and, while the
//! app records, a PC capture fed back to the helper, decided from the settings and never for an
//! agent's window. In-process daemon (`serve_with`) with fake helpers on local TCP sockets; the
//! audio programs are `#!/bin/sh` stubs in a scratch directory (AUDIO RULE: nothing here plays
//! or records sound or starts the real `pw-cat`, `pipewire` or `pactl`).

#[path = "common/agent_fixture.rs"]
mod agent_fixture;
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use agent_fixture::*;
use common::capture;
use lantern::audio::{AudioConfig, Programs, MIC_SETTING_OFF, PLAYER_FAILED};
use lantern::daemon::ipc::{self, AgentLimits};
use lantern::daemon::Parts;
use lantern::settings::{Key, SettingsHandle};
use lantern_proto::{
    AudioBlock, AudioHalf, AudioOn, Control, EchoState, Frame, Kind, SessionState, WindowAudio,
};
use tokio::net::UnixStream;
use tokio::time::{timeout, Instant};

/// `pw-cat`: start number `n` from an exclusive create of `seq.<n>`, pid to `pid.<n>` and
/// `pids`, argv to `argv.<n>`. Playback copies stdin to `in.<n>`; record writes 10 ms blocks
/// (`mic-bytes`, else zeros) every 20 ms until killed.
const PW_CAT: &str = r#"#!/bin/sh
d='@DIR@'
[ "$1" = --probe ] && exit 0
n=1
while ! (set -C; : > "$d/seq.$n") 2>/dev/null; do [ -d "$d" ] || exit 3; n=$((n+1)); done
echo $$ >> "$d/pids"
echo $$ > "$d/pid.$n"
printf '%s\n' "$@" > "$d/.argv.$n" && mv "$d/.argv.$n" "$d/argv.$n"
case "$1" in
--playback)
  exec cat > "$d/in.$n" ;;
--record)
  while :; do
    if [ -e "$d/mic-bytes" ]; then cat "$d/mic-bytes"; else head -c 1920 /dev/zero; fi
    sleep 0.02
  done ;;
esac
exit 2
"#;

/// `pipewire` and `pactl`: never needed with the source seam; they record that they ran.
const OTHER: &str = r#"#!/bin/sh
d='@DIR@'
[ "$1" = --probe ] && exit 0
echo "$0 $*" >> "$d/other.argv"
exit 1
"#;

struct Stubs {
    dir: PathBuf,
}

impl Stubs {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lau-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stubs = Stubs { dir };
        for (name, text) in [("pw-cat", PW_CAT), ("pipewire", OTHER), ("pactl", OTHER)] {
            let path = stubs.dir.join(name);
            std::fs::write(&path, text.replace("@DIR@", stubs.dir.to_str().unwrap())).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            stubs.probe(&path);
        }
        stubs
    }

    /// Runs the fresh stub once: another thread's fork may still hold a write handle on it
    /// (ETXTBSY) until that child execs.
    fn probe(&self, path: &Path) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match std::process::Command::new(path).arg("--probe").status() {
                Ok(status) if status.success() => return,
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {}
                other => panic!("stub probe: {other:?}"),
            }
            assert!(std::time::Instant::now() < deadline, "stub stayed busy");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The test config (the brief's values): stubs, the source seam, `stuck` 200 ms.
    fn config(&self) -> AudioConfig {
        AudioConfig {
            programs: Programs::in_dir(&self.dir),
            runtime_dir: self.dir.join("run"),
            sink: None,
            source: Some("lantern-test-source".into()),
            stuck: Duration::from_millis(200),
            restart_every: Duration::from_secs(60),
            ec_ready: Duration::from_millis(300),
        }
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(name)).ok()
    }

    fn starts(&self) -> usize {
        (1..)
            .take_while(|n| self.dir.join(format!("seq.{n}")).exists())
            .count()
    }

    fn argv(&self, n: usize) -> Option<Vec<String>> {
        let text = std::fs::read_to_string(self.dir.join(format!("argv.{n}"))).ok()?;
        Some(text.lines().map(str::to_owned).collect())
    }

    fn pid(&self, n: usize) -> Option<i32> {
        std::fs::read_to_string(self.dir.join(format!("pid.{n}")))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// Start numbers whose argv begins with `mode` (`--playback` / `--record`).
    fn started(&self, mode: &str) -> Vec<usize> {
        (1..=self.starts())
            .filter(|n| {
                self.argv(*n)
                    .is_some_and(|a| a.first().map(String::as_str) == Some(mode))
            })
            .collect()
    }

    fn pids(&self) -> Vec<i32> {
        std::fs::read_to_string(self.dir.join("pids"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }
}

impl Drop for Stubs {
    fn drop(&mut self) {
        let dir = self.dir.to_str().unwrap().as_bytes().to_vec();
        for pid in self.pids() {
            // Only a live stub of this test (its cmdline names the scratch dir).
            let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if alive(pid) && cmd.windows(dir.len()).any(|w| w == dir.as_slice()) {
                // SAFETY: plain kill(2) on a pid a stub of this test recorded.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The process exists and is not a zombie.
fn alive(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat.rsplit(')').next().unwrap_or("").trim_start();
            !state.starts_with('Z') && !state.starts_with('X')
        }
        Err(_) => false,
    }
}

/// Waits (letting the daemon run) until `cond` holds, at most `limit`.
async fn until(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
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

/// A scratch settings file holding `autoconnect = true` (so `dev` connects) plus `more`.
fn settings(more: &str) -> SettingsHandle {
    let dir = runtime_dir();
    let path = dir.join("settings.toml");
    std::fs::write(&path, format!("autoconnect = true\n{more}")).unwrap();
    SettingsHandle::new(Some(path))
}

/// A daemon with phone `dev` on a fresh fake helper, the stub audio part and `settings`.
async fn audio_rig(stubs: &Stubs, settings: Option<SettingsHandle>) -> (Daemon, FakeHelper) {
    let (mut helper, port) = FakeHelper::spawn().await;
    let parts = Parts {
        audio: Some(stubs.config()),
        settings,
        ..Default::default()
    };
    let daemon = start_daemon_parts(Some(port), parts);
    helper.next_session().await;
    (daemon, helper)
}

/// Connects a window for `pkg` (retrying until the phone is ready); returns the client, its
/// window id and the `open` the helper got.
async fn connect_window(
    sock: &Path,
    helper: &mut FakeHelper,
    pkg: &str,
) -> (UnixStream, u32, Frame) {
    let deadline = Instant::now() + STEP;
    let client = loop {
        let mut client = UnixStream::connect(sock).await.unwrap();
        send(&mut client, &open(pkg, 0, None)).await;
        match timeout(
            Duration::from_millis(200),
            lantern_proto::read_frame_async(&mut client),
        )
        .await
        {
            Err(_) => break client,
            Ok(Ok(Some(f))) if matches!(decode(&f), Control::Error { ref msg, .. } if msg == ipc::NOT_CONNECTED) =>
            {
                assert!(Instant::now() < deadline, "phone never became ready");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok(other) => panic!(
                "unexpected reply to open: {:?}",
                other.map(|f| f.map(|f| f.stream))
            ),
        }
    };
    let fwd = helper.next_not_bye().await;
    assert!(fwd.stream > 0);
    (client, fwd.stream, fwd)
}

/// [`connect_window`] plus the helper's `opened` (labelled `label`), read by the client.
async fn opened_window(
    sock: &Path,
    helper: &mut FakeHelper,
    pkg: &str,
    label: Option<&str>,
) -> (UnixStream, u32) {
    let (mut client, win, _) = connect_window(sock, helper, pkg).await;
    let opened = labelled_opened(win, label);
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    (client, win)
}

fn labelled_opened(win: u32, label: Option<&str>) -> Frame {
    control(
        win,
        Control::Opened {
            display: 7,
            task: 9,
            codec: "h264".into(),
            w: 1280,
            h: 800,
            moved: false,
            label: label.map(str::to_owned),
            work: false,
        },
    )
}

fn audio(win: u32, samples: &[u8]) -> Frame {
    Frame {
        kind: Kind::Audio,
        stream: win,
        payload: AudioBlock {
            pts_us: 1,
            format: 1,
            samples: samples.to_vec(),
        }
        .encode(),
    }
}

/// 10 ms of samples made of the synthetic secret's bytes (shifted by `k`).
fn secret_block(k: usize) -> Vec<u8> {
    SECRET.bytes().cycle().skip(k).take(1920).collect()
}

fn recording(win: u32, on: bool) -> Frame {
    control(win, Control::Recording { on })
}

fn audio_state(win: u32, sound: AudioOn, mic: AudioOn, mic_msg: Option<&str>) -> Frame {
    control(
        win,
        Control::AudioState {
            sound,
            mic,
            sound_msg: None,
            mic_msg: mic_msg.map(str::to_owned),
        },
    )
}

/// Window `win`'s audio in `lantern status`.
async fn win_audio(sock: &Path, win: u32) -> Option<WindowAudio> {
    status(sock)
        .await
        .windows
        .into_iter()
        .find(|w| w.id == win)
        .and_then(|w| w.audio)
}

/// Polls `lantern status` until window `win`'s audio satisfies `ok` (within 3 s).
async fn audio_until(sock: &Path, win: u32, ok: impl Fn(&WindowAudio) -> bool) -> WindowAudio {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let got = win_audio(sock, win).await;
        if let Some(a) = got.as_ref().filter(|a| ok(a)) {
            return a.clone();
        }
        assert!(
            Instant::now() < deadline,
            "window {win}'s audio stayed {got:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn half(state: AudioOn, msg: Option<&str>) -> AudioHalf {
    AudioHalf {
        state,
        msg: msg.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn open_carries_the_settings() {
    for (more, want) in [
        ("", r#""dpi":160}"#),
        ("app_sound = false\n", r#""dpi":160,"sound":false}"#),
        ("pc_microphone = false\n", r#""dpi":160,"mic":false}"#),
    ] {
        let stubs = Stubs::new();
        let (daemon, mut helper) = audio_rig(&stubs, Some(settings(more))).await;
        let (_client, _win, fwd) = connect_window(&daemon.sock, &mut helper, "com.example").await;
        let text = String::from_utf8(fwd.payload.clone()).unwrap();
        assert!(text.ends_with(want), "{more:?}: {text}");
        match decode(&fwd) {
            Control::Open { sound, mic, .. } => {
                assert_eq!(sound, !more.contains("app_sound"), "{text}");
                assert_eq!(mic, !more.contains("pc_microphone"), "{text}");
            }
            other => panic!("not an open: {other:?}"),
        }
        daemon.shutdown().await;
    }
}

#[tokio::test]
async fn without_an_audio_part_open_has_audio_off() {
    let (mut helper, port) = FakeHelper::spawn().await;
    let daemon = start_daemon_parts(Some(port), Parts::default());
    helper.next_session().await;
    let (_client, win, fwd) = connect_window(&daemon.sock, &mut helper, "com.example").await;
    assert!(
        matches!(
            decode(&fwd),
            Control::Open {
                sound: false,
                mic: false,
                ..
            }
        ),
        "{:?}",
        decode(&fwd)
    );
    // No audio part: no audio decision in the status either.
    assert_eq!(win_audio(&daemon.sock, win).await, None);
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_window_gets_no_audio_and_no_capture() {
    let stubs = Stubs::new();
    let (mut helper, port) = FakeHelper::spawn().await;
    let pids = AgentPids::new();
    let (mut parts, opens) = agent_parts(AgentLimits::default(), &pids);
    parts.audio = Some(stubs.config());
    let mut daemon = start_daemon_parts(Some(port), parts);
    daemon.pids = Some(pids);
    helper.next_session().await;
    // The agent's spawn is this test process: the window that connects next is the agent's.
    daemon.pids().spawning_as(std::process::id());
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app("com.example", None)).await;
    opens_until(&opens, 1).await;
    let (mut client, win, fwd) = connect_window(&daemon.sock, &mut helper, "com.example").await;
    let text = String::from_utf8(fwd.payload.clone()).unwrap();
    assert!(
        text.ends_with(r#""sound":false,"mic":false}"#),
        "an agent's open must carry both halves off: {text}"
    );
    let opened = labelled_opened(win, None);
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    assert!(agent.reply(id).await.is_ok());
    // A helper that records anyway (or plays) starts nothing on the PC.
    helper.send(recording(win, true));
    helper.send(audio(win, &[0u8; 1920]));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stubs.starts(), 0, "an agent's window got a PC child");
    let a = win_audio(&daemon.sock, win)
        .await
        .expect("an audio decision");
    assert_eq!(a.sound, half(AudioOn::Off, Some("opened by an agent")));
    assert_eq!(a.mic, half(AudioOn::Off, Some("opened by an agent")));
    assert_eq!(ipc::AGENT_AUDIO_MSG, "opened by an agent");
    assert!(!a.recording);
    daemon.shutdown().await;
}

#[tokio::test]
async fn sound_blocks_play_after_opened_and_never_reach_the_client() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (mut client, win, _) = connect_window(&daemon.sock, &mut helper, "com.example").await;
    // Before `opened`: dropped.
    helper.send(audio(win, &[9u8; 1920]));
    let opened = labelled_opened(win, Some("Tone"));
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    let mut want = Vec::new();
    for k in 0..3 {
        helper.send(audio(win, &secret_block(k)));
        want.extend(secret_block(k));
    }
    let played = until(Duration::from_secs(5), || {
        stubs.read("in.1").map(|b| b.len()) == Some(want.len())
    })
    .await;
    assert!(
        played,
        "in.1 = {:?} bytes",
        stubs.read("in.1").map(|b| b.len())
    );
    assert_eq!(stubs.read("in.1").unwrap(), want);
    assert_eq!(stubs.starts(), 1, "one player");
    let argv = stubs.argv(1).unwrap();
    assert_eq!(argv[0], "--playback");
    assert!(argv
        .iter()
        .any(|a| a.contains(&format!("node.name=\"lantern-sound-{win}\""))));
    assert!(
        argv.iter().any(|a| a.contains("media.name=\"Tone\"")),
        "{argv:?}"
    );
    assert_quiet_client(&mut client).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn capture_follows_recording_and_sends_kind_4_to_the_helper() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (mut client, win) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    helper.send(recording(win, true));
    let mut blocks = 0;
    let deadline = Instant::now() + Duration::from_secs(5);
    while blocks < 3 {
        let left = deadline.saturating_duration_since(Instant::now());
        let f = timeout(left, helper.from_daemon.recv())
            .await
            .expect("no microphone block reached the helper")
            .unwrap();
        if f.kind != Kind::Audio {
            continue;
        }
        assert_eq!(f.stream, win);
        assert_eq!(f.payload.len(), 1929);
        let block = AudioBlock::decode(&f.payload).unwrap();
        assert_eq!((block.format, block.samples.len()), (1, 1920));
        blocks += 1;
    }
    assert_eq!(stubs.started("--record"), [1]);
    let pid = stubs.pid(1).unwrap();
    assert!(alive(pid));
    helper.send(recording(win, false));
    assert!(
        until(Duration::from_secs(1), || !alive(pid)).await,
        "the record child outlived recording off"
    );
    assert_quiet_client(&mut client).await;
    daemon.shutdown().await;
}

/// A playing and recording window: (client, win, player pid, record pid).
async fn playing_and_recording(
    daemon: &Daemon,
    helper: &mut FakeHelper,
    stubs: &Stubs,
) -> (UnixStream, u32, i32, i32) {
    let (client, win) = opened_window(&daemon.sock, helper, "com.example", None).await;
    helper.send(audio(win, &[0u8; 1920]));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--playback").len()
            == 1)
        .await
    );
    helper.send(recording(win, true));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--record").len()
            == 1)
        .await
    );
    let player = stubs.pid(stubs.started("--playback")[0]).unwrap();
    let record = stubs.pid(stubs.started("--record")[0]).unwrap();
    assert!(until(Duration::from_secs(2), || alive(player) && alive(record)).await);
    (client, win, player, record)
}

#[tokio::test]
async fn capture_ends_when_the_window_closes() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (client, _win, player, record) = playing_and_recording(&daemon, &mut helper, &stubs).await;
    drop(client);
    assert!(
        until(Duration::from_secs(1), || !alive(record) && !alive(player)).await,
        "record alive={} player alive={}",
        alive(record),
        alive(player)
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn capture_ends_when_the_session_ends() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (_client, _win, player, record) = playing_and_recording(&daemon, &mut helper, &stubs).await;
    helper.die();
    assert!(
        until(Duration::from_secs(1), || !alive(record) && !alive(player)).await,
        "record alive={} player alive={}",
        alive(record),
        alive(player)
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn pc_microphone_off_closes_captures_at_once() {
    let stubs = Stubs::new();
    let handle = settings("");
    let (daemon, mut helper) = audio_rig(&stubs, Some(handle.clone())).await;
    let (_c1, w1) = opened_window(&daemon.sock, &mut helper, "com.example.one", None).await;
    let (_c2, w2) = opened_window(&daemon.sock, &mut helper, "com.example.two", None).await;
    helper.send(recording(w1, true));
    helper.send(recording(w2, true));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--record").len()
            == 2)
        .await
    );
    let pids: Vec<i32> = stubs
        .started("--record")
        .into_iter()
        .map(|n| stubs.pid(n).unwrap())
        .collect();
    handle.set(Key::PcMicrophone, false).unwrap();
    assert!(
        until(Duration::from_secs(3), || pids.iter().all(|p| !alive(*p))).await,
        "a capture outlived pc_microphone = false"
    );
    // None starts again for the windows open now.
    helper.send(recording(w1, false));
    helper.send(recording(w1, true));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        stubs.started("--record").len(),
        2,
        "a capture started again"
    );
    let a = win_audio(&daemon.sock, w1).await.unwrap();
    assert_eq!(a.mic.msg.as_deref(), Some(MIC_SETTING_OFF));
    assert_eq!(
        MIC_SETTING_OFF,
        "PC microphone turned off in Lantern settings"
    );
    assert!(!a.recording);
    daemon.shutdown().await;
}

/// G1 (fix round 1): `pc_microphone` off and on again before the hub runs (the watch coalesces
/// the pair into "on"): the off still ends the running capture and blocks the window.
#[tokio::test]
async fn pc_microphone_off_and_on_before_the_hub_runs_still_stops_the_capture() {
    let stubs = Stubs::new();
    let handle = settings("");
    let (daemon, mut helper) = audio_rig(&stubs, Some(handle.clone())).await;
    let (_c1, w1) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    helper.send(recording(w1, true));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--record").len()
            == 1)
        .await
    );
    let pid = stubs.pid(stubs.started("--record")[0]).unwrap();
    assert!(until(Duration::from_secs(2), || alive(pid)).await);
    // No await in between: the hub (same thread) sees only the final "on".
    handle.set(Key::PcMicrophone, false).unwrap();
    handle.set(Key::PcMicrophone, true).unwrap();
    assert!(
        until(Duration::from_secs(3), || !alive(pid)).await,
        "the capture outlived an off the hub saw only as on"
    );
    helper.send(recording(w1, false));
    helper.send(recording(w1, true));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        stubs.started("--record").len(),
        1,
        "the window was not blocked"
    );
    let a = win_audio(&daemon.sock, w1).await.unwrap();
    assert_eq!(a.mic, half(AudioOn::Unavailable, Some(MIC_SETTING_OFF)));
    daemon.shutdown().await;
}

/// D8: the setting goes off between a window's `open` and its `opened`: that window is
/// blocked too (the audio part did not know it yet).
#[tokio::test]
async fn pc_microphone_off_before_opened_blocks_the_window() {
    let stubs = Stubs::new();
    let handle = settings("");
    let (daemon, mut helper) = audio_rig(&stubs, Some(handle.clone())).await;
    let (mut client, win, fwd) = connect_window(&daemon.sock, &mut helper, "com.example").await;
    assert!(matches!(decode(&fwd), Control::Open { mic: true, .. }));
    handle.set(Key::PcMicrophone, false).unwrap();
    // The hub has seen the change once a new window's open says mic:false.
    let (_c2, _w2, fwd2) = connect_window(&daemon.sock, &mut helper, "com.example.two").await;
    assert!(matches!(decode(&fwd2), Control::Open { mic: false, .. }));
    // Back on: it applies to windows opened afterwards only; this one stays blocked.
    handle.set(Key::PcMicrophone, true).unwrap();
    let (_c3, _w3, fwd3) = connect_window(&daemon.sock, &mut helper, "com.example.three").await;
    assert!(matches!(decode(&fwd3), Control::Open { mic: true, .. }));
    let opened = labelled_opened(win, None);
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    helper.send(recording(win, true));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stubs.starts(), 0, "a blocked window got a capture");
    let a = win_audio(&daemon.sock, win).await.unwrap();
    assert_eq!(a.mic, half(AudioOn::Unavailable, Some(MIC_SETTING_OFF)));
    daemon.shutdown().await;
}

#[tokio::test]
async fn status_reports_each_half() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (_client, win) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    let a = win_audio(&daemon.sock, win)
        .await
        .expect("an audio decision");
    assert_eq!(a.sound, half(AudioOn::Pending, None));
    assert_eq!(a.mic, half(AudioOn::Pending, None));
    assert!(!a.recording);
    assert_eq!(a.echo, None);
    let why = "the phone's limit of audio rules is reached";
    helper.send(audio_state(
        win,
        AudioOn::On,
        AudioOn::Unavailable,
        Some(why),
    ));
    let a = audio_until(&daemon.sock, win, |a| a.sound.state == AudioOn::On).await;
    assert_eq!(a.mic, half(AudioOn::Unavailable, Some(why)));
    // A helper `pending` changes nothing.
    helper.send(audio_state(win, AudioOn::Pending, AudioOn::On, None));
    let a = audio_until(&daemon.sock, win, |a| a.mic.state == AudioOn::On).await;
    assert_eq!(a.sound, half(AudioOn::On, None));
    helper.send(recording(win, true));
    let a = audio_until(&daemon.sock, win, |a| a.recording).await;
    assert_eq!(
        a.echo,
        Some(EchoState::Off),
        "the source seam records without echo"
    );
    helper.send(audio(win, &[0u8; 1920]));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--playback").len()
            == 1)
        .await
    );
    let player = stubs.pid(stubs.started("--playback")[0]).unwrap();
    assert!(until(Duration::from_secs(2), || alive(player)).await);
    // SAFETY: kill(2) on the player stub this test started.
    unsafe { libc::kill(player, libc::SIGKILL) };
    let a = audio_until(&daemon.sock, win, |a| a.sound.state == AudioOn::Unavailable).await;
    assert_eq!(a.sound, half(AudioOn::Unavailable, Some(PLAYER_FAILED)));
    daemon.shutdown().await;
}

#[tokio::test]
async fn bad_audio_block_from_the_helper_is_dropped() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (mut client, win) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    helper.send(Frame {
        kind: Kind::Audio,
        stream: win,
        payload: vec![0, 0, 0, 0, 0, 1],
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stubs.starts(), 0, "a bad block started a player");
    assert_quiet_client(&mut client).await;
    // The session goes on: no new session, the window still answers.
    assert!(helper.sessions.try_recv().is_err(), "the session ended");
    assert_eq!(status(&daemon.sock).await.state, SessionState::Ready);
    helper.send(audio(win, &[0u8; 1920]));
    assert!(
        until(Duration::from_secs(5), || stubs.started("--playback").len()
            == 1)
        .await
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn audio_on_stream_0_from_the_helper_is_dropped() {
    let stubs = Stubs::new();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (mut client, win) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    helper.send(audio(0, &[0u8; 1920]));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stubs.starts(), 0);
    assert_quiet_client(&mut client).await;
    assert!(helper.sessions.try_recv().is_err(), "the session ended");
    let report = status(&daemon.sock).await;
    assert_eq!(report.state, SessionState::Ready);
    assert!(report.windows.iter().any(|w| w.id == win));
    daemon.shutdown().await;
}

#[tokio::test]
async fn two_phones_same_app_get_two_players() {
    let stubs = Stubs::new();
    let (mut a, pa) = FakeHelper::spawn().await;
    let (mut b, pb) = FakeHelper::spawn().await;
    let parts = Parts {
        audio: Some(stubs.config()),
        ..Default::default()
    };
    let daemon = start_phones(&[("pa", pa), ("pb", pb)], parts);
    a.next_session().await;
    b.next_session().await;
    let (_ca, wa) = open_window_on(&daemon.sock, &mut a, "com.example", "pa").await;
    let (_cb, wb) = open_window_on(&daemon.sock, &mut b, "com.example", "pb").await;
    assert_eq!((wa, wb), (1, 2));
    a.send(audio(wa, &[1u8; 1920]));
    b.send(audio(wb, &[2u8; 1920]));
    assert!(
        until(Duration::from_secs(5), || {
            (1..=2).all(|n| stubs.read(&format!("in.{n}")).map(|b| b.len()) == Some(1920))
        })
        .await
    );
    assert_eq!(stubs.starts(), 2);
    for n in 1..=2 {
        let argv = stubs.argv(n).unwrap();
        let node = argv
            .iter()
            .find_map(|a| a.split("node.name=\"").nth(1))
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let byte = match node.as_str() {
            "lantern-sound-1" => 1u8,
            "lantern-sound-2" => 2u8,
            other => panic!("node {other}"),
        };
        assert_eq!(
            stubs.read(&format!("in.{n}")).unwrap(),
            vec![byte; 1920],
            "{node}"
        );
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn hub_audio_logs_no_samples() {
    let stubs = Stubs::new();
    let mic: Vec<u8> = (0..1920)
        .map(|i| SECRET.as_bytes()[i % SECRET.len()])
        .collect();
    stubs.write("mic-bytes", &mic);
    let cap = capture::start();
    let (daemon, mut helper) = audio_rig(&stubs, None).await;
    let (_client, win) = opened_window(&daemon.sock, &mut helper, "com.example", None).await;
    for k in 0..5 {
        helper.send(audio(win, &secret_block(k)));
    }
    helper.send(Frame {
        kind: Kind::Audio,
        stream: win,
        payload: SECRET.as_bytes()[..6].to_vec(),
    });
    helper.send(audio(0, &secret_block(0)));
    helper.send(recording(win, true));
    let mut got = 0;
    while got < 5 {
        let f = helper.next().await;
        if f.kind == Kind::Audio {
            assert_eq!(AudioBlock::decode(&f.payload).unwrap().samples, mic);
            got += 1;
        }
    }
    helper.send(recording(win, false));
    tokio::time::sleep(Duration::from_millis(200)).await;
    daemon.shutdown().await;
    let text = cap.log.text();
    assert!(text.contains("audio: win="), "no audio line logged: {text}");
    assert!(!text.contains(SECRET), "a sample reached the log");
    let first: Vec<String> = SECRET.bytes().take(4).map(|b| b.to_string()).collect();
    assert!(
        !text.contains(&first.join(", ")),
        "sample bytes reached the log"
    );
    assert!(
        !text.contains(&first.join(",")),
        "sample bytes reached the log"
    );
    let hex: String = SECRET.bytes().take(4).map(|b| format!("{b:02x}")).collect();
    assert!(!text.contains(&hex), "sample bytes (hex) reached the log");
}
