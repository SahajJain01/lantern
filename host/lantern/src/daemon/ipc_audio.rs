//! The hub's window audio (Task 5): per window it decides the `open`'s `sound`/`mic` halves
//! (from `app_sound`/`pc_microphone`; both off for an agent's window and without an audio
//! part), hands the helper's sound blocks to the window's PC player, starts and stops the PC
//! capture on the helper's `recording`, feeds the capture's blocks back to the helper as kind-4
//! frames ([`HelperMic`]: `try_send` only, never a wait, never a wedge), and reports each
//! window's audio in `lantern status`.
//!
//! Nothing here waits: [`Audio`]'s calls only queue, its news comes back through
//! [`Hub::next_audio_event`]. Logs carry window ids, states, reasons and counts, never a
//! sample; per-frame drop lines are rate-limited ([`QUIET`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use lantern_proto::{AudioBlock, AudioHalf, AudioOn, EchoState, WindowAudio, AUDIO_FORMAT};

use crate::audio::{Audio, AudioEvent, EchoUse, MicOut, PcState, WindowMeta, MIC_SETTING_OFF};

use super::*;

/// Free slots a helper queue keeps for everything else: a microphone block is sent only while
/// the queue has at least this many (Decision 8), else dropped and counted.
pub const MIC_RESERVE: usize = 16;
/// Why both halves of an agent's window are off.
pub const AGENT_AUDIO_MSG: &str = "opened by an agent";
/// Why a half is off: its setting (`app_sound` / `pc_microphone`) was off at the open.
pub const SOUND_OFF_MSG: &str = "off in Lantern settings";
/// A drop line of one kind is logged at most this often per window (or phone), with a count.
pub const QUIET: Duration = Duration::from_secs(60);

/// A window's PC microphone out: kind-4 frames on the window's stream to its phone's helper.
pub(super) struct HelperMic {
    win: u32,
    helper: mpsc::Sender<Frame>,
    dropped: AtomicU64,
}

impl MicOut for HelperMic {
    /// `try_send` while the queue keeps [`MIC_RESERVE`] free slots; never `to_helper`, never a
    /// wait and no lock (R5, A-N3).
    fn offer(&self, samples: Vec<u8>) -> bool {
        if self.helper.capacity() < MIC_RESERVE {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let frame = Frame {
            kind: Kind::Audio,
            stream: self.win,
            payload: AudioBlock {
                pts_us: monotonic_us(),
                format: AUDIO_FORMAT,
                samples,
            }
            .encode(),
        };
        match self.helper.try_send(frame) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }
}

/// `CLOCK_MONOTONIC` in µs (the block's `pts_us`, for counters only).
fn monotonic_us() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime(2) writes into the timespec we own.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1000
}

/// What lanternd decided for a window's audio and what it heard since.
pub(super) struct WinAudio {
    /// `Some(why)`: the sound half was decided off.
    sound_off: Option<&'static str>,
    /// `Some(why)`: the microphone half was decided off.
    mic_off: Option<&'static str>,
    /// An agent's window: never a capture.
    agents: bool,
    /// `pc_microphone` went off while the window was open: no capture starts for it again
    /// (D8: kept here, so a window not yet `opened` is blocked too).
    mic_blocked: bool,
    /// The helper's last `audio_state` halves (`pending` until one arrives).
    phone_sound: (AudioOn, Option<String>),
    phone_mic: (AudioOn, Option<String>),
    mic: Arc<HelperMic>,
    /// The window's capture runs (its `Running` news arrived) and has not ended yet: only such
    /// a capture gets a "capture ended" line (G2, A2).
    capturing: bool,
    /// Blocks dropped: undecodable, or before `opened` / with the sound half off.
    bad: u64,
    early: u64,
}

