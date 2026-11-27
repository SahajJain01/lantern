//! A window's PC player: `pw-cat --playback` fed from a ring by its own task, so `sound` never
//! waits on the pipe. A write pending for `stuck` kills the child; a dead player is started
//! again by a later block, at most once per `restart_every`.

use std::future::Future;
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::process::Child;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

use super::ring::Ring;
use super::PLAYER_RING;
use super::{child, props, AudioEvent, Ctx, Note, PcState, What, WindowMeta, PLAYER_FAILED};

/// The `pw-cat` arguments of a player (Decision 6: no `--target` unless the sink seam is set).
pub fn player_args(props: &str, sink: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "--playback",
        "--raw",
        "--format",
        "s16",
        "--rate",
        "48000",
        "--channels",
        "2",
        "--latency",
        "40ms",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(sink) = sink {
        args.extend(["--target".to_string(), sink.to_string()]);
    }
    args.extend(["-P".to_string(), props.to_string(), "-".to_string()]);
    args
}

pub(super) struct Player {
    pub(super) state: PcState,
    live: Option<Live>,
    /// The last start attempt; another waits `restart_every` after it.
    last_start: Option<Instant>,
    /// Blocks queued for a player, and blocks dropped (no player, or its ring full).
    played: u64,
    dropped: u64,
}

/// A running player child: its number, ring, wake-up and feeding task.
struct Live {
    n: u64,
    ring: Arc<Mutex<Ring>>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for Live {
    fn drop(&mut self) {
        // The task owns the child (kill_on_drop): aborting it kills the child.
        self.task.abort();
    }
}

impl Player {
    pub(super) fn new() -> Self {
        Player {
            state: PcState::Idle,
            live: None,
            last_start: None,
            played: 0,
            dropped: 0,
        }
    }

    pub(super) fn sound(
        &mut self,
        ctx: &Ctx,
        seq: &mut u64,
        win: u32,
        meta: &WindowMeta,
        samples: &[u8],
        now: Instant,
    ) {
        if self.live.is_none() {
            let every = ctx.config.restart_every;
            if self
                .last_start
                .is_some_and(|t| now.saturating_duration_since(t) < every)
            {
                self.dropped += 1;
                return;
            }
            self.last_start = Some(now);
            *seq += 1;
            let n = *seq;
            // Only queues the start: the spawner forks, the feeding task gets the child, and
            // blocks arriving meanwhile wait in the ring.
            self.live = Some(start(ctx, win, n, meta));
            self.state = PcState::Running;
        }
        let live = self.live.as_ref().expect("a live player");
        live.ring.lock().unwrap().push(samples.to_vec());
        live.wake.notify_one();
        self.played += 1;
    }

    /// Ends the player; returns (played, dropped) block counts.
    pub(super) fn stop(&mut self) -> (u64, u64) {
        self.end();
        self.state = PcState::Idle;
        (self.played, self.dropped)
    }

    fn end(&mut self) {
        if let Some(live) = self.live.take() {
            self.dropped += live.ring.lock().unwrap().dropped();
        }
    }

