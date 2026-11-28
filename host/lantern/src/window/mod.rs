//! `lantern open [--phone S] [--user N] <pkg>`: one process per app window.
//!
//! Without `--phone` it first picks the phone ([`resolve`]: the live phone that has the app,
//! else the phone with the app that connected last). It connects to lanternd, sends `open`
//! naming that phone, and on `opened` shows a Wayland window (app_id per [`window_names`]:
//! `lantern.<pkg>[-u<N>]`, suffixed `-p<tag>` on a phone other than the primary) that
//! renders the app's video and forwards input. Threads: the winit event
//! loop (main), a socket reader that also decodes video (latest frame wins), and a socket writer.

pub mod activation;
pub mod debounce;
pub mod decode;
pub mod geometry;
pub mod identity;
pub mod input;
pub mod keymap;
pub mod outcome;
pub mod render;
pub mod resolve;
pub mod shot;

use std::collections::{BTreeMap, VecDeque};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use lantern_proto::{
    read_frame, write_frame, Control, Frame, ImeOp, InputEvent, Kind, VideoPacket,
};
use serde::{Deserialize, Serialize};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};
use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{ActivationToken, Window, WindowId};

use crate::daemon::ipc;
use debounce::Debouncer;
use decode::{Decoder, Nv12Frame};
use geometry::{display_request, rotation_request, ResizeRequests, ResizedKind};
use input::{InputState, Typed};
use outcome::{Exit, Notice, OpenState};
use render::Renderer;
use shot::ShotServer;

pub const DEFAULT_LOGICAL: (u32, u32) = (1280, 800);
/// After `close`, how long to wait for `closed` before exiting anyway.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// How long "Phone disconnected" stays up before the process exits.
const DISCONNECTED_SHOW: Duration = Duration::from_millis(1500);
/// Spacing of `LANTERN_DEBUG_INPUT` steps.
const DEBUG_STEP: Duration = Duration::from_secs(2);

enum UserEvent {
    Control(u32, Control),
    FrameReady,
    Disconnected,
    Fatal(String),
}

type Slot = Arc<Mutex<Option<Arc<Nv12Frame>>>>;

// ---------------------------------------------------------------------------------------------
// Remembered window sizes: ~/.local/state/lantern/windows.json = {"<key>": {"w":..,"h":..}}
// where <key> is `Identity::size_key` (`<pkg>` for user 0, `<pkg>:<user>` otherwise), or with
// `--phone S`, `Naming::size_key` (the same for the primary phone, else `…@<serial>`).

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Size {
    w: u32,
    h: u32,
}

fn sizes_path() -> Option<PathBuf> {
    Some(dirs::state_dir()?.join("lantern").join("windows.json"))
}

fn load_sizes(path: &Path) -> BTreeMap<String, Size> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn remembered_size(key: &str) -> (u32, u32) {
    let sizes = sizes_path().map(|p| load_sizes(&p)).unwrap_or_default();
    match sizes.get(key) {
        Some(s) if (200..=16384).contains(&s.w) && (150..=16384).contains(&s.h) => (s.w, s.h),
        _ => DEFAULT_LOGICAL,
    }
}

/// The environment marker lanternd sets (to `1`) only on the `lantern open` it spawns for an
/// agent ([`OpenFor::Agent`](crate::daemon::control::OpenFor)); his opens never carry it. It is
/// not in the title or app_id, and the window removes it so its children don't inherit it.
pub const AGENT_WINDOW_ENV: &str = "LANTERN_AGENT_WINDOW";

/// Whether the marker's value says lanternd opened this window for an agent.
fn opened_for_agent(marker: Option<std::ffi::OsString>) -> bool {
    marker.is_some_and(|v| v == "1")
}

/// Saves a closing window's final size under `key` in `path`, unless it was opened for an
/// agent: an agent's window may start at his saved size but never writes it (KWin may shrink
/// it, the agent may resize it; neither is his choice). No final size (maximized or
/// fullscreen) writes nothing.
fn keep_final_size(path: Option<&Path>, key: &str, size: Option<(u32, u32)>, for_agent: bool) {
    let (Some(path), Some(size)) = (path, size) else {
        return;
    };
    if for_agent {
        tracing::info!("agent window: its size is not remembered");
        return;
    }
    if let Err(error) = remember_size_in(path, key, size) {
        tracing::warn!(%error, path = %path.display(), "could not remember window size");
    }
}

fn remember_size_in(path: &Path, key: &str, (w, h): (u32, u32)) -> Result<()> {
    std::fs::create_dir_all(path.parent().expect("has parent"))?;
    // Several windows may exit at once: serialize the read-modify-write with an flock on a
    // side file (released when `lock` closes), and give each writer its own tmp name.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("json.lock"))?;
    // SAFETY: flock on a file descriptor we own for the duration of the call.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut sizes = load_sizes(path);
    sizes.insert(key.to_owned(), Size { w, h });
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&sizes)?)?;
    std::fs::rename(&tmp, path)?;
    drop(lock);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Socket threads

fn reader(sock: UnixStream, proxy: EventLoopProxy<UserEvent>, slot: Slot, shots: ShotServer) {
    read_from(sock, |e| proxy.send_event(e).is_ok(), slot, shots)
}

/// The reader's loop: each event goes to `send` (false: the event loop is gone).
fn read_from(
    mut sock: UnixStream,
    send: impl Fn(UserEvent) -> bool,
    slot: Slot,
    shots: ShotServer,
) {
    let mut decoder: Option<Decoder> = None;
    let mut route = Route::default();
    let mut decode_errors = 0u32;
    loop {
        let frame = match read_frame(&mut sock) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, "daemon connection failed");
                break;
            }
        };
        match frame.kind {
            Kind::Control => {
                let c = match Control::decode(&frame.payload) {
                    Ok(c) => c,
                    Err(error) => {
                        tracing::warn!(%error, "bad control from daemon; ignoring it");
                        continue;
                    }
                };
                if let Control::Opened { codec, .. } = &c {
                    match Decoder::new(codec) {
                        Ok(d) => decoder = Some(d),
                        Err(error) => {
                            send(UserEvent::Fatal(format!("decoder for {codec}: {error:#}")));
                            return;
                        }
                    }
                }
                let Some(c) = route.control(frame.stream, c, &shots) else {
                    continue;
                };
                if !send(UserEvent::Control(frame.stream, c)) {
                    return;
                }
            }
            Kind::Video => {
                let Some(d) = decoder.as_mut() else { continue };
                let pkt = match VideoPacket::decode(&frame.payload) {
                    Ok(p) => p,
                    Err(error) => {
                        tracing::warn!(%error, "bad video packet");
                        continue;
                    }
                };
                match d.push(&pkt) {
                    Ok(frames) => {
                        if let Some(last) = frames.into_iter().last() {
                            let last = Arc::new(last);
                            shots.frame(last.clone());
                            let was_empty = slot.lock().unwrap().replace(last).is_none();
                            if was_empty && !send(UserEvent::FrameReady) {
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        decode_errors += 1;
                        if decode_errors <= 5 || decode_errors.is_multiple_of(100) {
                            tracing::warn!(%error, decode_errors, "decode error (waiting for the next keyframe)");
                        }
                    }
                }
            }
            // Neither comes from lanternd today (window audio plays in lanternd, never here).
            Kind::Input | Kind::Audio => {}
        }
    }
    send(UserEvent::Disconnected);
}