/// The hub's audio part: the PC children and every window's decision.
#[derive(Default)]
pub(super) struct HubAudio {
    audio: Option<Audio>,
    windows: HashMap<u32, WinAudio>,
    /// `pc_microphone` as of the last settings change seen.
    mic_was_on: bool,
    /// The settings' count of `pc_microphone` off edges, and its value as last handled (G1: an
    /// off→on pair coalesced into one "on" still counts as an off).
    mic_offs: Option<Arc<AtomicU64>>,
    mic_offs_seen: u64,
    /// Rate-limited drop lines: when each last logged, and how many since.
    quiet: HashMap<(&'static str, String), (Option<Instant>, u64)>,
}

impl HubAudio {
    pub(super) fn new() -> Self {
        Self {
            mic_was_on: true,
            ..Default::default()
        }
    }

    /// Counts one drop of `kind` for `key`; `Some(n)` (the drops since the last line, this one
    /// included) when a line is due: the first one, then at most once per [`QUIET`].
    fn quiet(&mut self, kind: &'static str, key: String) -> Option<u64> {
        let now = Instant::now();
        let entry = self.quiet.entry((kind, key)).or_insert((None, 0));
        entry.1 += 1;
        if entry.0.is_none_or(|last| now.duration_since(last) >= QUIET) {
            let n = std::mem::take(&mut entry.1);
            entry.0 = Some(now);
            Some(n)
        } else {
            None
        }
    }
}

fn half(state: AudioOn, msg: Option<&str>) -> AudioHalf {
    AudioHalf {
        state,
        msg: msg.map(str::to_owned),
    }
}

fn echo_state(echo: EchoUse) -> EchoState {
    match echo {
        EchoUse::On => EchoState::On,
        EchoUse::Off => EchoState::Off,
        EchoUse::Unavailable => EchoState::Unavailable,
    }
}

impl Hub {
    /// lanternd's audio part: windows opened from now on get their sound and microphone.
    pub fn set_audio(&mut self, audio: Audio) {
        self.audio.audio = Some(audio);
    }

    pub fn has_audio(&self) -> bool {
        self.audio.audio.is_some()
    }

    /// The audio part's next news; borrows nothing (the run loop waits on it beside
    /// [`Hub::next_event`]). Pending forever without an audio part. Cancel-safe.
    pub fn next_audio_event(
        &mut self,
    ) -> impl std::future::Future<Output = crate::audio::AudioEvent> + Send + 'static {
        let wait = self.audio.audio.as_ref().map(Audio::wait_event);
        async move {
            match wait {
                Some(wait) => wait.await,
                None => std::future::pending().await,
            }
        }
    }

    /// Applies a player's or capture's news and logs the edge it makes.
    pub fn on_audio_event(&mut self, event: AudioEvent) {
        let Some(audio) = self.audio.audio.as_mut() else {
            return;
        };
        let win = event.win();
        let why = event.why();
        let player = matches!(event, AudioEvent::Player(_));
        let before = audio.state(win);
        // R5 (A-N2): the real clock, as the capture's own failure stamp.
        audio.on_event(event, std::time::Instant::now());
        let after = audio.state(win);
        if player {
            if before.player == PcState::Running && after.player != PcState::Running {
                tracing::info!("audio: win={win} player ended why={why}");
            }
        } else if after.capture == PcState::Running && before.capture != PcState::Running {
            if let Some(w) = self.audio.windows.get_mut(&win) {
                w.capturing = true;
            }
            let echo = after.echo.map(echo_state).map_or("off", |e| match e {
                EchoState::On => "on",
                EchoState::Off => "off",
                EchoState::Unavailable => "unavailable",
            });
            tracing::info!("audio: win={win} capture started echo={echo}");
        } else if matches!(after.capture, PcState::Failed(_) | PcState::Refused(_))
            && after.capture != before.capture
        {
            let ran = self
                .audio
                .windows
                .get_mut(&win)
                .is_some_and(|w| std::mem::take(&mut w.capturing));
            if ran {
                tracing::info!("audio: win={win} capture ended why={why}");
            } else {
                tracing::debug!("audio: win={win} capture did not start why={why}");
            }
        }
    }

