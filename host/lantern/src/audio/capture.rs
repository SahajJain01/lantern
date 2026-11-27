//! A window's PC capture: `pw-cat --record` of the PC's default input (or the echo canceller's
//! source), run by its own task while the window's app records; blocks go to a [`MicOut`].
//!
//! The task decides the target (the source seam; else the default source read with `pactl`,
//! refused when unreadable or a monitor; with echo cancellation the canceller's source once it
//! appears), runs the child, and after a failure or refusal tries again `restart_every` after
//! the previous attempt. Aborting the task (recording off, close, mic off, drop) drops the child
//! and the canceller lease, which kills them.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::child::Stop;
use super::echo::{Echo, Lease};
use super::TOOL_LIMIT;
use super::{child, props, AudioConfig, AudioEvent, Ctx, EchoUse, MicOut, Note, PcState, What};
use super::{WindowMeta, BLOCK_BYTES, CAPTURE_FAILED, EC_SOURCE, MONITOR_INPUT, NO_INPUT};

/// How often a capture looks for the canceller's source.
const EC_POLL: Duration = Duration::from_millis(100);

/// The `pw-cat` arguments of a capture (`--target` only for the canceller's source or the
/// source seam).
pub fn capture_args(props: &str, target: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "--record",
        "--raw",
        "--format",
        "s16",
        "--rate",
        "48000",
        "--channels",
        "2",
        "--latency",
        "20ms",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(target) = target {
        args.extend(["--target".to_string(), target.to_string()]);
    }
    args.extend(["-P".to_string(), props.to_string(), "-".to_string()]);
    args
}

/// A source that records what an output plays.
pub fn is_monitor(name: &str) -> bool {
    name.trim().ends_with(".monitor")
}

pub(super) struct Capture {
    pub(super) state: PcState,
    pub(super) echo: Option<EchoUse>,
    run: Option<Run>,
    /// When this window's last capture attempt failed or was refused, set by the capture task
    /// itself (so it holds even when the app toggles recording before the hub handled the
    /// failure); the next start waits until `restart_every` after it.
    last_fail: Arc<Mutex<Option<Instant>>>,
}

/// A capture task (its number and stop flag). Dropping it sets the flag (from then on no block
/// is offered and no `pw-cat` is requested) and aborts the task, which kills its children.
struct Run {
    n: u64,
    stop: Arc<Stop>,
    task: JoinHandle<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.stop();
        self.task.abort();
    }
}