/// Ends the reader thread: its blocked read returns end-of-stream. The reader holds the
/// [`ShotServer`], whose clone of the writer's sender would otherwise keep the writer waiting
/// after the window is gone.
fn end_reader(sock: &UnixStream) {
    let _ = sock.shutdown(std::net::Shutdown::Read);
}

/// The reader's view of its window: our stream is the one `opened` named.
#[derive(Default)]
struct Route {
    win: Option<u32>,
}

impl Route {
    /// What to do with a control from lanternd: `Some` goes on to the event loop; `None` was
    /// consumed here. A `shot` for our own stream (after `opened`) goes to `shots`; one on
    /// another stream or before `opened` is ignored. Neither reaches the event loop.
    fn control(&mut self, stream: u32, c: Control, shots: &ShotServer) -> Option<Control> {
        match c {
            Control::Shot { id } => {
                if self.win == Some(stream) {
                    shots.request(stream, id);
                } else {
                    tracing::debug!(stream, id, win = ?self.win, "ignored shot (not our window, or before opened)");
                }
                None
            }
            Control::Opened { .. } => {
                if self.win.is_none() {
                    self.win = Some(stream);
                }
                Some(c)
            }
            c => Some(c),
        }
    }
}

fn writer(mut sock: UnixStream, rx: mpsc::Receiver<Frame>, done: mpsc::Sender<()>) {
    while let Ok(frame) = rx.recv() {
        if let Err(error) = write_frame(&mut sock, &frame) {
            tracing::debug!(%error, "daemon write failed");
            break;
        }
    }
    let _ = done.send(());
}

// ---------------------------------------------------------------------------------------------
// Debug input (smoke tests drive the real input path without a physical mouse)

#[derive(Clone)]
enum DebugStep {
    /// Click at a fraction of the window.
    Tap(f64, f64),
    /// Wheel notches at a fraction of the window.
    Scroll(f64, f64, f32),
    /// A key press and release; `true`: with Ctrl held (a Ctrl down/up around it).
    Key(KeyCode, bool),
    /// An input-method event, as from a PC input method.
    Ime(ImeOp, String),
    /// What the window does on keyboard focus (for compositors that give none, e.g. headless).
    Focus,
    Close,
}

/// Never prints an input-method step's text: `Ime(Commit, 5 bytes)` (no typed text in `Debug`
/// output).
impl std::fmt::Debug for DebugStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DebugStep::Tap(x, y) => f.debug_tuple("Tap").field(x).field(y).finish(),
            DebugStep::Scroll(x, y, v) => {
                f.debug_tuple("Scroll").field(x).field(y).field(v).finish()
            }
            DebugStep::Key(code, ctrl) => f.debug_tuple("Key").field(code).field(ctrl).finish(),
            DebugStep::Ime(op, text) => write!(f, "Ime({op:?}, {} bytes)", text.len()),
            DebugStep::Focus => f.write_str("Focus"),
            DebugStep::Close => f.write_str("Close"),
        }
    }
}

/// A `key:` step's argument: `Escape`, `Enter`, `Down`, `Up`, `Tab`, a letter or digit, or
/// `Ctrl+<Letter>`.
fn parse_debug_key(arg: &str) -> Option<DebugStep> {
    let single = |s: &str| {
        let mut chars = s.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    if arg.len() > 5 && arg.is_char_boundary(5) && arg[..5].eq_ignore_ascii_case("ctrl+") {
        let c = single(&arg[5..]).filter(char::is_ascii_alphabetic)?;
        return Some(DebugStep::Key(keymap::char_key(c)?, true));
    }
    let code = match arg {
        "Escape" => KeyCode::Escape,
        "Enter" => KeyCode::Enter,
        "Down" => KeyCode::ArrowDown,
        "Up" => KeyCode::ArrowUp,
        "Tab" => KeyCode::Tab,
        _ => keymap::char_key(single(arg)?)?,
    };
    Some(DebugStep::Key(code, false))
}

/// `LANTERN_DEBUG_INPUT="tap:0.5,0.3;scroll:0.5,0.5,-3;key:Escape;key:Ctrl+A;text:Tiếng;compose:việ;finish;close"`.
fn parse_debug_steps(s: &str) -> Vec<DebugStep> {
    let mut out = Vec::new();
    for step in s.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (cmd, args) = step.split_once(':').unwrap_or((step, ""));
        let nums: Vec<f64> = args
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        let parsed = match (cmd, nums.as_slice()) {
            ("tap", [x, y]) => Some(DebugStep::Tap(*x, *y)),
            ("scroll", [x, y, v]) => Some(DebugStep::Scroll(*x, *y, *v as f32)),
            ("key", _) => parse_debug_key(args),
            ("text", _) => Some(DebugStep::Ime(ImeOp::Commit, args.to_owned())),
            ("compose", _) => Some(DebugStep::Ime(ImeOp::Compose, args.to_owned())),
            ("finish", _) => Some(DebugStep::Ime(ImeOp::Finish, String::new())),
            ("focus", _) => Some(DebugStep::Focus),
            ("close", _) => Some(DebugStep::Close),
            _ => None,
        };
        match parsed {
            Some(p) => out.push(p),
            // By length only: a mistyped `text:` step would carry its text.
            None => tracing::warn!(
                len = step.len(),
                "ignoring unknown LANTERN_DEBUG_INPUT step"
            ),
        }
    }
    out
}

/// Logs a debug step: its kind, and for an input-method step its op and length, never its text.
fn log_debug_step(step: &DebugStep) {
    match step {
        DebugStep::Ime(op, text) => {
            tracing::info!(step = %"ime", ?op, len = text.len(), "debug input")
        }
        other => tracing::info!(step = ?other, "debug input"),
    }
}

// ---------------------------------------------------------------------------------------------
// The window