    /// The user's settings changed: `pc_microphone` turning off ends every capture now and
    /// blocks every open window (none starts again for it); `app_sound` and `echo_cancel` act on
    /// new windows and the next capture only.
    pub fn audio_settings_changed(&mut self) {
        let on = self.audio_setting(|s| s.pc_microphone);
        let offs = self
            .audio
            .mic_offs
            .as_ref()
            .map_or(0, |offs| offs.load(Ordering::SeqCst));
        let missed = offs != self.audio.mic_offs_seen;
        self.audio.mic_offs_seen = offs;
        if (self.audio.mic_was_on && !on) || missed {
            if let Some(audio) = self.audio.audio.as_mut() {
                audio.mic_off();
            }
            let wins: Vec<u32> = self.windows.keys().copied().collect();
            let mut blocked = 0;
            for win in wins {
                if let Some(w) = self.audio.windows.get_mut(&win) {
                    w.mic_blocked = true;
                    blocked += 1;
                    if std::mem::take(&mut w.capturing) {
                        tracing::info!("audio: win={win} capture ended why=pc_microphone off");
                    }
                }
            }
            tracing::info!(
                blocked,
                "audio: PC microphone turned off in Lantern settings"
            );
        }
        self.audio.mic_was_on = on;
    }

    /// A setting's value now (on without settings).
    fn audio_setting(&self, f: impl Fn(&Settings) -> bool) -> bool {
        self.settings
            .as_ref()
            .is_none_or(|settings| f(&settings.borrow()))
    }

    /// Records `pc_microphone`'s value at the start (before any change is seen).
    pub(super) fn audio_settings_start(&mut self) {
        self.audio.mic_was_on = self.audio_setting(|s| s.pc_microphone);
    }

    /// The settings' count of `pc_microphone` off edges ([`SettingsHandle::mic_offs`]): an
    /// off the hub never saw as a value (off→on before it ran) still stops every capture.
    ///
    /// [`SettingsHandle::mic_offs`]: crate::settings::SettingsHandle::mic_offs
    pub fn set_mic_offs(&mut self, mic_offs: Arc<AtomicU64>) {
        self.audio.mic_offs_seen = mic_offs.load(Ordering::SeqCst);
        self.audio.mic_offs = Some(mic_offs);
    }

    /// Window `win` (a new open on `serial`): the `open`'s `(sound, mic)`. Both are off without
    /// an audio part (Decision 10) and for an agent's window (A4); otherwise each follows its
    /// setting. The decision is kept for the window's lifetime.
    pub(super) fn audio_open(&mut self, win: u32, serial: &str, agents: bool) -> (bool, bool) {
        if self.audio.audio.is_none() {
            return (false, false);
        }
        let Some(helper) = self.link(serial).map(|link| link.helper.clone()) else {
            return (false, false);
        };
        let why = |wanted: bool| match (agents, wanted) {
            (true, _) => Some(AGENT_AUDIO_MSG),
            (false, false) => Some(SOUND_OFF_MSG),
            (false, true) => None,
        };
        let sound_off = why(self.audio_setting(|s| s.app_sound));
        let mic_off = why(self.audio_setting(|s| s.pc_microphone));
        self.audio.windows.insert(
            win,
            WinAudio {
                sound_off,
                mic_off,
                agents,
                mic_blocked: false,
                phone_sound: (AudioOn::Pending, None),
                phone_mic: (AudioOn::Pending, None),
                mic: Arc::new(HelperMic {
                    win,
                    helper,
                    dropped: AtomicU64::new(0),
                }),
                capturing: false,
                bad: 0,
                early: 0,
            },
        );
        (sound_off.is_none(), mic_off.is_none())
    }

    /// Window `win` on `serial` got its first `opened`: its PC streams are named after the
    /// app's label (else the package) and the phone's name (else the serial).
    pub(super) fn audio_opened(&mut self, serial: &str, win: u32, label: Option<&str>) {
        if !self.audio.windows.contains_key(&win) {
            return;
        }
        let app = match label.filter(|l| !l.is_empty()) {
            Some(label) => label.to_owned(),
            None => self
                .info
                .get(&win)
                .map(|info| info.pkg.clone())
                .unwrap_or_default(),
        };
        let phone = self
            .view
            .phone(serial)
            .map(|p| p.display_name().to_owned())
            .unwrap_or_else(|| serial.to_owned());
        if let Some(audio) = self.audio.audio.as_mut() {
            audio.opened(win, WindowMeta { app, phone });
        }
    }