    pub(super) fn on_note(&mut self, note: &Note) {
        if self.live.as_ref().map(|l| l.n) != Some(note.n) {
            return; // an older child's news
        }
        self.end();
        self.state = PcState::Failed(PLAYER_FAILED);
        if let What::NotStarted(error) = note.what {
            tracing::warn!(
                win = note.win,
                n = note.n,
                %error,
                "audio: the PC player could not start; next try in a minute at the earliest"
            );
        } else {
            tracing::warn!(
                win = note.win,
                n = note.n,
                why = %note.what.label(),
                dropped = self.dropped,
                "audio: the PC player stopped"
            );
        }
    }
}

fn start(ctx: &Ctx, win: u32, n: u64, meta: &WindowMeta) -> Live {
    let config = &ctx.config;
    let props = props(meta, &format!("lantern-sound-{win}"));
    let args = player_args(&props, config.sink.as_deref());
    let child = child::submit(
        &config.programs.pw_cat,
        &args,
        Stdio::piped(),
        Stdio::null(),
    );
    let ring = Arc::new(Mutex::new(Ring::new(PLAYER_RING)));
    let wake = Arc::new(Notify::new());
    let task = tokio::spawn(feed(
        child,
        ring.clone(),
        wake.clone(),
        config.stuck,
        ctx.events.clone(),
        win,
        n,
    ));
    Live {
        n,
        ring,
        wake,
        task,
    }
}

/// Waits for the child, then writes the ring's blocks to it in order until the child exits,
/// its pipe breaks or a write stays pending for `stuck`; then kills and reaps it and reports
/// why.
async fn feed(
    child: impl Future<Output = io::Result<Child>>,
    ring: Arc<Mutex<Ring>>,
    wake: Arc<Notify>,
    stuck: Duration,
    events: mpsc::UnboundedSender<AudioEvent>,
    win: u32,
    n: u64,
) {
    let send = |what| {
        let _ = events.send(AudioEvent::Player(Note { win, n, what }));
    };
    let mut child = match child.await {
        Ok(child) => child,
        Err(e) => return send(What::NotStarted(e.kind())),
    };
    tracing::debug!(win, n, "audio: PC player started");
    let mut stdin = child.stdin.take().expect("piped stdin");
    let what = loop {
        let block = ring.lock().unwrap().pop();
        match block {
            Some(block) => match tokio::time::timeout(stuck, stdin.write_all(&block)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => break What::Exited,
                Err(_) => break What::Stuck,
            },
            None => {
                tokio::select! {
                    _ = wake.notified() => {}
                    _ = child.wait() => break What::Exited,
                }
            }
        }
    };
    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    send(what);
}

#[cfg(test)]
mod tests {
    use super::super::stubs::{self, alive, meta, pump, rt, wait, Stubs};
    use super::super::*;
    use std::time::Duration;

    fn exact(mid: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = [
            "--playback",
            "--raw",
            "--format",
            "s16",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--latency",
            "40ms",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(mid.iter().map(|s| s.to_string()));
        v.extend(["-P".to_string(), "{ P }".to_string(), "-".to_string()]);
        v
    }

    #[test]
    fn player_args_are_exact() {
        assert_eq!(player_args("{ P }", None), exact(&[]));
        assert_eq!(
            player_args("{ P }", Some("lantern-test-sink")),
            exact(&["--target", "lantern-test-sink"])
        );
    }

    fn block(i: usize) -> Vec<u8> {
        (0..BLOCK_BYTES)
            .map(|j| ((i * 7 + j) % 251) as u8)
            .collect()
    }

    #[test]
    fn player_starts_on_the_first_block_and_plays_in_order() {
        let stubs = Stubs::new();
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            assert_eq!(audio.state(3).player, PcState::Idle);
            let now = Instant::now();
            let mut want = Vec::new();
            for i in 0..3 {
                audio.sound(3, &block(i), now);
                want.extend(block(i));
            }
            assert_eq!(audio.state(3).player, PcState::Running);
            let ok = wait(Duration::from_secs(5), || {
                stubs.read("in.1").map(|b| b.len()) == Some(3 * BLOCK_BYTES)
            })
            .await;
            assert!(ok, "in.1 never held the three blocks");
            assert_eq!(stubs.read("in.1").unwrap(), want);
            assert_eq!(stubs.starts(), 1);
            let argv = stubs.argv(1).unwrap();
            assert_eq!(argv[0], "--playback");
            assert!(!argv.contains(&"--target".to_string()), "{argv:?}");
            assert!(argv
                .iter()
                .any(|a| a.contains("node.name=\"lantern-sound-3\"")));
            assert_eq!(audio.state(3).player, PcState::Running);
        });
    }

    #[test]
    fn stuck_player_is_killed_and_sound_never_blocks() {
        let stubs = Stubs::new();
        stubs.write("no-read", "");
        crate::test_log::logs(|log| {
            rt().block_on(async {
                let mut config = stubs.config();
                config.stuck = Duration::from_millis(200);
                let mut audio = Audio::new(config);
                audio.opened(3, meta());
                let t0 = Instant::now();
                // Each call returns at once; the feeding task gets a turn between calls, so
                // the pipe fills and a write is left pending.
                for i in 0..500 {
                    audio.sound(3, &block(i), Instant::now());
                    tokio::task::yield_now().await;
                }
                assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
                assert!(wait(Duration::from_secs(5), || !stubs.pids().is_empty()).await);
                let pid = stubs.pids()[0];
                let gone = pump(&mut audio, Duration::from_millis(1200), |a| {
                    !alive(pid) && a.state(3).player == PcState::Failed(PLAYER_FAILED)
                })
                .await;
                assert!(gone, "stub alive={} state={:?}", alive(pid), audio.state(3));
                assert!(t0.elapsed() < Duration::from_millis(200 + 1000 + 1000));
                assert_eq!(log.count("WARN", "win=3"), 1, "{}", log.text());
                assert_eq!(stubs.starts(), 1);
            });
        });
    }