struct App {
    id: identity::Identity,
    /// Our Wayland app_id ([`window_names`]).
    app_id: String,
    tx: mpsc::Sender<Frame>,
    slot: Slot,
    /// Our own launch token: sent in `open`, then used to activate our new window.
    launch_token: Option<String>,
    logical: (u32, u32),
    open_sent: bool,
    /// Our window id (from `opened`) and the phone's last error.
    state: OpenState,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    activator: Option<activation::Activator>,
    /// `focus` that arrived before our `opened` (stream, token).
    pending_focus: Option<(u32, Option<String>)>,
    scale: f64,
    /// The phone display's current size (from `opened`/`resized`).
    display: (u32, u32),
    /// The sizes recently asked for (`open`/`resize`), to tell their echoes from a rotation.
    requests: ResizeRequests,
    debounce: Debouncer,
    input: InputState,
    /// A PC input method's preedit is showing (sent as `ime{compose}`, not yet committed).
    preedit: bool,
    last_frame: Option<Arc<Nv12Frame>>,
    closing: Option<Instant>,
    disconnected: Option<Instant>,
    exit_code: i32,
    /// Set once we asked the loop to exit: later events (e.g. the daemon's EOF right after a
    /// failed open's `closed`) must not report the outcome a second time.
    exiting: bool,
    /// Logical window size to remember, captured at exit.
    final_size: Option<(u32, u32)>,
    debug_steps: VecDeque<DebugStep>,
    next_debug: Option<Instant>,
}

impl App {
    fn send(&self, frame: Frame) {
        let _ = self.tx.send(frame);
    }

    fn send_control(&self, stream: u32, c: Control) {
        self.send(Frame {
            kind: Kind::Control,
            stream,
            payload: c.encode(),
        });
    }

    fn send_input(&self, ev: Option<InputEvent>) {
        if let (Some(ev), Some(win)) = (ev, self.state.win()) {
            if self.closing.is_none() && self.disconnected.is_none() {
                self.send(Frame {
                    kind: Kind::Input,
                    stream: win,
                    payload: ev.encode(),
                });
            }
        }
    }

    /// The window lost keyboard focus: its held keys and buttons are released on the phone,
    /// then lanternd gets `blur` (it shows this app's phone notifications again).
    fn blurred(&mut self, rect: geometry::Rect) {
        let releases = self.input.focus_lost(rect);
        let Some(win) = self.state.win() else { return };
        if self.closing.is_some() || self.disconnected.is_some() {
            return;
        }
        tracing::debug!(win, "focus lost");
        for frame in focus_lost_frames(win, releases) {
            self.send(frame);
        }
    }

    /// The window got keyboard focus: the phone focuses its task (and so its display, which
    /// the phone's keyboard then serves).
    fn focused(&self) {
        if let (Some(win), None) = (self.state.win(), self.closing) {
            tracing::debug!(win, "focused");
            self.send_control(
                win,
                Control::Focus {
                    activation_token: None,
                },
            );
        }
    }

    /// Sends an input-method event as `ime` controls (a long commit split, see
    /// [`input::ime_controls`]) and tracks whether a preedit is showing.
    fn send_ime(&mut self, op: ImeOp, text: &str) {
        let Some(win) = self.state.win() else { return };
        if self.closing.is_some() || self.disconnected.is_some() {
            return;
        }
        if op == ImeOp::Compose && text.is_empty() && !self.preedit {
            return; // no preedit to clear
        }
        self.preedit = op == ImeOp::Compose && !text.is_empty();
        tracing::debug!(?op, len = text.len(), "ime");
        for c in input::ime_controls(op, text) {
            self.send_control(win, c);
        }
    }

    /// One keyboard event: an Android key, committed text, or nothing.
    fn key_event(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        dead: bool,
        state: ElementState,
        repeat: bool,
    ) {
        match self.input.typed(code, text, dead, state, repeat) {
            Typed::Key => {
                let ev = self.input.key(code, state, repeat);
                self.send_input(ev);
            }
            Typed::Text(text) => self.send_ime(ImeOp::Commit, &text),
            Typed::Nothing => {}
        }
    }

    /// Keeps the PC input method's candidate popup at the window's bottom-left quarter (the
    /// phone does not report where its text cursor is).
    fn update_ime_area(&self) {
        if let Some(window) = &self.window {
            let size = window.inner_size();
            window.set_ime_cursor_area(
                PhysicalPosition::new(0, size.height / 2),
                PhysicalSize::new(size.width / 2, size.height / 2),
            );
        }
    }

    fn exit(&mut self, el: &ActiveEventLoop, code: i32) {
        self.exiting = true;
        self.exit_code = code;
        el.exit();
    }

    fn finish(&mut self, el: &ActiveEventLoop, exit: Exit) {
        if let Some(message) = &exit.message {
            eprintln!("lantern: {message}");
        }
        self.exit(el, exit.code);
    }

    /// Drops everything holding Wayland objects (activation, wgpu surface, window) while
    /// winit's display is still connected: after `run_app` returns the display is gone, and
    /// destroying a proxy on it segfaults.
    fn teardown(&mut self) {
        if let Some(window) = &self.window {
            if !window.is_maximized() && window.fullscreen().is_none() {
                let l = window.inner_size().to_logical::<f64>(window.scale_factor());
                self.final_size = Some((l.width.round() as u32, l.height.round() as u32));
            }
        }
        self.activator = None;
        self.renderer = None;
        self.window = None;
    }

    fn rect(&self) -> geometry::Rect {
        let size = self
            .window
            .as_ref()
            .map_or(PhysicalSize::new(1, 1), |w| w.inner_size());
        let video = self
            .renderer
            .as_ref()
            .and_then(Renderer::video_size)
            .unwrap_or(self.display);
        geometry::video_rect((size.width, size.height), video)
    }

    fn create_window(&mut self, el: &ActiveEventLoop, title: String) -> Result<()> {
        let (lw, lh) = self.logical;
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_name(self.app_id.clone(), "")
            .with_inner_size(LogicalSize::new(lw, lh))
            .with_min_inner_size(LogicalSize::new(200, 150));
        if let Some(token) = self.launch_token.take() {
            attrs = attrs.with_activation_token(ActivationToken::from_raw(token));
        }
        let window = Arc::new(el.create_window(attrs).context("create window")?);
        self.scale = window.scale_factor();
        let renderer = Renderer::new(window.clone(), el.owned_display_handle())?;
        window.request_redraw();
        // Text input (text-input-v3): a PC input method's preedit/commit arrive as `Ime`.
        window.set_ime_allowed(true);
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.update_ime_area();
        Ok(())
    }