    /// A helper audio frame on stream 0 (Decision 2): dropped, one line per phone a minute.
    pub(super) fn audio_stream0(&mut self, serial: &str, len: usize) {
        if let Some(dropped) = self.audio.quiet("stream0", serial.to_owned()) {
            tracing::debug!(
                serial,
                len,
                dropped,
                "helper audio frame on stream 0; dropped"
            );
        }
    }

    /// A helper audio frame on window `win`'s stream: played once the window is `opened` and
    /// only when its sound half is on; an undecodable one is dropped and counted.
    pub(super) fn audio_block(&mut self, win: u32, payload: &[u8]) {
        let opened = self.opened.contains(&win);
        let HubAudio { audio, windows, .. } = &mut self.audio;
        let (Some(audio), Some(w)) = (audio.as_mut(), windows.get_mut(&win)) else {
            if let Some(dropped) = self.audio.quiet("no-audio", win.to_string()) {
                tracing::debug!(
                    win,
                    len = payload.len(),
                    dropped,
                    "helper audio frame for a window without audio; dropped"
                );
            }
            return;
        };
        let block = match AudioBlock::decode(payload) {
            Ok(block) => block,
            Err(_) => {
                w.bad += 1;
                let bad = w.bad;
                if let Some(dropped) = self.audio.quiet("bad", win.to_string()) {
                    tracing::debug!(
                        "audio: win={win} bad audio block dropped ({} bytes) dropped={dropped} total={bad}",
                        payload.len()
                    );
                }
                return;
            }
        };
        if !opened || w.sound_off.is_some() {
            w.early += 1;
            return;
        }
        let before = audio.state(win).player;
        audio.sound(win, &block.samples, std::time::Instant::now());
        if before != PcState::Running && audio.state(win).player == PcState::Running {
            tracing::info!("audio: win={win} player started");
        }
    }

    /// The helper's `audio_state` for window `win`: kept for `lantern status` (a `pending` half
    /// is ignored).
    pub(super) fn audio_phone_state(
        &mut self,
        win: u32,
        sound: AudioOn,
        mic: AudioOn,
        sound_msg: Option<String>,
        mic_msg: Option<String>,
    ) {
        let Some(w) = self.audio.windows.get_mut(&win) else {
            return;
        };
        if sound != AudioOn::Pending {
            w.phone_sound = (sound, sound_msg);
        }
        if mic != AudioOn::Pending {
            w.phone_mic = (mic, mic_msg);
        }
        tracing::debug!(win, ?sound, ?mic, "audio: phone side");
    }

    /// The helper's `recording{on}` for window `win`: a capture starts only for a window whose
    /// microphone half is on, that isn't an agent's or mic-blocked, while `pc_microphone` is on.
    pub(super) fn audio_recording(&mut self, win: u32, on: bool) {
        let pc_microphone = self.audio_setting(|s| s.pc_microphone);
        let echo_cancel = self.audio_setting(|s| s.echo_cancel);
        let HubAudio { audio, windows, .. } = &mut self.audio;
        let (Some(audio), Some(w)) = (audio.as_mut(), windows.get_mut(&win)) else {
            if let Some(dropped) = self.audio.quiet("recording", win.to_string()) {
                tracing::debug!(
                    win,
                    on,
                    dropped,
                    "audio: recording for a window without audio; ignored"
                );
            }
            return;
        };
        if !on {
            // Always: a capture still starting ends too (it never got its `Running`).
            audio.recording(
                win,
                false,
                echo_cancel,
                w.mic.clone(),
                std::time::Instant::now(),
            );
            if std::mem::take(&mut w.capturing) {
                tracing::info!("audio: win={win} capture ended why=recording off");
            }
            return;
        }
        let refused = if w.agents {
            Some("an agent's window")
        } else if w.mic_off.is_some() {
            Some("its microphone half is off")
        } else if !pc_microphone {
            Some("pc_microphone is off")
        } else if w.mic_blocked {
            Some("the PC microphone was turned off while it was open")
        } else {
            None
        };
        if let Some(why) = refused {
            if let Some(dropped) = self.audio.quiet("recording", win.to_string()) {
                tracing::debug!("audio: win={win} recording ignored: {why} (dropped={dropped})");
            }
            return;
        }
        // R5 (A-N2): the real clock. `capturing` is set by its `Running` news, not here.
        audio.recording(
            win,
            true,
            echo_cancel,
            w.mic.clone(),
            std::time::Instant::now(),
        );
    }