    #[test]
    fn idle_player_is_not_stuck() {
        let stubs = Stubs::new();
        rt().block_on(async {
            let mut config = stubs.config();
            config.stuck = Duration::from_millis(100);
            let mut audio = Audio::new(config);
            audio.opened(3, meta());
            audio.sound(3, &block(0), Instant::now());
            let ok = wait(Duration::from_secs(5), || {
                stubs.read("in.1").map(|b| b.len()) == Some(BLOCK_BYTES)
            })
            .await;
            assert!(ok);
            let pid = stubs.pids()[0];
            pump(&mut audio, Duration::from_millis(300), |_| false).await;
            assert!(alive(pid), "an idle player was killed");
            assert_eq!(audio.state(3).player, PcState::Running);
            // The first block after the pause is played.
            audio.sound(3, &block(1), Instant::now());
            let ok = wait(Duration::from_secs(5), || {
                stubs.read("in.1").map(|b| b.len()) == Some(2 * BLOCK_BYTES)
            })
            .await;
            assert!(ok);
        });
    }

    #[test]
    fn dead_player_restarts_at_most_once_a_minute() {
        let stubs = Stubs::new();
        stubs.write("exit-now", "");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            let now = Instant::now();
            audio.sound(3, &block(0), now);
            let failed = pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).player == PcState::Failed(PLAYER_FAILED)
            })
            .await;
            assert!(failed, "{:?}", audio.state(3));
            audio.sound(3, &block(1), now + Duration::from_secs(1));
            pump(&mut audio, Duration::from_millis(200), |_| false).await;
            assert_eq!(stubs.starts(), 1);
            audio.sound(3, &block(2), now + Duration::from_secs(61));
            assert!(wait(Duration::from_secs(5), || stubs.argv(2).is_some()).await);
            assert_eq!(stubs.starts(), 2);
        });
    }

    #[test]
    fn missing_pw_cat_is_reported_once_a_minute() {
        let empty = std::env::temp_dir().join(format!("au-empty-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let stubs = Stubs::new();
        crate::test_log::logs(|log| {
            rt().block_on(async {
                let mut config = stubs.config();
                config.programs = Programs::in_dir(&empty);
                let mut audio = Audio::new(config);
                audio.opened(3, meta());
                let now = Instant::now();
                audio.sound(3, &block(0), now);
                let failed = pump(&mut audio, Duration::from_secs(5), |a| {
                    a.state(3).player == PcState::Failed(PLAYER_FAILED)
                })
                .await;
                assert!(failed, "{:?}", audio.state(3));
                for i in 1..100u64 {
                    let at = now + Duration::from_millis(i * 590);
                    audio.sound(3, &block(i as usize), at);
                    pump(&mut audio, Duration::from_millis(1), |_| false).await;
                }
                pump(&mut audio, Duration::from_millis(100), |_| false).await;
                assert_eq!(audio.state(3).player, PcState::Failed(PLAYER_FAILED));
                assert_eq!(log.text().lines().count(), 1, "{}", log.text());
                assert_eq!(log.count("WARN", "win=3"), 1);
                audio.sound(3, &block(0), now + Duration::from_secs(61));
                pump(&mut audio, Duration::from_secs(5), |_| {
                    log.text().lines().count() >= 2
                })
                .await;
                assert_eq!(log.text().lines().count(), 2, "{}", log.text());
                assert_eq!(log.count("WARN", "win=3"), 2);
            });
        });
        let _ = std::fs::remove_dir(&empty);
    }

    /// The spawner, not the caller's thread, is the children's death-signal parent: a player
    /// started from a thread that then exits lives on.
    #[test]
    fn player_outlives_the_thread_that_started_it() {
        let stubs = Stubs::new();
        stubs.write("no-read", "");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let audio = Arc::new(std::sync::Mutex::new(Audio::new(stubs.config())));
        let handle = rt.handle().clone();
        let starter = {
            let audio = audio.clone();
            std::thread::spawn(move || {
                let _rt = handle.enter();
                let mut audio = audio.lock().unwrap();
                audio.opened(3, meta());
                audio.sound(3, &block(0), Instant::now());
            })
        };
        starter.join().unwrap(); // the starting thread is gone
        rt.block_on(async {
            assert!(wait(Duration::from_secs(5), || !stubs.pids().is_empty()).await);
            let pid = stubs.pids()[0];
            // Stays alive for well past the starter's exit.
            let died = wait(Duration::from_millis(1200), || !alive(pid)).await;
            assert!(!died, "the player died with the thread that started it");
        });
        drop(audio);
        drop(rt);
    }

    /// `sound` never waits for a fork: with the spawner holding this stub's start, calls return
    /// at once and the blocks are played once the child arrives.
    #[test]
    fn sound_returns_while_the_spawner_is_busy() {
        let stubs = Stubs::new();
        child::test_hold::set(&stubs.dir.join("pw-cat"), Duration::from_millis(600));
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            let t0 = Instant::now();
            let mut want = Vec::new();
            for i in 0..3 {
                audio.sound(3, &block(i), Instant::now());
                want.extend(block(i));
            }
            assert!(
                t0.elapsed() < Duration::from_millis(100),
                "{:?}",
                t0.elapsed()
            );
            assert_eq!(audio.state(3).player, PcState::Running);
            assert_eq!(stubs.starts(), 0, "the hold did not hold");
            let ok = wait(Duration::from_secs(5), || {
                stubs.read("in.1").map(|b| b.len()) == Some(3 * BLOCK_BYTES)
            })
            .await;
            assert!(ok, "the queued blocks were not played");
            assert!(t0.elapsed() >= Duration::from_millis(600));
            assert_eq!(stubs.read("in.1").unwrap(), want);
        });
    }

    const SECRET: &str = "zq7-agent-secret-5813";

    #[test]
    fn audio_logs_no_samples() {
        let stubs = Stubs::new();
        let secret_block: Vec<u8> = SECRET.bytes().cycle().take(BLOCK_BYTES).collect();
        stubs.write("mic-bytes", secret_block.repeat(4));
        stubs.write("stub-bytes", (4 * BLOCK_BYTES).to_string());
        stubs.write("default-source", "alsa_input.x\n");
        crate::test_log::logs(|log| {
            rt().block_on(async {
                let mut config = stubs.config();
                // Long enough for a loaded machine's first bytes; then the silent stub is
                // killed as stuck, so the failure path logs too.
                config.stuck = Duration::from_millis(1000);
                let mut audio = Audio::new(config);
                audio.opened(3, meta());
                for _ in 0..5 {
                    audio.sound(3, &secret_block, Instant::now());
                }
                let mic = Arc::new(stubs::Mic::default());
                audio.recording(3, true, false, mic.clone(), Instant::now());
                let got = wait(Duration::from_secs(5), || {
                    mic.blocks.lock().unwrap().len() == 4
                })
                .await;
                assert!(got);
                // The capture produces nothing more: it is killed as stuck and logged.
                let failed = pump(&mut audio, Duration::from_secs(5), |a| {
                    a.state(3).capture == PcState::Failed(CAPTURE_FAILED)
                })
                .await;
                assert!(failed, "{:?}", audio.state(3));
                audio.close(3);
                pump(&mut audio, Duration::from_millis(100), |_| false).await;
            });
            let text = log.text();
            assert!(!text.contains("zq7"), "a sample reached the log:\n{text}");
            assert!(!text.contains(SECRET));
            assert!(text.lines().count() >= 2, "{text}");
            for line in text.lines() {
                assert!(
                    line.contains("win=3") || line.contains("stopped="),
                    "{line}"
                );
            }
            assert_eq!(log.count("DEBUG", "played=5"), 1, "LOG:\n{text}");
            assert_eq!(log.count("DEBUG", "blocks=4"), 1, "LOG:\n{text}");
            assert_eq!(log.count("WARN", "why=stuck"), 1, "LOG:\n{text}");
        });
    }
}