    fn activate(&mut self, token: Option<String>) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some(token) = token else {
            // No token: the compositor will not let us take focus; ask for attention instead.
            window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            return;
        };
        if self.activator.is_none() {
            match activation::Activator::new(&window) {
                Ok(a) => self.activator = Some(a),
                Err(error) => {
                    tracing::warn!(%error, "xdg-activation unavailable");
                    window.request_user_attention(Some(
                        winit::window::UserAttentionType::Informational,
                    ));
                    return;
                }
            }
        }
        let a = self.activator.as_ref().expect("set above");
        match a.activate(&token) {
            Ok(()) => tracing::info!("activated by a second open"),
            Err(error) => tracing::warn!(%error, "activation failed"),
        }
    }

    /// Asks the phone for a display matching the window's physical size.
    fn maybe_resize(&mut self, (pw, ph): (u32, u32)) {
        let Some(win) = self.state.win() else { return };
        if self.closing.is_some() || self.disconnected.is_some() {
            return;
        }
        let logical = (
            (pw as f64 / self.scale).round() as u32,
            (ph as f64 / self.scale).round() as u32,
        );
        let (w, h, dpi) = display_request(logical, self.scale);
        if self.requests.latest() == Some((w, h)) {
            return;
        }
        tracing::info!(w, h, dpi, "resize");
        self.requests.push((w, h));
        self.send_control(win, Control::Resize { w, h, dpi });
    }

    fn on_resized(&mut self, w: u32, h: u32) {
        self.display = (w, h);
        match self.requests.classify((w, h)) {
            // Our own resize (possibly late during a drag, possibly encoder-aligned).
            ResizedKind::Requested => return,
            ResizedKind::Unrequested => {
                tracing::debug!(w, h, "unrequested resize; letterboxing");
                return;
            }
            ResizedKind::Rotation => {}
        }
        // The app rotated its display: the phone now stands at (w, h). Turn the window,
        // keeping its height.
        self.requests.rotated((w, h));
        let Some(window) = self.window.clone() else {
            return;
        };
        let cur = window.inner_size().to_logical::<f64>(self.scale);
        let cur = (cur.width.round() as u32, cur.height.round() as u32);
        if let Some((lw, lh)) = rotation_request(cur, (w, h)) {
            tracing::info!(
                phone_w = w,
                phone_h = h,
                lw,
                lh,
                "app rotated; turning the window"
            );
            // The resize this causes is debounced and sent as usual. If KWin refuses
            // (maximised/tiled), the video stays letterboxed.
            let _ = window.request_inner_size(LogicalSize::new(lw, lh));
        }
    }

    fn on_control(&mut self, el: &ActiveEventLoop, stream: u32, c: Control) {
        match c {
            Control::Error { msg, .. } => {
                tracing::error!(stream, msg, "error from phone");
                match self.state.notice(stream, &msg) {
                    // lanternd shows the unlock notification and reopens us after the unlock.
                    Some(Notice::Locked) => {
                        tracing::warn!("phone locked; enter its PIN in Lantern's notification")
                    }
                    // lanternd's connect prompt shows "Connect your <phone>" with Connect.
                    Some(Notice::Offered) => {
                        let serial = self.id.phone.clone().unwrap_or_default();
                        let name = crate::daemon::companion::names()(&serial).unwrap_or(serial);
                        tracing::info!("connect notice: {}", outcome::offered_summary(&name));
                    }
                    Some(notice) => notify_connect_phone(&self.id, notice),
                    None => {}
                }
                if let Some(exit) = self.state.on_error(stream, msg) {
                    self.finish(el, exit);
                }
            }
            Control::Focus { activation_token } => {
                if self.state.win() == Some(stream) {
                    self.activate(activation_token);
                } else if self.state.win().is_none() {
                    self.pending_focus = Some((stream, activation_token));
                }
            }
            Control::Opened {
                display: phone_display,
                task,
                codec,
                w,
                h,
                moved,
                label,
                work,
            } if self.state.win().is_none() => {
                tracing::info!(win = stream, phone_display, task, %codec, w, h, moved, work, "opened");
                if moved {
                    eprintln!("{}", self.id.moved_notice());
                }
                self.state.opened(stream);
                self.display = (w, h);
                let title = self.id.title(label.as_deref(), work);
                if let Err(error) = self.create_window(el, title) {
                    eprintln!("lantern: {error:#}");
                    self.exit(el, 1);
                    return;
                }
                if let Some((s, token)) = self.pending_focus.take() {
                    if s == stream {
                        self.activate(token);
                    }
                }
            }
            Control::Resized { w, h } if self.state.win() == Some(stream) => {
                tracing::info!(w, h, "resized");
                self.on_resized(w, h);
            }
            Control::Closed { reason } => match self.state.on_closed(stream, reason) {
                Some(exit) => {
                    tracing::info!(stream, ?reason, "closed");
                    self.finish(el, exit);
                }
                None => tracing::debug!(stream, ?reason, "ignored closed"),
            },
            other => tracing::debug!(stream, ?other, "ignored control"),
        }
    }

    fn on_disconnected(&mut self, el: &ActiveEventLoop) {
        if self.closing.is_some() {
            self.exit(el, 0);
        } else if self.window.is_some() {
            tracing::warn!("daemon connection closed: phone disconnected");
            let frame = render::message_frame(self.last_frame.as_deref(), "Phone disconnected");
            if let (Some(r), Some(w)) = (self.renderer.as_mut(), self.window.as_ref()) {
                r.upload(&frame);
                w.request_redraw();
            }
            self.slot.lock().unwrap().take();
            self.disconnected = Some(Instant::now() + DISCONNECTED_SHOW);
        } else if let Some((win, _)) = self.pending_focus {
            tracing::info!(win, "already open; focused the existing window");
            self.exit(el, 0);
        } else {
            let exit = self.state.on_disconnected();
            self.finish(el, exit);
        }
    }

    fn request_close(&mut self) {
        if self.closing.is_some() {
            return;
        }
        if let Some(win) = self.state.win() {
            tracing::info!(win, "closing");
            self.send_control(win, Control::Close);
        }
        self.closing = Some(Instant::now() + CLOSE_WAIT);
    }

    fn run_debug_step(&mut self, step: DebugStep) {
        log_debug_step(&step);
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        let at = |fx: f64, fy: f64| (fx * size.width as f64, fy * size.height as f64);
        let rect = self.rect();
        match step {
            DebugStep::Tap(fx, fy) => {
                let (x, y) = at(fx, fy);
                let ev = self.input.cursor_moved(rect, x, y);
                self.send_input(ev);
                let ev = self
                    .input
                    .mouse_button(rect, MouseButton::Left, ElementState::Pressed);
                self.send_input(ev);
                let ev = self
                    .input
                    .mouse_button(rect, MouseButton::Left, ElementState::Released);
                self.send_input(ev);
            }
            DebugStep::Scroll(fx, fy, v) => {
                let (x, y) = at(fx, fy);
                let ev = self.input.cursor_moved(rect, x, y);
                self.send_input(ev);
                for _ in 0..(v.abs().round() as u32).max(1) {
                    let ev = self
                        .input
                        .wheel(rect, MouseScrollDelta::LineDelta(0.0, v.signum()));
                    self.send_input(ev);
                }
            }
            DebugStep::Key(code, ctrl) => {
                // The real key path, with the text a US layout gives (none while Ctrl is held).
                let (pressed, released) = (ElementState::Pressed, ElementState::Released);
                let mods = self.input.mods;
                if ctrl {
                    self.key_event(KeyCode::ControlLeft, None, false, pressed, false);
                    self.input.mods = ModifiersState::CONTROL;
                }
                let mut buf = [0u8; 4];
                let text = keymap::us_char(code, false).map(|c| &*c.encode_utf8(&mut buf));
                self.key_event(code, text, false, pressed, false);
                self.key_event(code, None, false, released, false);
                if ctrl {
                    self.input.mods = ModifiersState::empty();
                    self.key_event(KeyCode::ControlLeft, None, false, released, false);
                }
                self.input.mods = mods;
            }
            DebugStep::Ime(op, text) => self.send_ime(op, &text),
            DebugStep::Focus => self.focused(),
            DebugStep::Close => self.request_close(),
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.open_sent {
            return;
        }
        self.open_sent = true;
        // No window yet (it appears on `opened`, so a refused or already-open app never
        // flashes one): use the outputs' scale. The window corrects it with a resize.
        self.scale = el
            .available_monitors()
            .map(|m| m.scale_factor())
            .fold(0.0, f64::max);
        if self.scale <= 0.0 {
            self.scale = 1.0;
        }
        let (w, h, dpi) = display_request(self.logical, self.scale);
        self.requests.push((w, h));
        tracing::info!(
            pkg = self.id.pkg,
            user = self.id.user,
            w,
            h,
            dpi,
            scale = self.scale,
            "open"
        );
        let open = Control::Open {
            pkg: self.id.pkg.clone(),
            user: self.id.user,
            w,
            h,
            dpi,
            activation_token: self.launch_token.clone(),
            phone: self.id.phone.clone(),
            sound: true,
            mic: true,
        };
        self.send_control(0, open);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        if self.exiting {
            return;
        }
        match event {
            UserEvent::Control(stream, c) => self.on_control(el, stream, c),
            UserEvent::FrameReady => {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            UserEvent::Disconnected => self.on_disconnected(el),
            UserEvent::Fatal(msg) => {
                eprintln!("lantern: {msg}");
                self.exit(el, 1);
            }
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let rect = self.rect();
        match event {
            WindowEvent::CloseRequested => self.request_close(),
            WindowEvent::Resized(size) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
                self.debounce
                    .push(Instant::now(), (size.width, size.height));
                self.update_ime_area();
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.scale = scale_factor,
            WindowEvent::Focused(true) => self.focused(),
            WindowEvent::Focused(false) => self.blurred(rect),
            WindowEvent::RedrawRequested => {
                let Some(r) = self.renderer.as_mut() else {
                    return;
                };
                if self.disconnected.is_none() {
                    if let Some(f) = self.slot.lock().unwrap().take() {
                        r.upload(&f);
                        self.last_frame = Some(f);
                        if self.next_debug.is_none() && !self.debug_steps.is_empty() {
                            self.next_debug = Some(Instant::now() + DEBUG_STEP);
                        }
                    }
                }
                r.draw();
            }
            WindowEvent::CursorMoved {
                position: PhysicalPosition { x, y },
                ..
            } => {
                let ev = self.input.cursor_moved(rect, x, y);
                self.send_input(ev);
            }
            WindowEvent::CursorLeft { .. } => self.input.cursor_left(),
            WindowEvent::MouseInput { state, button, .. } => {
                let ev = self.input.mouse_button(rect, button, state);
                self.send_input(ev);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let ev = self.input.wheel(rect, delta);
                self.send_input(ev);
            }
            WindowEvent::ModifiersChanged(m) => self.input.mods = m.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if is_synthetic {
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    let dead = matches!(event.logical_key, Key::Dead(_));
                    let text = event.text.as_deref();
                    self.key_event(code, text, dead, event.state, event.repeat);
                }
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Enabled => {}
                Ime::Preedit(text, _) => self.send_ime(ImeOp::Compose, &text),
                Ime::Commit(text) => self.send_ime(ImeOp::Commit, &text),
                Ime::Disabled => {
                    if self.preedit {
                        self.send_ime(ImeOp::Finish, "");
                    }
                }
            },
            _ => {}
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.teardown();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self.closing.is_some_and(|t| now >= t) {
            tracing::warn!("no closed from the phone in time; exiting");
            return self.exit(el, 0);
        }
        if self.disconnected.is_some_and(|t| now >= t) {
            return self.exit(el, 1);
        }
        if let Some(size) = self.debounce.due(now) {
            self.maybe_resize(size);
        }
        if self.next_debug.is_some_and(|t| now >= t) {
            if let Some(step) = self.debug_steps.pop_front() {
                self.run_debug_step(step);
            }
            self.next_debug = (!self.debug_steps.is_empty()).then(|| now + DEBUG_STEP);
        }
        let wake = [
            self.closing,
            self.disconnected,
            self.debounce.deadline(),
            self.next_debug,
        ]
        .into_iter()
        .flatten()
        .min();
        el.set_control_flow(match wake {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

/// The phone `lantern open` without `--phone` uses: [`resolve::resolve`] over lanternd's phones
/// (`lantern status` on `sock`) and the phones whose menu entries list the app. `None`: no
/// phone to name (lanternd unreachable, or nothing known and none live); the open then goes
/// without one, as before.
fn pick_phone(sock: &Path, pkg: &str, user: u32) -> Option<String> {
    let report = match ipc::query_status(sock) {
        Ok(report) => report,
        Err(error) => {
            tracing::debug!(
                error = format!("{error:#}"),
                "no lanternd status; open names no phone"
            );
            return None;
        }
    };
    let have = match crate::daemon::catalog::Dirs::from_env() {
        Ok(dirs) => crate::daemon::catalog::phones_with(&dirs, pkg, user),
        Err(error) => {
            tracing::warn!(error = format!("{error:#}"), "menu entries unreadable");
            Vec::new()
        }
    };
    let target = resolve::resolve(&report.phones, &have);
    tracing::info!(?target, ?have, "picked the phone");
    match target {
        resolve::Target::Phone(serial) | resolve::Target::Connect(Some(serial)) => Some(serial),
        resolve::Target::Connect(None) => None,
    }
}

/// "Connect your …": the app (named as in its menu entry, with its icon) opens once a phone
/// that has it is plugged in, named from the device records. For [`Notice::NotOnThisPhone`]
/// the connected phone comes from `lantern status` (none if that fails). [`Notice::Paused`]
/// gets "Lantern is disconnected" instead. The exit status is unaffected.
fn notify_connect_phone(id: &identity::Identity, notice: Notice) {
    if !notice.own_notification() {
        return;
    }
    if notice == Notice::Paused {
        let (summary, body, icon) = match crate::daemon::catalog::Dirs::from_env() {
            Ok(dirs) => crate::daemon::catalog::paused_notice(&dirs, &id.pkg, id.user),
            Err(_) => (
                "Lantern is disconnected".to_owned(),
                format!("Click Connect in Lantern's tray menu to open {}.", id.pkg),
                None,
            ),
        };
        tracing::info!("paused notice: {summary}");
        crate::notify::send(&summary, &body, icon.as_deref());
        return;
    }
    let here = match notice {
        Notice::NoPhone | Notice::Paused | Notice::Locked | Notice::Offered => None,
        Notice::NotOnThisPhone => ipc::runtime_dir()
            .and_then(|dir| ipc::query_status(&ipc::socket_path_in(&dir)))
            .ok()
            .and_then(|report| report.serial),
    };
    let (summary, body, icon) = match crate::daemon::catalog::Dirs::from_env() {
        Ok(dirs) => {
            let names = crate::daemon::companion::names();
            match &id.phone {
                // The open named its phone: that is the one to connect.
                Some(phone) => crate::daemon::catalog::connect_notice_for_phone(
                    &dirs, &*names, &id.pkg, id.user, phone,
                ),
                None => crate::daemon::catalog::connect_notice(
                    &dirs,
                    &*names,
                    &id.pkg,
                    id.user,
                    here.as_deref(),
                ),
            }
        }
        Err(_) => (
            "Connect your phone".to_owned(),
            format!("{} opens when your phone is connected by USB.", id.pkg),
            None,
        ),
    };
    tracing::info!("connect notice: {summary}");
    crate::notify::send(&summary, &body, icon.as_deref());
}

/// The window's app_id and `windows.json` key. With `--phone S` they come from the
/// [`Naming`](crate::naming::Naming) in `state_dir` (no state dir: no primary); without it they
/// are today's [`identity::app_id`] / [`identity::Identity::size_key`].
fn window_names(id: &identity::Identity, state_dir: Option<&Path>) -> (String, String) {
    match &id.phone {
        Some(serial) => {
            let naming = state_dir
                .map(crate::naming::Naming::load)
                .unwrap_or_default();
            (
                naming.app_id(&id.pkg, id.user, serial),
                naming.size_key(&id.pkg, id.user, serial),
            )
        }
        None => (id.app_id(), id.size_key()),
    }
}

/// Runs `lantern open [--phone S] [--user N] <pkg>`; returns the process exit code.
pub fn run(id: &identity::Identity) -> Result<i32> {
    let mut id = id.clone();
    // Our launch token goes to the daemon (for an already-open window) and to our own window;
    // children must not inherit it.
    let launch_token = std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    std::env::remove_var("XDG_ACTIVATION_TOKEN");
    std::env::remove_var("DESKTOP_STARTUP_ID");
    let for_agent = opened_for_agent(std::env::var_os(AGENT_WINDOW_ENV));
    std::env::remove_var(AGENT_WINDOW_ENV);

    let sock_path = ipc::socket_path_in(&ipc::runtime_dir()?);
    if id.phone.is_none() {
        // From here on the window acts as `--phone <serial>` (names, size key, `open.phone`).
        id.phone = pick_phone(&sock_path, &id.pkg, id.user);
    }
    let sock = match UnixStream::connect(&sock_path) {
        Ok(sock) => sock,
        Err(error) => {
            if outcome::daemon_unreachable(&error) {
                notify_connect_phone(&id, Notice::NoPhone);
            }
            return Err(error).with_context(|| {
                format!(
                    "lanternd is not running (cannot connect to {})",
                    sock_path.display()
                )
            });
        }
    };

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .context("start the event loop")?;
    let slot: Slot = Arc::default();
    let (tx, rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    // Kept to end the reader (and so the shot server's sender) when the window exits.
    let reader_end = sock.try_clone()?;
    {
        let (rsock, proxy, slot) = (sock.try_clone()?, event_loop.create_proxy(), slot.clone());
        // The shot server answers on our stream through the writer.
        let shots = ShotServer::new(tx.clone());
        std::thread::Builder::new()
            .name("ipc-read".into())
            .spawn(move || reader(rsock, proxy, slot, shots))?;
        std::thread::Builder::new()
            .name("ipc-write".into())
            .spawn(move || writer(sock, rx, done_tx))?;
    }

    let debug_steps = std::env::var("LANTERN_DEBUG_INPUT")
        .map(|s| parse_debug_steps(&s))
        .unwrap_or_default();
    let (app_id, size_key) = window_names(&id, crate::daemon::companion::state_dir().as_deref());
    let mut app = App {
        id,
        app_id,
        tx,
        slot,
        launch_token,
        logical: remembered_size(&size_key),
        open_sent: false,
        state: OpenState::default(),
        window: None,
        renderer: None,
        activator: None,
        pending_focus: None,
        scale: 1.0,
        display: (0, 0),
        requests: ResizeRequests::default(),
        debounce: Debouncer::new(),
        input: InputState::default(),
        preedit: false,
        last_frame: None,
        closing: None,
        disconnected: None,
        exit_code: 0,
        exiting: false,
        final_size: None,
        debug_steps: debug_steps.into(),
        next_debug: None,
    };
    event_loop.run_app(&mut app).context("event loop")?;

    keep_final_size(
        sizes_path().as_deref(),
        &size_key,
        app.final_size,
        for_agent,
    );
    // Let the writer flush (e.g. our `close`), but never hang on a stuck daemon.
    let code = app.exit_code;
    drop(app);
    end_reader(&reader_end);
    let _ = done_rx.recv_timeout(Duration::from_millis(500));
    Ok(code)
}

/// What a window sends on losing the keyboard focus: `releases` (see
/// [`input::InputState::focus_lost`]) as input on stream `win`, then `blur` on the same stream,
/// so lanternd knows no Lantern window of this app has the focus (it never forwards it).
fn focus_lost_frames(win: u32, releases: Vec<InputEvent>) -> Vec<Frame> {
    releases
        .into_iter()
        .map(|ev| Frame {
            kind: Kind::Input,
            stream: win,
            payload: ev.encode(),
        })
        .chain(std::iter::once(Frame {
            kind: Kind::Control,
            stream: win,
            payload: Control::Blur.encode(),
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Binding (1), window side: a lost focus sends the key releases first, then `blur` on the
    /// window's own stream (lanternd consumes it).
    #[test]
    fn focus_lost_sends_releases_then_blur() {
        let up = InputEvent::Key {
            action: lantern_proto::KeyAction::Up,
            keycode: 29,
            meta: 0,
            repeat: 0,
        };
        let frames = focus_lost_frames(7, vec![up]);
        assert_eq!(frames.len(), 2);
        assert_eq!((frames[0].kind, frames[0].stream), (Kind::Input, 7));
        assert_eq!(InputEvent::decode(&frames[0].payload).unwrap(), up);
        assert_eq!((frames[1].kind, frames[1].stream), (Kind::Control, 7));
        assert_eq!(Control::decode(&frames[1].payload).unwrap(), Control::Blur);
        let frames = focus_lost_frames(3, vec![]);
        assert_eq!(frames.len(), 1);
        assert_eq!(Control::decode(&frames[0].payload).unwrap(), Control::Blur);
    }

    #[test]
    fn debug_steps_text_compose_finish_and_ctrl_keys() {
        let steps = parse_debug_steps(
            "focus;tap:0.5,0.15;text:Tiếng Việt 👍;compose:việ;finish;key:Ctrl+C;key:ctrl+v;key:a;key:Escape;key:Ctrl+Escape;close",
        );
        let got: Vec<String> = steps.iter().map(|s| format!("{s:?}")).collect();
        assert_eq!(
            got,
            [
                "Focus",
                "Tap(0.5, 0.15)",
                "Ime(Commit, 19 bytes)",
                "Ime(Compose, 5 bytes)",
                "Ime(Finish, 0 bytes)",
                "Key(KeyC, true)",
                "Key(KeyV, true)",
                "Key(KeyA, false)",
                "Key(Escape, false)",
                "Close",
            ]
        );
        // The texts themselves (the `Debug` above never shows them).
        assert!(matches!(
            &steps[2..4],
            [DebugStep::Ime(ImeOp::Commit, a), DebugStep::Ime(ImeOp::Compose, b)]
                if a == "Tiếng Việt 👍" && b == "việ"
        ));
        // Text keeps inner spaces and commas.
        assert!(matches!(
            &parse_debug_steps("text:a, b")[..],
            [DebugStep::Ime(ImeOp::Commit, t)] if t == "a, b"
        ));
    }

    #[test]
    fn concurrent_remember_size_keeps_every_window() {
        let dir = std::env::temp_dir().join(format!("lantern-sizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("windows.json");
        for round in 0..20 {
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let path = path.clone();
                    std::thread::spawn(move || {
                        remember_size_in(&path, &format!("pkg{round}.{i}"), (300 + i, 200))
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap().unwrap();
            }
        }
        let sizes = load_sizes(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(sizes.len(), 160, "lost updates: {} of 160", sizes.len());
    }

    #[test]
    fn sizes_are_remembered_per_user() {
        let dir = std::env::temp_dir().join(format!("lantern-sizes-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("windows.json");
        let user = |n| identity::Identity {
            pkg: "com.a".into(),
            user: n,
            phone: None,
        };
        remember_size_in(&path, &user(0).size_key(), (900, 700)).unwrap();
        remember_size_in(&path, &user(10).size_key(), (500, 400)).unwrap();
        let sizes = load_sizes(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(sizes.len(), 2);
        assert_eq!((sizes["com.a"].w, sizes["com.a"].h), (900, 700));
        assert_eq!((sizes["com.a:10"].w, sizes["com.a:10"].h), (500, 400));
    }

    /// Ruling on accept-fix3 Important 1: a window lanternd opened for an agent may start at his
    /// saved size but never writes it, however it was resized before it closed; his own windows
    /// still save theirs.
    #[test]
    fn an_agent_window_leaves_his_saved_size_untouched() {
        let dir = std::env::temp_dir().join(format!("lantern-sizes-agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("windows.json");
        let key = "com.android.settings@20e9318";
        remember_size_in(&path, key, (900, 900)).unwrap();
        let saved = |path: &Path| {
            let s = load_sizes(path)[key];
            (s.w, s.h)
        };
        // KWin shrank the agent's window to 702 and it closed: his 900x900 stays.
        keep_final_size(Some(&path), key, Some((900, 702)), true);
        assert_eq!(saved(&path), (900, 900), "an agent window wrote his size");
        // His own window still saves its final size (regression).
        keep_final_size(Some(&path), key, Some((1000, 800)), false);
        assert_eq!(
            saved(&path),
            (1000, 800),
            "his window no longer saves its size"
        );
        // A maximized/fullscreen close (no final size) writes nothing either way.
        keep_final_size(Some(&path), key, None, false);
        assert_eq!(saved(&path), (1000, 800));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The marker lanternd sets only on an agent's open: exactly `1` counts.
    #[test]
    fn only_the_agent_marker_makes_an_agent_window() {
        use std::ffi::OsString;
        assert!(opened_for_agent(Some(OsString::from("1"))));
        assert!(!opened_for_agent(None));
        assert!(!opened_for_agent(Some(OsString::from(""))));
        assert!(!opened_for_agent(Some(OsString::from("0"))));
    }

    #[test]
    fn remembered_size_per_phone() {
        let dir = std::env::temp_dir().join(format!("lantern-sizes-phone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::naming::Naming {
            primary: Some("ZD222LMDFV".into()),
        }
        .save(&dir)
        .unwrap();
        let on = |phone: Option<&str>| identity::Identity {
            pkg: "com.a".into(),
            user: 10,
            phone: phone.map(str::to_owned),
        };
        let primary = window_names(&on(Some("ZD222LMDFV")), Some(&dir));
        let other = window_names(&on(Some("20e9318")), Some(&dir));
        assert_eq!(
            primary,
            ("lantern.com.a-u10".to_owned(), "com.a:10".to_owned())
        );
        assert_eq!(
            other,
            (
                "lantern.com.a-u10-p20e9318".to_owned(),
                "com.a:10@20e9318".to_owned()
            )
        );
        // Without a phone (none resolved) the names are today's.
        assert_eq!(
            window_names(&on(None), Some(&dir)),
            ("lantern.com.a-u10".to_owned(), "com.a:10".to_owned())
        );
        // Without a state dir there is no primary: the phone's names are suffixed.
        assert_eq!(
            window_names(&on(Some("ZD222LMDFV")), None).0,
            "lantern.com.a-u10-pZD222LMDFV"
        );
        let path = dir.join("windows.json");
        remember_size_in(&path, &primary.1, (900, 700)).unwrap();
        remember_size_in(&path, &other.1, (500, 400)).unwrap();
        let sizes = load_sizes(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(sizes.len(), 2);
        assert_eq!((sizes["com.a:10"].w, sizes["com.a:10"].h), (900, 700));
        assert_eq!(
            (sizes["com.a:10@20e9318"].w, sizes["com.a:10@20e9318"].h),
            (500, 400)
        );
    }

    const SECRET: &str = "zq7-agent-secret-5813";

    /// The folded minor: an `Ime` debug step is logged with its kind and length, never its text.
    #[test]
    fn debug_step_log_has_no_text() {
        crate::test_log::logs(|log| {
            log_debug_step(&DebugStep::Ime(ImeOp::Commit, SECRET.into()));
            log_debug_step(&DebugStep::Ime(ImeOp::Compose, SECRET.into()));
            log_debug_step(&DebugStep::Tap(0.5, 0.25));
            let text = log.text();
            assert!(!text.contains(SECRET), "typed text in the log");
            assert!(!text.contains("zq7"), "typed text in the log");
            assert_eq!(log.count("INFO", "debug input"), 3);
            let ime = text.lines().filter(|l| l.contains("step=ime")).count();
            assert_eq!(ime, 2, "{text}");
            assert_eq!(log.count("INFO", &format!("len={}", SECRET.len())), 2);
            assert_eq!(log.count("INFO", "op=Commit"), 1);
            assert_eq!(log.count("INFO", "Tap(0.5, 0.25)"), 1);
        });
    }

    /// A `shot` is answered only on our own window's stream after `opened`, and never reaches
    /// the event loop; one on another stream or before `opened` is ignored with a debug line.
    #[test]
    fn shot_is_answered_only_on_our_stream_after_opened() {
        let (tx, rx) = mpsc::channel();
        let shots = ShotServer::new(tx);
        let mut route = Route::default();
        let opened = Control::Opened {
            display: 5,
            task: 6,
            codec: "h265".into(),
            w: 1080,
            h: 2400,
            moved: false,
            label: None,
            work: false,
        };
        crate::test_log::logs(|log| {
            assert_eq!(route.control(3, Control::Shot { id: 1 }, &shots), None);
            assert_eq!(
                route.control(3, opened.clone(), &shots),
                Some(opened.clone())
            );
            assert_eq!(route.control(4, Control::Shot { id: 2 }, &shots), None);
            assert_eq!(route.control(3, Control::Shot { id: 3 }, &shots), None);
            // Other controls still go to the event loop.
            assert_eq!(
                route.control(3, Control::Resized { w: 1, h: 2 }, &shots),
                Some(Control::Resized { w: 1, h: 2 })
            );
            assert_eq!(log.count("DEBUG", "ignored shot"), 2, "{}", log.text());
        });
        drop(shots);
        let replies: Vec<Frame> = rx.iter().collect();
        assert_eq!(replies.len(), 1, "one reply, for id 3 only");
        assert_eq!(replies[0].stream, 3);
        assert!(matches!(
            Control::decode(&replies[0].payload).unwrap(),
            Control::ShotResult { id: 3, .. }
        ));
    }

    /// W1 (T3-M2): `DebugStep`'s `Debug` never prints an input-method step's text, so a
    /// `?step` anywhere cannot log it; (T3-M3) an unknown step is logged by its length, not its
    /// text.
    #[test]
    fn debug_step_debug_and_unknown_step_log_have_no_text() {
        for step in [
            DebugStep::Ime(ImeOp::Commit, SECRET.into()),
            DebugStep::Ime(ImeOp::Compose, SECRET.into()),
        ] {
            let shown = format!("{step:?} {step:#?}");
            assert!(!shown.contains("zq7"), "Debug shows the text: {shown}");
            assert!(
                shown.contains(&format!("{} bytes", SECRET.len())),
                "{shown}"
            );
        }
        crate::test_log::logs(|log| {
            let typo = format!("txt:{SECRET}");
            assert!(parse_debug_steps(&format!("focus;{typo}")).len() == 1);
            let text = log.text();
            assert!(!text.contains("zq7"), "unknown step's text in the log");
            assert_eq!(
                log.count("WARN", "ignoring unknown LANTERN_DEBUG_INPUT step"),
                1,
                "{text}"
            );
            assert_eq!(log.count("WARN", &format!("len={}", typo.len())), 1);
        });
    }

    /// W1: the reader hands a `shot` for its window to the shot server (its answer goes out on
    /// the window's stream) and never forwards it to the event loop; everything else is.
    #[test]
    fn reader_routes_shot_to_the_shot_server() {
        let (mut daemon, ours) = UnixStream::pair().unwrap();
        let (tx, replies) = mpsc::channel();
        let shots = ShotServer::new(tx);
        let (events_tx, events) = mpsc::channel();
        let reading = std::thread::spawn(move || {
            let send = move |e: UserEvent| {
                let seen = match e {
                    UserEvent::Control(stream, c) => {
                        format!("control {stream} {}", c.encode().len())
                    }
                    UserEvent::FrameReady => "frame".into(),
                    UserEvent::Disconnected => "disconnected".into(),
                    UserEvent::Fatal(_) => "fatal".into(),
                };
                events_tx.send(seen).is_ok()
            };
            read_from(ours, send, Slot::default(), shots);
        });
        let opened = Control::Opened {
            display: 5,
            task: 6,
            codec: "h264".into(),
            w: 720,
            h: 1440,
            moved: false,
            label: None,
            work: false,
        };
        let resized = Control::Resized { w: 1, h: 2 };
        for (stream, c) in [
            (3, opened.clone()),
            (3, Control::Shot { id: 7 }),
            (3, resized.clone()),
        ] {
            let frame = Frame {
                kind: Kind::Control,
                stream,
                payload: c.encode(),
            };
            write_frame(&mut daemon, &frame).unwrap();
        }
        drop(daemon);
        reading.join().unwrap();
        let got: Vec<String> = events.iter().collect();
        assert_eq!(
            got,
            [
                format!("control 3 {}", opened.encode().len()),
                format!("control 3 {}", resized.encode().len()),
                "disconnected".to_owned(),
            ],
            "a shot reached the event loop, or another control did not"
        );
        // The shot server answered it on stream 3 with its id (no picture yet).
        let reply = replies.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(reply.stream, 3);
        assert!(matches!(
            Control::decode(&reply.payload).unwrap(),
            Control::ShotResult { id: 7, .. }
        ));
    }

    /// The window's exit shuts the socket's read side, which ends the reader (and with it the
    /// shot server's writer sender), so the writer can finish without waiting out its timeout.
    #[test]
    fn shutdown_read_ends_a_blocked_reader() {
        let (a, _b) = UnixStream::pair().unwrap();
        let reading = a.try_clone().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reading = reading;
            let _ = tx.send(
                read_frame(&mut reading)
                    .map(|f| f.is_none())
                    .unwrap_or(true),
            );
        });
        end_reader(&a);
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true));
    }
}