    /// Window `win` is released (A5): its player and capture end now.
    pub(super) fn audio_release(&mut self, win: u32) {
        let key = win.to_string();
        self.audio
            .quiet
            .retain(|(kind, k), _| *kind == "stream0" || *k != key);
        let Some(w) = self.audio.windows.remove(&win) else {
            return;
        };
        let Some(audio) = self.audio.audio.as_mut() else {
            return;
        };
        let pc = audio.state(win);
        audio.close(win);
        if pc.player == PcState::Running {
            tracing::info!("audio: win={win} player ended why=window closed");
        }
        if w.capturing {
            tracing::info!("audio: win={win} capture ended why=window closed");
        }
        let mic_dropped = w.mic.dropped.load(Ordering::Relaxed);
        tracing::debug!(
            "audio: win={win} closed dropped={} mic_dropped={mic_dropped}",
            w.bad + w.early
        );
    }

    /// Window `win`'s audio for `lantern status`: `None` without an audio decision (no audio
    /// part). A half decided off is `off` with its reason; else the phone's half, overridden to
    /// `unavailable` (with the reason) when the PC side failed or refused, or the microphone
    /// was blocked by `pc_microphone`.
    pub(super) fn audio_status(&self, win: u32) -> Option<WindowAudio> {
        let w = self.audio.windows.get(&win)?;
        let pc = self.audio.audio.as_ref()?.state(win);
        let phone = |(state, msg): &(AudioOn, Option<String>)| half(*state, msg.as_deref());
        let sound = match (w.sound_off, &pc.player) {
            (Some(why), _) => half(AudioOn::Off, Some(why)),
            (None, PcState::Failed(why) | PcState::Refused(why)) => {
                half(AudioOn::Unavailable, Some(why))
            }
            (None, _) => phone(&w.phone_sound),
        };
        let mic = match (w.mic_off, &pc.capture) {
            (Some(why), _) => half(AudioOn::Off, Some(why)),
            (None, _) if w.mic_blocked => half(AudioOn::Unavailable, Some(MIC_SETTING_OFF)),
            (None, PcState::Failed(why) | PcState::Refused(why)) => {
                half(AudioOn::Unavailable, Some(why))
            }
            (None, _) => phone(&w.phone_mic),
        };
        let recording = pc.capture == PcState::Running;
        Some(WindowAudio {
            sound,
            mic,
            recording,
            echo: pc.echo.filter(|_| recording).map(echo_state),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::stubs::Stubs;
    use lantern_proto::{read_frame_async, write_frame_async};

    /// A hub with phone `A` on a helper queue of 64 nobody drains (unless the test does), the
    /// stub audio part (source seam) and one opened window of `com.x`.
    async fn rig(stubs: &Stubs) -> (Hub, mpsc::Receiver<Frame>, UnixStream, u32) {
        rig_on(stubs, "lantern-test-source").await
    }

    /// [`rig`] with the capture's source seam set to `source`.
    async fn rig_on(stubs: &Stubs, source: &str) -> (Hub, mpsc::Receiver<Frame>, UnixStream, u32) {
        let mut hub = Hub::new(None);
        let (tx, mut rx) = mpsc::channel(64);
        hub.session_up("A", tx, "sha");
        let mut config = stubs.config();
        config.source = Some(source.into());
        hub.set_audio(Audio::new(config));
        let (mut window, theirs) = UnixStream::pair().unwrap();
        hub.add_client(theirs);
        let open = Control::Open {
            pkg: "com.x".into(),
            user: 0,
            w: 720,
            h: 1440,
            dpi: 160,
            activation_token: None,
            phone: Some("A".into()),
            sound: true,
            mic: true,
        };
        write_frame_async(&mut window, &control(0, open))
            .await
            .unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        hub.on_client(event).await.unwrap();
        let fwd = rx.try_recv().unwrap();
        // Defaults: both halves on, so neither key is in the forwarded open.
        assert!(
            fwd.payload.ends_with(br#""dpi":160}"#),
            "{}",
            String::from_utf8_lossy(&fwd.payload)
        );
        let win = fwd.stream;
        let opened = Control::Opened {
            display: 7,
            task: 9,
            codec: "h264".into(),
            w: 720,
            h: 1440,
            moved: false,
            label: Some("X".into()),
            work: false,
        };
        hub.on_helper("A", control(win, opened)).await.unwrap();
        let got = timeout(Duration::from_secs(2), read_frame_async(&mut window))
            .await
            .unwrap()
            .unwrap();
        assert!(got.is_some());
        (hub, rx, window, win)
    }

    /// Feeds the audio part's news back until `cond` holds (within `limit`).
    async fn pump(hub: &mut Hub, limit: Duration, mut cond: impl FnMut(&Hub) -> bool) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if cond(hub) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            if let Ok(event) =
                timeout(left.min(Duration::from_millis(20)), hub.next_audio_event()).await
            {
                hub.on_audio_event(event);
            }
        }
    }

    /// S5: a helper that stops reading while a capture runs: microphone blocks fill the queue
    /// only down to `MIC_RESERVE` free slots (the rest are dropped and counted), and the
    /// window's `resize` still goes out at once (no `HelperWedged`, the session stays ready).
    #[tokio::test]
    async fn full_helper_queue_drops_mic_blocks_not_control() {
        let stubs = Stubs::new();
        // 1 s of 10 ms blocks.
        stubs.write("stub-bytes", (100 * crate::audio::BLOCK_BYTES).to_string());
        let (mut hub, rx, mut window, win) = rig(&stubs).await;
        hub.on_helper("A", control(win, Control::Recording { on: true }))
            .await
            .unwrap();
        let mic = hub.audio.windows[&win].mic.clone();
        let full = pump(&mut hub, Duration::from_secs(5), |_| {
            // 64 free slots, sent while at least MIC_RESERVE are free: 49 sent, 51 dropped.
            mic.dropped.load(Ordering::Relaxed) >= 100 - (64 - MIC_RESERVE as u64 + 1)
        })
        .await;
        assert!(
            full,
            "dropped {} of 100 blocks",
            mic.dropped.load(Ordering::Relaxed)
        );
        assert_eq!(rx.capacity(), MIC_RESERVE - 1, "the queue kept its reserve");
        let resize = control(
            win,
            Control::Resize {
                w: 700,
                h: 1400,
                dpi: 160,
            },
        );
        write_frame_async(&mut window, &resize).await.unwrap();
        let event = timeout(Duration::from_secs(2), hub.next_event())
            .await
            .unwrap();
        let sent = timeout(HELPER_SEND_TIMEOUT, hub.on_client(event))
            .await
            .expect("the resize waited on the helper queue");
        assert_eq!(sent, Ok(()), "the helper counted as wedged");
        assert_eq!(rx.capacity(), MIC_RESERVE - 2, "the resize is queued");
        assert_eq!(hub.status().state, SessionState::Ready);
        drop(rx);
    }

    /// Task 4 review: a filled-in `WindowInfo.audio` through `status()`.
    #[tokio::test]
    async fn status_fills_each_windows_audio() {
        let stubs = Stubs::new();
        let (mut hub, _rx, _window, win) = rig(&stubs).await;
        let audio = |hub: &Hub| hub.status().windows[0].audio.clone();
        assert_eq!(hub.status().windows[0].id, win);
        assert_eq!(
            audio(&hub),
            Some(WindowAudio {
                sound: half(AudioOn::Pending, None),
                mic: half(AudioOn::Pending, None),
                recording: false,
                echo: None,
            })
        );
        let state = Control::AudioState {
            sound: AudioOn::On,
            mic: AudioOn::On,
            sound_msg: None,
            mic_msg: None,
        };
        hub.on_helper("A", control(win, state)).await.unwrap();
        hub.on_helper("A", control(win, Control::Recording { on: true }))
            .await
            .unwrap();
        assert!(
            pump(&mut hub, Duration::from_secs(5), |h| audio(h)
                .is_some_and(|a| a.recording))
            .await
        );
        assert_eq!(
            audio(&hub),
            Some(WindowAudio {
                sound: half(AudioOn::On, None),
                mic: half(AudioOn::On, None),
                recording: true,
                echo: Some(EchoState::Off),
            })
        );
        hub.on_helper("A", control(win, Control::Recording { on: false }))
            .await
            .unwrap();
        assert_eq!(audio(&hub).map(|a| a.recording), Some(false));
    }

    /// Task 4 review: the per-frame drop lines are rate-limited (one per window or phone a
    /// minute, with a count).
    #[test]
    fn drop_lines_are_rate_limited() {
        crate::test_log::logs(|log| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let stubs = Stubs::new();
                let (mut hub, _rx, _window, win) = rig(&stubs).await;
                for _ in 0..20 {
                    let zero = Frame {
                        kind: Kind::Audio,
                        stream: 0,
                        payload: vec![0; 13],
                    };
                    hub.on_helper("A", zero).await.unwrap();
                    let bad = Frame {
                        kind: Kind::Audio,
                        stream: win,
                        payload: vec![0; 6],
                    };
                    hub.on_helper("A", bad).await.unwrap();
                    // A mic-blocked window: its `recording{on}` is ignored, one line a minute.
                    hub.audio.windows.get_mut(&win).unwrap().mic_blocked = true;
                    hub.on_helper("A", control(win, Control::Recording { on: true }))
                        .await
                        .unwrap();
                }
                let text = log.text();
                assert_eq!(
                    log.count("DEBUG", "helper audio frame on stream 0; dropped"),
                    1,
                    "{text}"
                );
                assert_eq!(log.count("DEBUG", "bad audio block dropped"), 1, "{text}");
                assert_eq!(log.count("DEBUG", "recording ignored"), 1, "{text}");
                assert_eq!(stubs.starts(), 0);
            });
        });
    }

    /// G2 (A2): a capture that never ran (refused at its start) logs no "capture ended" line,
    /// neither at `recording{on:false}` nor at the window's close.
    #[test]
    fn a_capture_that_never_ran_logs_no_end() {
        crate::test_log::logs(|log| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let stubs = Stubs::new();
                let (mut hub, _rx, window, win) = rig_on(&stubs, "x.monitor").await;
                hub.on_helper("A", control(win, Control::Recording { on: true }))
                    .await
                    .unwrap();
                let pc = hub.audio.audio.as_ref().unwrap().state(win).capture;
                assert!(matches!(pc, PcState::Refused(_)), "{pc:?}");
                hub.on_helper("A", control(win, Control::Recording { on: false }))
                    .await
                    .unwrap();
                hub.on_helper("A", control(win, Control::Recording { on: true }))
                    .await
                    .unwrap();
                drop(window);
                let event = timeout(Duration::from_secs(2), hub.next_event())
                    .await
                    .unwrap();
                hub.on_client(event).await.unwrap();
                assert!(
                    hub.status().windows.is_empty(),
                    "the window was not released"
                );
                let text = log.text();
                assert_eq!(log.count("INFO", "capture ended"), 0, "{text}");
                assert_eq!(log.count("INFO", "capture started"), 0, "{text}");
                assert_eq!(stubs.starts(), 0);
            });
        });
    }
}