impl Capture {
    pub(super) fn new() -> Self {
        Capture {
            state: PcState::Idle,
            echo: None,
            run: None,
            last_fail: Arc::new(Mutex::new(None)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start(
        &mut self,
        ctx: &Ctx,
        echo: &Arc<Echo>,
        seq: &mut u64,
        win: u32,
        meta: &WindowMeta,
        echo_cancel: bool,
        mic: Arc<dyn MicOut>,
        now: Instant,
    ) {
        if self.run.is_some() {
            return; // already capturing (or starting)
        }
        if ctx.config.source.as_deref().is_some_and(is_monitor) {
            self.state = PcState::Refused(MONITOR_INPUT);
            self.echo = None;
            tracing::warn!(
                win,
                "audio: PC capture refused: the source seam is a monitor"
            );
            return;
        }
        *seq += 1;
        let n = *seq;
        let every = ctx.config.restart_every;
        let delay = self
            .last_fail
            .lock()
            .unwrap()
            .map(|t| (t + every).saturating_duration_since(now))
            .unwrap_or_default();
        let stop = Arc::new(Stop::default());
        let job = Job {
            last_fail: self.last_fail.clone(),
            stop: stop.clone(),
            config: ctx.config.clone(),
            events: ctx.events.clone(),
            echo: echo.clone(),
            win,
            n,
            props: props(meta, &format!("lantern-mic-{win}")),
            echo_cancel,
            mic,
        };
        self.run = Some(Run {
            n,
            stop,
            task: tokio::spawn(job.run(delay)),
        });
        tracing::debug!(win, n, echo_cancel, "audio: PC capture starting");
    }

    /// Ends the capture (if any); true when one ran or was starting.
    pub(super) fn stop(&mut self, win: u32) -> bool {
        self.state = PcState::Idle;
        self.echo = None;
        match self.run.take() {
            Some(run) => {
                tracing::debug!(win, n = run.n, "audio: PC capture stopped");
                true
            }
            None => false,
        }
    }

    pub(super) fn on_note(&mut self, note: &Note, _now: Instant) {
        if self.run.as_ref().map(|r| r.n) != Some(note.n) {
            return; // a stopped capture's news
        }
        match note.what {
            What::Running(echo) => {
                self.state = PcState::Running;
                self.echo = Some(echo);
                tracing::debug!(
                    win = note.win,
                    n = note.n,
                    ?echo,
                    "audio: PC capture running"
                );
            }
            What::Refused(why) => {
                self.state = PcState::Refused(why);
                self.echo = None;
                tracing::warn!(
                    win = note.win,
                    n = note.n,
                    "audio: PC capture refused: {why}"
                );
            }
            What::Failed | What::Exited | What::Stuck | What::NotStarted(_) => {
                self.state = PcState::Failed(CAPTURE_FAILED);
                self.echo = None;
                tracing::warn!(
                    win = note.win,
                    n = note.n,
                    why = %note.what.label(),
                    "audio: the PC capture stopped"
                );
            }
        }
    }
}

/// What a capture task needs.
struct Job {
    last_fail: Arc<Mutex<Option<Instant>>>,
    stop: Arc<Stop>,
    config: Arc<AudioConfig>,
    events: mpsc::UnboundedSender<AudioEvent>,
    echo: Arc<Echo>,
    win: u32,
    n: u64,
    props: String,
    echo_cancel: bool,
    mic: Arc<dyn MicOut>,
}

impl Job {
    fn send(&self, what: What) {
        let note = Note {
            win: self.win,
            n: self.n,
            what,
        };
        let _ = self.events.send(AudioEvent::Capture(note));
    }

    async fn run(self, delay: Duration) {
        tokio::time::sleep(delay).await;
        loop {
            let started = tokio::time::Instant::now();
            let Some(what) = self.once().await else {
                return; // stopped
            };
            if !matches!(what, What::Running(_)) {
                *self.last_fail.lock().unwrap() = Some(Instant::now());
            }
            self.send(what);
            tokio::time::sleep_until(started + self.config.restart_every).await;
        }
    }

    /// One capture attempt, from the target's choice to the child's end; returns why it ended
    /// (`None`: stopped).
    async fn once(&self) -> Option<What> {
        let config = &self.config;
        let (target, echo_use, _lease): (Option<String>, EchoUse, Option<Lease>) = match &config
            .source
        {
            Some(seam) => (Some(seam.clone()), EchoUse::Off, None),
            None => {
                match default_source(config).await {
                    None => return Some(What::Refused(NO_INPUT)),
                    Some(name) if is_monitor(&name) => return Some(What::Refused(MONITOR_INPUT)),
                    Some(_) => {}
                }
                if self.echo_cancel {
                    self.canceller().await
                } else {
                    (None, EchoUse::Off, None)
                }
            }
        };
        let args = capture_args(&self.props, target.as_deref());
        // Queued only while not stopped: after a stop returns no `pw-cat` is requested.
        let pending = child::submit_unless(
            &self.stop,
            &config.programs.pw_cat,
            &args,
            Stdio::null(),
            Stdio::piped(),
        )?;
        let mut child = match pending.await {
            Ok(child) => child,
            Err(e) => {
                tracing::debug!(win = self.win, n = self.n, error = %e.kind(), "audio: PC capture could not start");
                return Some(What::Failed);
            }
        };
        let mut out = child.stdout.take().expect("piped stdout");
        self.send(What::Running(echo_use));
        let mut counts = Counts {
            win: self.win,
            n: self.n,
            blocks: 0,
            dropped: 0,
        };
        let what = loop {
            let mut block = vec![0u8; BLOCK_BYTES];
            match tokio::time::timeout(config.stuck, out.read_exact(&mut block)).await {
                // Handed over under the stop flag: after a stop returns, no block is offered.
                Ok(Ok(_)) => match self.stop.while_running(|| self.mic.offer(block)) {
                    Some(true) => counts.blocks += 1,
                    Some(false) => counts.dropped += 1,
                    None => break None,
                },
                Ok(Err(_)) => break Some(What::Exited),
                Err(_) => break Some(What::Stuck),
            }
        };
        drop(counts);
        let _ = child.start_kill();
        let _ = child.wait().await;
        what
    }

    /// Joins the canceller and waits up to `ec_ready` for its source: the target and lease
    /// when it appears, else no target (the default source) and `Unavailable`.
    async fn canceller(&self) -> (Option<String>, EchoUse, Option<Lease>) {
        let lease = match self.echo.acquire().await {
            Ok(lease) => lease,
            Err(e) => {
                tracing::warn!(win = self.win, n = self.n, error = %e.kind(), "audio: the echo canceller could not start");
                return (None, EchoUse::Unavailable, None);
            }
        };
        let deadline = tokio::time::Instant::now() + self.config.ec_ready;
        loop {
            if has_ec_source(&self.config).await {
                return (Some(EC_SOURCE.to_string()), EchoUse::On, Some(lease));
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(
                    win = self.win,
                    n = self.n,
                    "audio: the echo canceller's source did not appear; recording without it"
                );
                return (None, EchoUse::Unavailable, None);
            }
            tokio::time::sleep(EC_POLL.min(deadline - tokio::time::Instant::now())).await;
        }
    }
}

/// The capture's block counts, logged when it ends (also when its task is aborted).
struct Counts {
    win: u32,
    n: u64,
    blocks: u64,
    dropped: u64,
}

impl Drop for Counts {
    fn drop(&mut self) {
        tracing::debug!(
            win = self.win,
            n = self.n,
            blocks = self.blocks,
            dropped = self.dropped,
            "audio: PC capture ended"
        );
    }
}

/// `pactl` with `args`, its stdout when it exits 0 within [`TOOL_LIMIT`].
async fn pactl(config: &AudioConfig, args: &[&str]) -> Option<String> {
    let child = child::spawn(&config.programs.pactl, args, Stdio::null(), Stdio::piped())
        .await
        .ok()?;
    let out = tokio::time::timeout(TOOL_LIMIT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The PC's default source's name, `None` when unreadable or empty.
async fn default_source(config: &AudioConfig) -> Option<String> {
    let name = pactl(config, &["get-default-source"]).await?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `pactl list short sources` lists the canceller's source (the second field).
async fn has_ec_source(config: &AudioConfig) -> bool {
    pactl(config, &["list", "short", "sources"])
        .await
        .is_some_and(|text| {
            text.lines()
                .any(|l| l.split_whitespace().nth(1) == Some(EC_SOURCE))
        })
}

#[cfg(test)]
mod tests {
    use super::super::stubs::{self, alive, meta, pump, rt, wait, Stubs};
    use super::super::*;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    fn exact(mid: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = [
            "--record",
            "--raw",
            "--format",
            "s16",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--latency",
            "20ms",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(mid.iter().map(|s| s.to_string()));
        v.extend(["-P".to_string(), "{ P }".to_string(), "-".to_string()]);
        v
    }

    #[test]
    fn capture_args_are_exact() {
        assert_eq!(capture_args("{ P }", None), exact(&[]));
        assert_eq!(
            capture_args("{ P }", Some(EC_SOURCE)),
            exact(&["--target", EC_SOURCE])
        );
    }

    #[test]
    fn is_monitor_names() {
        assert!(is_monitor("alsa_output.x.monitor"));
        assert!(is_monitor("x.monitor\n"));
        assert!(!is_monitor("alsa_input.x"));
        assert!(!is_monitor(EC_SOURCE));
    }

    fn mic() -> Arc<dyn MicOut> {
        Arc::new(stubs::Mic::default())
    }

    async fn running(audio: &mut Audio, win: u32) -> bool {
        pump(audio, Duration::from_secs(5), |a| {
            a.state(win).capture == PcState::Running
        })
        .await
    }

    #[test]
    fn capture_args_never_name_a_monitor() {
        let stubs = Stubs::new();
        rt().block_on(async {
            let mut config = stubs.config();
            config.source = Some("x.monitor".into());
            let mut audio = Audio::new(config);
            audio.opened(3, meta());
            audio.recording(3, true, true, mic(), Instant::now());
            pump(&mut audio, Duration::from_millis(300), |_| false).await;
            assert_eq!(audio.state(3).capture, PcState::Refused(MONITOR_INPUT));
            assert_eq!(stubs.starts(), 0);
            assert!(stubs.pipewire_pids().is_empty());
            stubs.assert_no_monitor();
        });
    }

    #[test]
    fn capture_targets_the_seam_without_echo() {
        let stubs = Stubs::new();
        rt().block_on(async {
            let mut config = stubs.config();
            config.source = Some("lantern-test-source".into());
            let mut audio = Audio::new(config);
            audio.opened(3, meta());
            audio.recording(3, true, true, mic(), Instant::now());
            assert!(running(&mut audio, 3).await, "{:?}", audio.state(3));
            assert!(wait(Duration::from_secs(5), || stubs.argv(1).is_some()).await);
            let argv = stubs.argv(1).unwrap();
            let at = argv.iter().position(|a| a == "--target").expect("a target");
            assert_eq!(argv[at + 1], "lantern-test-source");
            assert!(argv
                .iter()
                .any(|a| a.contains("node.name=\"lantern-mic-3\"")));
            assert!(stubs.pipewire_pids().is_empty(), "the canceller started");
            assert!(stubs.read("pactl.argv").is_none(), "pactl ran");
            assert_eq!(audio.state(3).echo, Some(EchoUse::Off));
            stubs.assert_no_monitor();
        });
    }

    #[test]
    fn default_source_capture_has_no_target() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await, "{:?}", audio.state(3));
            assert!(wait(Duration::from_secs(5), || stubs.argv(1).is_some()).await);
            let argv = stubs.argv(1).unwrap();
            assert_eq!(argv[0], "--record");
            assert!(!argv.contains(&"--target".to_string()), "{argv:?}");
            assert_eq!(audio.state(3).echo, Some(EchoUse::Off));
            assert!(stubs.pipewire_pids().is_empty());
            stubs.assert_no_monitor();
        });
    }

    #[test]
    fn capture_refuses_a_monitor_default() {
        for (default, why) in [
            ("alsa_output.x.monitor\n", MONITOR_INPUT),
            ("", NO_INPUT),
            ("\n", NO_INPUT),
        ] {
            let stubs = Stubs::new();
            stubs.write("default-source", default);
            rt().block_on(async {
                let mut audio = Audio::new(stubs.config());
                audio.opened(3, meta());
                audio.recording(3, true, true, mic(), Instant::now());
                let refused = pump(&mut audio, Duration::from_secs(5), |a| {
                    a.state(3).capture == PcState::Refused(why)
                })
                .await;
                assert!(refused, "{default:?}: {:?}", audio.state(3));
                pump(&mut audio, Duration::from_millis(200), |_| false).await;
                assert_eq!(stubs.starts(), 0, "{default:?}");
                assert!(stubs.pipewire_pids().is_empty(), "{default:?}");
                stubs.assert_no_monitor();
            });
        }
        // No `default-source` at all: pactl fails.
        let stubs = Stubs::new();
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.recording(3, true, false, mic(), Instant::now());
            let refused = pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).capture == PcState::Refused(NO_INPUT)
            })
            .await;
            assert!(refused, "{:?}", audio.state(3));
            assert_eq!(stubs.starts(), 0);
        });
    }

    #[test]
    fn capture_blocks_reach_mic_out() {
        for drop_all in [false, true] {
            let stubs = Stubs::new();
            stubs.write("default-source", "alsa_input.x\n");
            stubs.write("stub-bytes", "19200");
            crate::test_log::logs(|log| {
                rt().block_on(async {
                    let mut audio = Audio::new(stubs.config());
                    audio.opened(3, meta());
                    let out = Arc::new(stubs::Mic {
                        drop_all,
                        ..Default::default()
                    });
                    audio.recording(3, true, false, out.clone(), Instant::now());
                    let ten = wait(Duration::from_secs(5), || {
                        out.offers.load(Ordering::SeqCst) == 10
                    })
                    .await;
                    assert!(ten, "offers {}", out.offers.load(Ordering::SeqCst));
                    let blocks = out.blocks.lock().unwrap().clone();
                    if drop_all {
                        assert!(blocks.is_empty());
                    } else {
                        assert_eq!(blocks.len(), 10);
                        assert!(blocks.iter().all(|b| b.len() == BLOCK_BYTES));
                    }
                    audio.recording(3, false, false, out.clone(), Instant::now());
                    pump(&mut audio, Duration::from_millis(100), |_| false).await;
                });
                let want = if drop_all { "dropped=10" } else { "blocks=10" };
                assert_eq!(log.count("DEBUG", want), 1, "{}", log.text());
            });
            stubs.assert_no_monitor();
        }
    }

    #[test]
    fn capture_only_between_recording_on_and_off() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            assert!(stubs.pids().is_empty());
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await);
            assert!(wait(Duration::from_secs(5), || stubs.pids().len() == 1).await);
            assert_eq!(stubs.starts(), 1);
            let pid = stubs.pids()[0];
            audio.recording(3, false, false, mic(), Instant::now());
            assert_eq!(audio.state(3).capture, PcState::Idle);
            assert_eq!(audio.state(3).echo, None);
            assert!(
                wait(Duration::from_secs(1), || !alive(pid)).await,
                "capture left"
            );

            // Again, then the window closes while recording.
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await);
            assert!(wait(Duration::from_secs(5), || stubs.pids().len() == 2).await);
            let pid = stubs.pids()[1];
            audio.close(3);
            assert!(
                wait(Duration::from_secs(1), || !alive(pid)).await,
                "capture left"
            );
            // A late `recording` for the closed window starts nothing.
            audio.recording(3, true, false, mic(), Instant::now());
            pump(&mut audio, Duration::from_millis(200), |_| false).await;
            assert_eq!(stubs.starts(), 2);
            stubs.assert_no_monitor();
        });
    }

    /// On a multi-thread runtime (lanternd's), a stop is synchronous for the microphone: once
    /// `recording(false)` / `close` / `mic_off` returned, no block is offered and no second
    /// record child starts, even while the capture is mid-burst on a worker thread.
    #[test]
    fn no_block_after_the_stop_returned() {
        for how in ["off", "close", "mic_off"] {
            let stubs = Stubs::new();
            stubs.write("default-source", "alsa_input.x\n");
            stubs.write("stub-bytes", (BLOCK_BYTES * 20_000).to_string());
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let mut audio = Audio::new(stubs.config());
                audio.opened(3, meta());
                let out = Arc::new(stubs::Mic::default());
                audio.recording(3, true, false, out.clone(), Instant::now());
                let busy = wait(Duration::from_secs(5), || {
                    out.offers.load(Ordering::SeqCst) > 200
                })
                .await;
                assert!(busy, "{how}: the burst never came");
                match how {
                    "off" => audio.recording(3, false, false, out.clone(), Instant::now()),
                    "close" => audio.close(3),
                    _ => audio.mic_off(),
                }
                let at_return = out.offers.load(Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(300)).await;
                assert_eq!(
                    out.offers.load(Ordering::SeqCst),
                    at_return,
                    "{how}: a block was offered after the stop returned"
                );
                assert_eq!(stubs.starts(), 1, "{how}: a second record child");
                drop(audio);
            });
            drop(rt);
            stubs.assert_no_monitor();
        }
    }

    #[test]
    fn mic_off_kills_every_capture_and_blocks_them() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.opened(4, meta());
            audio.recording(3, true, false, mic(), Instant::now());
            audio.recording(4, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await && running(&mut audio, 4).await);
            assert!(wait(Duration::from_secs(5), || stubs.pids().len() == 2).await);
            let pids = stubs.pids();
            audio.mic_off();
            for win in [3, 4] {
                assert_eq!(audio.state(win).capture, PcState::Refused(MIC_SETTING_OFF));
            }
            let gone = wait(Duration::from_secs(1), || pids.iter().all(|p| !alive(*p))).await;
            assert!(gone, "a capture survived mic_off");
            audio.recording(3, false, false, mic(), Instant::now());
            audio.recording(3, true, false, mic(), Instant::now());
            pump(&mut audio, Duration::from_millis(300), |_| false).await;
            assert_eq!(stubs.starts(), 2, "a capture started after mic_off");
            assert_eq!(audio.state(3).capture, PcState::Refused(MIC_SETTING_OFF));
            stubs.assert_no_monitor();
        });
    }

    #[test]
    fn failed_capture_restarts_at_most_once_per_restart_every() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut config = stubs.config();
            config.stuck = Duration::from_millis(100);
            config.restart_every = Duration::from_millis(400);
            let mut audio = Audio::new(config);
            audio.opened(3, meta());
            let t0 = Instant::now();
            audio.recording(3, true, false, mic(), Instant::now());
            // The stub produces nothing: killed as stuck, restarted no sooner than 400 ms.
            let failed = pump(&mut audio, Duration::from_secs(5), |a| {
                a.state(3).capture == PcState::Failed(CAPTURE_FAILED)
            })
            .await;
            assert!(failed, "{:?}", audio.state(3));
            assert!(wait(Duration::from_secs(5), || stubs.starts() == 2).await);
            assert!(
                t0.elapsed() >= Duration::from_millis(400),
                "{:?}",
                t0.elapsed()
            );
            audio.recording(3, false, false, mic(), Instant::now());
            stubs.assert_no_monitor();
        });
    }

    /// The once-a-minute restart limit holds when the app toggles recording off and on before
    /// the hub handled the failure; a healthy capture toggled off and on starts again at once.
    #[test]
    fn toggling_does_not_bypass_the_restart_limit() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        stubs.write("exit-now", "");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(wait(Duration::from_secs(5), || stubs.pids().len() == 1).await);
            let pid = stubs.pids()[0];
            assert!(wait(Duration::from_secs(5), || !alive(pid)).await);
            // Let the task see the end of its child; no event is handed to `audio`.
            tokio::time::sleep(Duration::from_millis(300)).await;
            audio.recording(3, false, false, mic(), Instant::now());
            audio.recording(3, true, false, mic(), Instant::now());
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(
                stubs.starts(),
                1,
                "a toggle restarted a failed capture at once"
            );
        });
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await);
            assert!(wait(Duration::from_secs(5), || stubs.starts() == 1).await);
            audio.recording(3, false, false, mic(), Instant::now());
            audio.recording(3, true, false, mic(), Instant::now());
            assert!(running(&mut audio, 3).await);
            let two = wait(Duration::from_secs(2), || stubs.starts() == 2).await;
            assert!(
                two,
                "a healthy capture toggled off and on did not start again at once"
            );
        });
    }

    #[test]
    fn dropping_audio_kills_every_child() {
        let stubs = Stubs::new();
        stubs.write("default-source", "alsa_input.x\n");
        stubs.write("no-read", "");
        rt().block_on(async {
            let mut audio = Audio::new(stubs.config());
            audio.opened(3, meta());
            audio.opened(4, meta());
            audio.sound(3, &[0u8; BLOCK_BYTES], Instant::now());
            audio.recording(3, true, true, mic(), Instant::now());
            audio.recording(4, true, true, mic(), Instant::now());
            assert!(running(&mut audio, 3).await && running(&mut audio, 4).await);
            // One player, two captures, the canceller.
            assert!(wait(Duration::from_secs(5), || stubs.pids().len() == 4).await);
            assert_eq!(stubs.pipewire_pids().len(), 1);
            let pids = stubs.pids();
            drop(audio);
            let gone = wait(Duration::from_secs(1), || pids.iter().all(|p| !alive(*p))).await;
            assert!(
                gone,
                "{:?}",
                pids.iter().filter(|p| alive(**p)).collect::<Vec<_>>()
            );
            stubs.assert_no_monitor();
        });
    }
}
