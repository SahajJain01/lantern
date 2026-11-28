//! Daemon <-> window IPC over `$XDG_RUNTIME_DIR/lantern/daemon.sock`.
//!
//! Several phones can be live at once, each with its own helper link ([`Hub::session_up`]).
//! Each `lantern open` process is one client. Its first frame is `Control::Open` on stream 0;
//! it goes to the phone it names, else to the default phone (the link that came up last), and
//! the daemon claims `serial|pkg:user` in the [`Registry`] (window ids are unique across phones
//! and never reused within the run):
//! - New window `N`: the Open (minus `activation_token` and `phone`) goes to that phone's helper
//!   on stream `N`, and from then on frames on stream `N` pass through unchanged in both
//!   directions, between that client and that phone's helper only.
//! - An Open naming a `phone` with no live link is refused: with the connect prompt running,
//!   lanternd offers to connect that phone ([`CONNECT_OFFERED`]).
//! - Already open on that phone: the existing window's client gets `focus{activation_token}`
//!   on its stream, the new client gets `focus` (stream = existing id) and is closed.
//!
//! The helper side is never blocked by a client: each client has a bounded outbound queue, and a
//! client that overflows it is dropped exactly as if it had disconnected (close = quit).
//!
//! A client whose first frame is `Control::Agent` is an agent (`lantern mcp`): it then sends
//! `agent_call`s on stream 0 and gets one `agent_reply` per call (`ipc_agents.rs`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::future::join_all;
use lantern_proto::{
    read_frame_async, valid_notif_key, write_frame_async, AgentError, AgentResult, CompanionState,
    Control, DaemonCmd, Frame, InputEvent, Kind, NotifStatus, NotifText, PhoneState, SessionState,
    StatusReport, WindowInfo, MAX_CLIP, MAX_IME_TEXT, MAX_NOTIF_TEXT, MAX_NOTIF_TITLE,
};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{timeout, Instant};

use super::agent_input::{counts_as_his_input, UserActivity};
use super::catalog::{AppEntry, Catalog};
use super::control::{Command, View};
use super::registry::{Claim, Registry};
use crate::clipboard::{ClipFan, ClipHandle, PcOffer};
use crate::notifs::{NotifClick, NotifEvent, Shown};
use crate::settings::Settings;
use crate::unlock::{LockEvent, Pin};

/// Frames queued per client before it counts as stuck (~4 s of 60 fps video).
pub const CLIENT_QUEUE: usize = 240;
/// A single write to a client that takes longer than this ends that client.
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the daemon waits for room in the helper's outbound queue before declaring the
/// helper wedged (the session is then restarted).
const HELPER_SEND_TIMEOUT: Duration = Duration::from_secs(1);
/// A client must send its `open` within this long of connecting, or it is closed.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

pub const NOT_CONNECTED: &str = "phone not connected";
/// The open's app is in the menu for other phones only (known once this phone has synced).
pub const NOT_ON_THIS_PHONE: &str = "app not on this phone";
/// The user disconnected the phone in Lantern (tray or `lantern disconnect`).
pub const PAUSED: &str = "phone disconnected in Lantern";
/// The open named a phone that isn't connected, and lanternd's connect prompt offered to connect
/// it ("Connect your <phone>" with a Connect button): the window shows no notice of its own.
pub const CONNECT_OFFERED: &str = "phone not connected; Lantern offered to connect it";
/// Replaces the helper's error for an open that failed while the phone's PIN lock was in the
/// way: lanternd shows the unlock notification and reopens the app after the unlock.
pub const PHONE_LOCKED: &str = "phone locked";
/// How long an open the lock blocked waits for the unlock before it is forgotten.
pub const REOPEN_WITHIN: Duration = Duration::from_secs(120);
/// Longest package name a `notif` may carry.
pub const MAX_NOTIF_PKG: usize = 255;
/// How long a phone notification click waits for its app's window to open.
pub const CLICK_WAIT: Duration = Duration::from_secs(10);
/// Why a click was dropped: its phone's session is not the one the notification came from.
pub const CLICK_SESSION_GONE: &str = "session ended or replaced";
/// A phone's notification state msg in status while `notifications` is off in the settings
/// (the helper's own text for a hello with notifications off).
pub const NOTIFS_OFF: &str = "notifications off in Lantern settings";

/// How long lanternd waits for a helper's `ui_tree_result` (Decision 17), and for its
/// `ui_type_result` (an agent's `type_text`, design amendment 21: same UiAutomation queue).
pub const TREE_LIMIT: Duration = Duration::from_secs(10);
/// How long lanternd waits for a window's `shot_result`.
pub const SHOT_LIMIT: Duration = Duration::from_secs(5);
/// How long an agent's `open_app` waits for its window's `opened`.
pub const OPEN_LIMIT: Duration = Duration::from_secs(20);
/// How long an agent's `close_window` waits for its window's release.
pub const CLOSE_LIMIT: Duration = Duration::from_secs(5);
/// Agent actions on a phone wait this long after Sahaj's last input in any of its windows.
pub const USER_PAUSE: Duration = Duration::from_secs(3);
/// Agent connections open at once.
pub const MAX_AGENTS: usize = 16;
/// Requests one agent connection may have waiting at once.
pub const MAX_INFLIGHT: usize = 8;
/// While an agent release is owed to a helper, the run loop retries sending it this often.
pub const OWED_RETRY: Duration = Duration::from_millis(100);
/// An agent action may take its gesture's length plus this (an action without one: this).
pub const ACT_MARGIN: Duration = Duration::from_secs(2);
/// How long an agent's `unlock_phone` waits for the helper's `lock_state` (Plan 8b Decision
/// 10: the helper's `dumpsys trust` read is capped at 3 s and can queue behind one other read).
pub const LOCK_LIMIT: Duration = Duration::from_secs(8);
/// How long an agent's `unlock_phone` (or a locked clipboard call) waits for the unlock
/// prompt's answer: wallet `OP_LIMIT` 10 s + `HANDOFF_WAIT` 2 s + `ATTEMPT_LIMIT` 60 s and a
/// margin (Plan 8b Decision 3).
pub const UNLOCK_LIMIT: Duration = Duration::from_secs(80);
/// How long an agent's clipboard call waits for the helper's `clip_result` (Decision 10).
pub const CLIP_LIMIT: Duration = Duration::from_secs(8);

/// The agent limits (Decision 17); tests pass smaller ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentLimits {
    pub tree: Duration,
    pub shot: Duration,
    pub open: Duration,
    pub close: Duration,
    /// [`LOCK_LIMIT`].
    pub lock: Duration,
    /// [`UNLOCK_LIMIT`].
    pub unlock: Duration,
    /// [`CLIP_LIMIT`].
    pub clip: Duration,
    pub user_pause: Duration,
    pub max_agents: usize,
    pub max_inflight: usize,
    /// Tests only: every action's deadline is this, instead of its gesture's length plus
    /// [`ACT_MARGIN`] (so a deadline can pass while a pointer is still pressed).
    pub act_deadline: Option<Duration>,
}

impl Default for AgentLimits {
    fn default() -> Self {
        Self {
            tree: TREE_LIMIT,
            shot: SHOT_LIMIT,
            open: OPEN_LIMIT,
            close: CLOSE_LIMIT,
            lock: LOCK_LIMIT,
            unlock: UNLOCK_LIMIT,
            clip: CLIP_LIMIT,
            user_pause: USER_PAUSE,
            max_agents: MAX_AGENTS,
            max_inflight: MAX_INFLIGHT,
            act_deadline: None,
        }
    }
}

/// What [`Hub::notif_click`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickOutcome {
    /// The app's window was open: it got the focus and the helper `notif_open`.
    Sent {
        win: u32,
    },
    /// No window: the caller opens the app (`lantern open` with the token); `notif_open` goes
    /// when its window's `opened` arrives within [`CLICK_WAIT`].
    Open,
    /// The window is still opening: `notif_open` goes at its `opened`.
    Waiting,
    Dropped(&'static str),
}

/// A click waiting for its app's window to open on its phone.
struct WaitingClick {
    serial: String,
    session: u64,
    key: String,
    pkg: String,
    user: u32,
    since: Instant,
}

pub fn socket_path_in(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("lantern").join("daemon.sock")
}

/// `$XDG_RUNTIME_DIR`, which must be set to an absolute path.
pub fn runtime_dir() -> Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .context("XDG_RUNTIME_DIR is not set")?;
    let dir = PathBuf::from(dir);
    if !dir.is_absolute() {
        bail!("XDG_RUNTIME_DIR {} is not absolute", dir.display());
    }
    Ok(dir)
}

/// umask is process-wide: concurrent binds must not interleave their set/restore, or one
/// could restore the old mask while another is still creating its socket.
static UMASK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Restores the previous umask on drop. Holds [`UMASK_LOCK`] meanwhile.
struct Umask {
    old: libc::mode_t,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Umask {
    fn set(mask: libc::mode_t) -> Self {
        let lock = UMASK_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // SAFETY: umask has no memory-safety preconditions.
        let old = unsafe { libc::umask(mask) };
        Self { old, _lock: lock }
    }
}

impl Drop for Umask {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { libc::umask(self.old) };
    }
}

/// Creates `<runtime_dir>/lantern` (mode 0700, owned by us) and listens on `daemon.sock` in it.
/// A leftover socket nobody listens on is replaced; a live one means another daemon is running.
pub fn bind(runtime_dir: &Path) -> Result<UnixListener> {
    let dir = runtime_dir.join("lantern");
    let sock = socket_path_in(runtime_dir);
    let _umask = Umask::set(0o077);

    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).with_context(|| format!("create {}", dir.display())),
    }
    let meta =
        std::fs::symlink_metadata(&dir).with_context(|| format!("stat {}", dir.display()))?;
    if !meta.file_type().is_dir() {
        bail!("{} exists and is not a directory; remove it", dir.display());
    }
    // SAFETY: geteuid cannot fail.
    let me = unsafe { libc::geteuid() };
    if meta.uid() != me {
        bail!(
            "{} is owned by uid {}, not by us (uid {me}); refusing to use it",
            dir.display(),
            meta.uid()
        );
    }
    if meta.permissions().mode() & 0o7777 != 0o700 {
        tracing::warn!(dir = %dir.display(), mode = format!("{:o}", meta.permissions().mode() & 0o7777), "tightening socket dir to 0700");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("chmod 0700 {}", dir.display()))?;
    }

    match std::fs::symlink_metadata(&sock) {
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                bail!("{} exists and is not a socket; remove it", sock.display());
            }
            if std::os::unix::net::UnixStream::connect(&sock).is_ok() {
                bail!(
                    "lanternd is already running (socket {} is live)",
                    sock.display()
                );
            }
            tracing::info!(sock = %sock.display(), "removing stale socket");
            std::fs::remove_file(&sock)
                .with_context(|| format!("remove stale {}", sock.display()))?;
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("stat {}", sock.display())),
    }
    UnixListener::bind(&sock).with_context(|| format!("listen on {}", sock.display()))
}

/// `lantern status`: asks the daemon listening on `sock` for its [`StatusReport`]. Blocking.
pub fn query_status(sock: &Path) -> Result<StatusReport> {
    request_report(sock, Control::Status, "status")
}

/// `lantern connect|disconnect [<serial>]`: queues `cmd` for `serial` (without one: the only
/// plugged-in phone) in the daemon listening on `sock` and returns its [`StatusReport`] from
/// before the command applies. Blocking.
pub fn send_daemon_cmd(sock: &Path, cmd: DaemonCmd, serial: Option<&str>) -> Result<StatusReport> {
    request_report(
        sock,
        Control::Daemon {
            cmd,
            serial: serial.map(str::to_owned),
        },
        "daemon command",
    )
}

/// Sends `request` as the first frame and reads the `status_report` it gets.
fn request_report(sock: &Path, request: Control, what: &str) -> Result<StatusReport> {
    let mut stream = std::os::unix::net::UnixStream::connect(sock).with_context(|| {
        format!(
            "lanternd is not running (cannot connect to {})",
            sock.display()
        )
    })?;
    stream.set_read_timeout(Some(OPEN_TIMEOUT))?;
    stream.set_write_timeout(Some(OPEN_TIMEOUT))?;
    lantern_proto::write_frame(&mut stream, &control(0, request))
        .with_context(|| format!("send {what} request"))?;
    let reply = lantern_proto::read_frame(&mut stream)
        .with_context(|| format!("read {what} reply"))?
        .with_context(|| format!("lanternd closed the connection without a {what} reply"))?;
    match (reply.kind, Control::decode(&reply.payload)) {
        (Kind::Control, Ok(Control::StatusReport(report))) => Ok(report),
        (Kind::Control, Ok(Control::Error { msg, .. })) => bail!("lanternd: {msg}"),
        (kind, other) => bail!("unexpected {what} reply: {kind:?} {other:?}"),
    }
}

/// Phone `serial`'s helper stopped draining its queue for [`HELPER_SEND_TIMEOUT`]; that
/// session (only) should end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperWedged {
    pub serial: String,
}

pub enum ClientEvent {
    Frame(u64, Frame),
    Gone(u64),
    /// An agent request's task finished (Task 5's actions): answered by its `rid` only; an
    /// `rid` no longer pending is dropped.
    AgentDone {
        rid: u64,
        outcome: Result<AgentResult, AgentError>,
    },
}

/// What a client is, by its first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClientKind {
    /// No first frame handled yet (or its window was released).
    Pending,
    /// A `lantern open` whose Open was accepted as this new window.
    Window(u32),
    /// A `lantern mcp` (first frame `agent`).
    Agent,
}

struct Client {
    out: mpsc::Sender<Frame>,
    kind: ClientKind,
    /// The connecting process's pid (`SO_PEERCRED`), when the kernel gave one.
    pid: Option<u32>,
    reader: AbortHandle,
    writer: AbortHandle,
}

impl Client {
    /// Closes the client after its queued frames are flushed (the writer ends when `out` drops).
    fn finish(self) {
        drop(self);
    }

    /// Closes the client now, discarding anything queued.
    fn kill(self) {
        self.writer.abort();
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

fn control(stream: u32, c: Control) -> Frame {
    Frame {
        kind: Kind::Control,
        stream,
        payload: c.encode(),
    }
}

/// Limits the helper enforces on host control messages. A value outside them makes the helper
/// throw `ProtocolError`, ending the whole session (every window), so the daemon checks them
/// first. Mirrors `Router.open`/`Router.resize`/`Router.range` in
/// android/helper/src/dev/lantern/helper/Router.java; keep the two in sync. `focus` and `close`
/// carry no range-checked fields.
pub mod limits {
    use std::ops::RangeInclusive;

    /// `open.w`, `open.h`, `resize.w`, `resize.h`: `range(m, "w"|"h", 1, 16384)`.
    pub const SIZE: RangeInclusive<u32> = 1..=16384;
    /// `open.dpi`, `resize.dpi`: `range(m, "dpi", 1, 4096)`.
    pub const DPI: RangeInclusive<u32> = 1..=4096;
    /// `open.user`: `range(m, "user", 0, Integer.MAX_VALUE)`.
    pub const USER: RangeInclusive<u32> = 0..=i32::MAX as u32;

    /// Whether a window geometry is within what the helper accepts.
    pub fn geometry_ok(w: u32, h: u32, dpi: u32) -> bool {
        SIZE.contains(&w) && SIZE.contains(&h) && DPI.contains(&dpi)
    }
}

/// Checks a client frame on its window's own stream and returns what to forward to the
/// helper, or `None` for a protocol error. A malformed input payload or a resize outside
/// [`limits`] would end the whole helper session (every window), so it is caught here and
/// costs only this client; so would an `ime` text over [`MAX_IME_TEXT`] bytes. The activation
/// token is daemon↔window only and is stripped from a client's `focus`.
fn client_frame_for_helper(frame: Frame) -> Option<Frame> {
    match frame.kind {
        Kind::Input => InputEvent::decode(&frame.payload).is_ok().then_some(frame),
        // A window never sends video or audio: its sound and microphone are lanternd's.
        Kind::Video | Kind::Audio => None,
        Kind::Control => match Control::decode(&frame.payload).ok()? {
            Control::Focus { .. } => Some(control(
                frame.stream,
                Control::Focus {
                    activation_token: None,
                },
            )),
            Control::Resize { w, h, dpi } => limits::geometry_ok(w, h, dpi).then_some(frame),
            Control::Close => Some(frame),
            // The helper's Router rejects a text over MAX_IME_TEXT UTF-8 bytes (and an unknown
            // op, which never decodes here). Log the op and size only, never the typed text.
            Control::Ime { op, text } => {
                tracing::debug!(stream = frame.stream, ?op, len = text.len(), "ime");
                (text.len() <= MAX_IME_TEXT).then_some(frame)
            }
            _ => None,
        },
    }
}

/// Sends to phone `serial`'s helper without ever blocking for long: a full queue gets
/// [`HELPER_SEND_TIMEOUT`] to drain. A closed queue means the session is already ending, which
/// the run loop notices on its own.
async fn to_helper(
    serial: &str,
    helper: &mpsc::Sender<Frame>,
    frame: Frame,
) -> Result<(), HelperWedged> {
    match helper.try_send(frame) {
        Ok(()) | Err(TrySendError::Closed(_)) => Ok(()),
        Err(TrySendError::Full(frame)) => {
            match timeout(HELPER_SEND_TIMEOUT, helper.send(frame)).await {
                Ok(_) => Ok(()),
                Err(_) => Err(HelperWedged {
                    serial: serial.to_owned(),
                }),
            }
        }
    }
}

/// One live phone session as the hub sees it.
struct Link {
    serial: String,
    /// The helper's outbound queue.
    helper: mpsc::Sender<Frame>,
    /// The helper jar's SHA-256.
    sha: String,
    /// The helper's last `companion` state and its `msg`.
    companion: Option<(CompanionState, Option<String>)>,
    /// The phone's PIN lock is in the way (`locked` .. `unlocked`).
    locked: bool,
    /// The hub's number for this session (from 1, never reused in a run).
    session: u64,
    /// The helper's last `notif_state` and its `msg`.
    notif: Option<(CompanionState, Option<String>)>,
}

/// Whether `pkg` can be an Android package name: 1..=[`MAX_NOTIF_PKG`] chars of
/// `[A-Za-z0-9_.]`.
fn valid_pkg(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.len() <= MAX_NOTIF_PKG
        && pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

/// The `t` (message type) of a control payload, for logs that must not dump the payload.
fn control_type(payload: &[u8]) -> String {
    serde_json::from_slice::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.get("t").and_then(|t| t.as_str()).map(str::to_owned))
        .unwrap_or_else(|| "?".to_owned())
}

/// One debug line per catalogue message: type, pkg, user, label and icon size, never the icon.
fn log_catalogue(c: &Control) {
    match c {
        Control::App {
            pkg,
            user,
            label,
            work,
            icon,
        } => tracing::debug!(pkg, user, label, work, icon_len = icon.len(), "helper app"),
        Control::AppsEnd { count } => tracing::debug!(count, "helper apps_end"),
        Control::AppRemoved { pkg, user } => tracing::debug!(pkg, user, "helper app_removed"),
        _ => {}
    }
}

#[path = "ipc_agents.rs"]
mod agents;

#[path = "ipc_audio.rs"]
mod audio_part;
pub use audio_part::{AGENT_AUDIO_MSG, MIC_RESERVE, QUIET, SOUND_OFF_MSG};

/// Routes frames between window clients and the live phones' helper sessions.
pub struct Hub {
    listener: Option<UnixListener>,
    clients: HashMap<u64, Client>,
    /// Each open window's client and phone.
    windows: HashMap<u32, (u64, String)>,
    /// What `lantern status` reports for each open window.
    info: HashMap<u32, WindowInfo>,
    /// Window ids for `serial|pkg:user`; never reset, so ids are unique for the whole run.
    registry: Registry,
    /// The live phones' links, in the order they came up (the last is the default phone).
    links: Vec<Link>,
    /// The phone `lantern status` reports as paused (switched off in Lantern), from the run loop.
    paused: Option<String>,
    next_cid: u64,
    events_tx: mpsc::Sender<ClientEvent>,
    events: mpsc::Receiver<ClientEvent>,
    /// The phone's launcher apps as menu entries, if the daemon keeps them.
    catalog: Option<Catalog>,
    /// Where phone `clip`s go (the PC clipboard), if the daemon syncs it.
    clip_out: Option<ClipHandle>,
    /// Echo/secret/size suppression for the clipboard, one memory per live phone.
    clip: ClipFan,
    /// The user's settings (`clipboard_sync`), if the daemon has a settings file.
    settings: Option<watch::Receiver<Settings>>,
    /// `clipboard_sync` as of the last clipboard event, to reset `clip` when it turns on.
    clip_was_on: bool,
    /// `lantern connect|disconnect` commands not yet taken by the run loop.
    commands: Vec<Command>,
    /// The run loop's phones as of its last turn (`lantern status`, and the phone a
    /// `daemon{cmd}` without a serial is for).
    view: View,
    /// Where the device records are (`connected_at` for `lantern status`).
    state_dir: Option<PathBuf>,
    /// `$LANTERN_SERIAL`: the only phone lanternd serves; commands naming another are refused.
    configured: Option<String>,
    /// Where `locked`/`unlocked`/`unlock_result` go (the unlock prompt), if anywhere.
    lock_events: Option<mpsc::UnboundedSender<LockEvent>>,
    /// The unlock prompt has gone (its receiver closed): logged once, then events are dropped
    /// silently.
    prompt_gone: std::sync::atomic::AtomicBool,
    /// Windows that got `opened` (an `error` before it is a failed open).
    opened: HashSet<u32>,
    /// Opens the lock blocked, oldest first, one per app and phone (serial, pkg, user, for an
    /// agent, when): reopened after an unlock of that phone, his by the unlock prompt, an
    /// agent's by the run loop as an agent's (fix 4, N0).
    reopens: Vec<(String, String, u32, bool, Instant)>,
    /// The connect prompt runs: an open for a phone that isn't connected is offered to it.
    connect_prompt: bool,
    /// The prompt's notifications get through (`None`: assume they do). Offers are made only
    /// while they do.
    connect_health: Option<crate::connect::Health>,
    /// Opens refused with [`CONNECT_OFFERED`] not yet taken by the run loop: (serial, pkg, user).
    refused: Vec<(String, String, u32)>,
    /// Each phone's note from its last start's notification access step, reported in place of
    /// an `unavailable` `notif_state`'s msg.
    access_notes: HashMap<String, Option<String>>,
    /// The last session number handed out by [`Self::session_up`].
    sessions: u64,
    /// Where phone notifications go (the notifications task), if anywhere. Never waited on.
    notif_events: Option<mpsc::Sender<NotifEvent>>,
    /// Notification events dropped on a full channel in the current stretch (warned once).
    notif_dropped: u64,
    /// Session ends the full channel couldn't take, per phone the newest session number (an
    /// end closes that phone's notifications of every session up to it): handed over again
    /// before the next event, or as soon as the channel has room ([`Self::ended_room`]).
    ended: BTreeMap<String, u64>,
    /// The window that has the keyboard focus: set by its `focus`, cleared by its own `blur`
    /// or its release. A phone notification of its app (same phone and user) isn't shown.
    focused: Option<u32>,
    /// Clicks waiting for their window's `opened`, oldest first.
    clicks: Vec<WaitingClick>,
    /// Agent requests, their ids and what the agents read (apps, window sizes).
    agents: agents::AgentState,
    agent_limits: AgentLimits,
    /// Per phone, the window of the last frame lanternd forwarded or injected that moves the
    /// phone's focus (any `focus`, his or the agent's pointer down, a restore), and when.
    focused_on_phone: HashMap<String, (u32, Instant)>,
    /// When Sahaj last used each phone (agent actions pause for `user_pause` after it).
    user: UserActivity,
    /// The agents' action tasks (aborted when the hub drops).
    acts: JoinSet<()>,
    /// Window audio: the PC players and captures, and each window's decision (`ipc_audio.rs`).
    audio: audio_part::HubAudio,
}

impl Hub {
    /// A hub without a listener only drains helper frames (used by `run_loop`).
    pub fn new(listener: Option<UnixListener>) -> Self {
        let (events_tx, events) = mpsc::channel(256);
        Self {
            listener,
            clients: HashMap::new(),
            windows: HashMap::new(),
            info: HashMap::new(),
            registry: Registry::default(),
            links: Vec::new(),
            paused: None,
            next_cid: 0,
            events_tx,
            events,
            catalog: None,
            clip_out: None,
            clip: ClipFan::default(),
            settings: None,
            clip_was_on: true,
            commands: Vec::new(),
            view: View::default(),
            state_dir: None,
            configured: None,
            lock_events: None,
            prompt_gone: std::sync::atomic::AtomicBool::new(false),
            opened: HashSet::new(),
            reopens: Vec::new(),
            connect_prompt: false,
            connect_health: None,
            refused: Vec::new(),
            access_notes: HashMap::new(),
            sessions: 0,
            notif_events: None,
            notif_dropped: 0,
            ended: BTreeMap::new(),
            focused: None,
            clicks: Vec::new(),
            agents: agents::AgentState::default(),
            agent_limits: AgentLimits::default(),
            focused_on_phone: HashMap::new(),
            user: UserActivity::default(),
            acts: JoinSet::new(),
            audio: audio_part::HubAudio::new(),
        }
    }

    /// Phone notifications (`notif`, `notif_removed`, a session's end) go to `events` as
    /// [`NotifEvent`]s, handed over with `try_send`: a full channel drops one (counted), never
    /// blocks the hub.
    pub fn set_notif_events(&mut self, events: mpsc::Sender<NotifEvent>) {
        self.notif_events = Some(events);
    }

    /// Hands `event` to the notifications task without waiting. A full channel drops it: one
    /// warning per stretch, and the count when the stretch ends.
    fn notif_event(&mut self, event: NotifEvent) {
        self.flush_ended();
        let Some(events) = &self.notif_events else {
            return;
        };
        // A kept session end still waiting goes first: an event may not overtake it (the end
        // of a ready stretch would otherwise close what the next ready showed).
        let sent = if self.ended.is_empty() {
            events.try_send(event)
        } else {
            Err(TrySendError::Full(event))
        };
        match sent {
            Ok(()) => {
                if self.notif_dropped > 0 {
                    tracing::info!(
                        dropped = self.notif_dropped,
                        "notifications task caught up; phone notification events were dropped"
                    );
                    self.notif_dropped = 0;
                }
            }
            Err(TrySendError::Full(_)) => {
                if self.notif_dropped == 0 {
                    tracing::warn!(
                        "notifications task is behind; dropping phone notification events"
                    );
                }
                self.notif_dropped += 1;
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!("notifications task gone; phone notification event dropped");
            }
        }
    }

    /// Phone `serial`'s session `session` ended: the notifications task closes what it showed.
    /// Never dropped on a full channel: kept (newest per phone) until there is room.
    fn session_ended(&mut self, serial: &str, session: u64) {
        self.flush_ended();
        let full = match &self.notif_events {
            None => return,
            // Others still wait for room: this one waits with them.
            Some(_) if !self.ended.is_empty() => true,
            Some(events) => match events.try_send(NotifEvent::SessionEnded {
                serial: serial.to_owned(),
                session,
            }) {
                Ok(()) => false,
                Err(TrySendError::Full(_)) => true,
                Err(TrySendError::Closed(_)) => {
                    tracing::debug!(serial, "notifications task gone; session end dropped");
                    false
                }
            },
        };
        if full {
            self.keep_ended(serial, session);
        }
    }

    fn keep_ended(&mut self, serial: &str, session: u64) {
        let newest = self.ended.entry(serial.to_owned()).or_insert(session);
        *newest = (*newest).max(session);
        tracing::info!(
            serial,
            session,
            "notifications task is behind; this session's end is handed over when it has room"
        );
    }

    /// Hands kept session ends over while the channel takes them.
    fn flush_ended(&mut self) {
        let Some(events) = &self.notif_events else {
            self.ended.clear();
            return;
        };
        while let Some((serial, session)) = self.ended.pop_first() {
            let event = NotifEvent::SessionEnded {
                serial: serial.clone(),
                session,
            };
            match events.try_send(event) {
                Ok(()) => tracing::debug!(serial, session, "session end handed over late"),
                Err(TrySendError::Full(_)) => {
                    self.ended.insert(serial, session);
                    return;
                }
                Err(TrySendError::Closed(_)) => {
                    self.ended.clear();
                    return;
                }
            }
        }
    }

    /// While a session end waits for room: the notifications sender, for the run loop to
    /// `reserve` on (it holds no borrow of the hub). `None` when nothing waits.
    pub fn ended_room(&self) -> Option<mpsc::Sender<NotifEvent>> {
        if self.ended.is_empty() {
            return None;
        }
        // A closed channel never has room: nothing waits on it.
        self.notif_events
            .clone()
            .filter(|events| !events.is_closed())
    }

    /// The channel has room (`permit`, reserved on [`Self::ended_room`]): the oldest-named
    /// kept session end goes out, then any others that fit.
    pub fn deliver_ended(&mut self, permit: mpsc::Permit<'_, NotifEvent>) {
        if let Some((serial, session)) = self.ended.pop_first() {
            tracing::debug!(serial, session, "session end handed over late");
            permit.send(NotifEvent::SessionEnded { serial, session });
        }
        self.flush_ended();
    }

    /// Phone `serial`'s notification state for `lantern status`: `unavailable` with
    /// [`NOTIFS_OFF`] while the setting is off, else the helper's last `notif_state`. While it
    /// is `unavailable`, lanternd's access note (why access is missing) replaces its msg until
    /// the session's first `ready` (which clears the note); `ready` ignores the note. `None`
    /// without a live link or before the first `notif_state`.
    pub fn notifications(&self, serial: &str) -> Option<(CompanionState, Option<String>)> {
        let link = self.link(serial)?;
        let off = self
            .settings
            .as_ref()
            .is_some_and(|settings| !settings.borrow().notifications);
        if off {
            return Some((CompanionState::Unavailable, Some(NOTIFS_OFF.to_owned())));
        }
        let (state, msg) = link.notif.clone()?;
        match (state, self.access_note(serial)) {
            (CompanionState::Unavailable, Some(note)) => Some((state, Some(note.to_owned()))),
            _ => Some((state, msg)),
        }
    }

    /// Phone `serial`'s note from its last session start's notification access step
    /// (`None`: nothing in the way), set right after [`Self::session_up`].
    pub fn set_access_note(&mut self, serial: &str, note: Option<String>) {
        self.access_notes.insert(serial.to_owned(), note);
    }

    /// The note [`Self::set_access_note`] stored for `serial`.
    pub fn access_note(&self, serial: &str) -> Option<&str> {
        self.access_notes.get(serial)?.as_deref()
    }

    /// The connect prompt runs: an open naming a phone that isn't connected (but is plugged in
    /// or known) is answered with [`CONNECT_OFFERED`] and queued for [`Self::take_refused`],
    /// instead of the old [`NOT_CONNECTED`]/[`PAUSED`]; with `health`, only while it is healthy
    /// (otherwise nobody would see the offer, and the window, told it was offered, stays silent).
    pub fn set_connect_events(&mut self, health: Option<crate::connect::Health>) {
        self.connect_prompt = true;
        self.connect_health = health;
    }

    /// The opens refused with [`CONNECT_OFFERED`] since the last call, oldest first:
    /// (serial, pkg, user), for the prompt's `OpenRefused`.
    pub fn take_refused(&mut self) -> Vec<(String, String, u32)> {
        std::mem::take(&mut self.refused)
    }

    /// The helper's lock messages go to `events` as [`LockEvent`]s.
    pub fn set_lock_events(&mut self, events: mpsc::UnboundedSender<LockEvent>) {
        self.lock_events = Some(events);
    }

    /// Whether the unlock prompt can take lock events: it was started and no event has been
    /// refused since (Plan 8b: an agent's ask is never sent to a prompt that is gone).
    fn prompt_running(&self) -> bool {
        self.lock_events.is_some() && !self.prompt_gone.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether phone `serial`'s PIN lock is in the way (for [`super::control::View::locked`]);
    /// false for a phone with no live link.
    pub fn locked(&self, serial: &str) -> bool {
        self.link(serial).is_some_and(|link| link.locked)
    }

    fn link(&self, serial: &str) -> Option<&Link> {
        self.links.iter().find(|link| link.serial == serial)
    }

    fn link_mut(&mut self, serial: &str) -> Option<&mut Link> {
        self.links.iter_mut().find(|link| link.serial == serial)
    }

    /// The default phone: the link that came up last. An `open` without `phone` goes to it,
    /// and `lantern status` reports it at the top level.
    pub fn default_phone(&self) -> Option<&str> {
        self.links.last().map(|link| link.serial.as_str())
    }

    /// The live phones, in the order their links came up.
    pub fn live_serials(&self) -> Vec<String> {
        self.links.iter().map(|link| link.serial.clone()).collect()
    }

    /// The phone switched off in Lantern that `lantern status` reports as `paused` (when no
    /// phone is ready or starting), as the run loop sees it.
    pub fn set_paused(&mut self, serial: Option<String>) {
        self.paused = serial;
    }

    /// Phone `serial`'s session is up: its link (helper queue, helper SHA-256), a fresh
    /// catalogue sync window and clipboard memory. It becomes the default phone. A link
    /// already up for `serial` is taken down first. Returns the session's number (from 1,
    /// never reused in this run): phone notifications and their clicks carry it.
    pub fn session_up(
        &mut self,
        serial: &str,
        helper: mpsc::Sender<Frame>,
        helper_sha: &str,
    ) -> u64 {
        if self.link(serial).is_some() {
            tracing::warn!(
                serial,
                "session up again without going down; old link dropped"
            );
            self.session_down(serial);
        }
        self.links.push(Link {
            serial: serial.to_owned(),
            helper,
            sha: helper_sha.to_owned(),
            companion: None,
            locked: false,
            session: self.sessions + 1,
            notif: None,
        });
        self.sessions += 1;
        if let Some(catalog) = self.catalog.as_mut() {
            catalog.start_session(serial);
        }
        self.agents
            .apps
            .insert(serial.to_owned(), agents::Apps::default());
        self.clip.add(serial);
        tracing::debug!(
            serial,
            session = self.sessions,
            live = self.links.len(),
            "hub: session up"
        );
        // The prompt retries an owed delete here and drops its late-result marker.
        self.lock_event(LockEvent::Connected {
            serial: serial.to_owned(),
            session: self.sessions,
        });
        self.sessions
    }

    /// Phone `serial`'s session ended: its window clients are closed (they exit) and their ids
    /// released, its catalogue sync window and clipboard memory go, and a lock stretch ends.
    /// Its blocked opens wait for its next unlock. Every other phone's links, windows and
    /// state are left alone. Clients still waiting to send Open are kept.
    pub fn session_down(&mut self, serial: &str) {
        // Before the windows are released (which would answer them `window_closed`).
        self.agents_session_down(serial);
        // The display goes with the session: nothing stays held or focused on it.
        self.user.forget_phone(serial);
        self.focused_on_phone.remove(serial);
        let wins: Vec<(u32, u64)> = self
            .windows
            .iter()
            .filter(|(_, (_, s))| s == serial)
            .map(|(win, (cid, _))| (*win, *cid))
            .collect();
        for (win, cid) in wins {
            if let Some(client) = self.clients.remove(&cid) {
                client.finish();
            }
            self.release(win);
        }
        let Some(at) = self.links.iter().position(|link| link.serial == serial) else {
            return;
        };
        let link = self.links.remove(at);
        if let Some(catalog) = self.catalog.as_mut() {
            catalog.end_session(serial);
        }
        self.clip.remove(serial);
        self.drop_clicks(|c| c.serial == serial, "its session ended");
        // Its notifications on the desktop close, even if the channel is full right now.
        self.session_ended(serial, link.session);
        // The stretch ends with the session.
        if link.locked {
            self.lock_event(LockEvent::Unlocked {
                serial: serial.to_owned(),
            });
        }
        tracing::debug!(serial, live = self.links.len(), "hub: session down");
    }

    /// Hands `event` to the unlock prompt without waiting. The channel is unbounded (design
    /// A15, (f)), so none is lost to a full queue, and none carries a PIN. Most events are edges
    /// (a stretch's start, a session's start, a hand-off not sent, a forget), but `Unlocked` and
    /// `Result` go out once per helper frame: while the prompt is stalled the queue grows only
    /// as fast as the helper sends those frames. A prompt that has gone is logged once.
    fn lock_event(&self, event: LockEvent) {
        if let Some(events) = &self.lock_events {
            if let Err(error) = events.send(event) {
                use std::sync::atomic::Ordering;
                if !self.prompt_gone.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        %error,
                        "unlock prompt gone; lock events are dropped from now on"
                    );
                }
            }
        }
    }

    /// Asks the unlock prompt to forget phone `serial`'s saved PIN ([`LockEvent::Forget`]),
    /// without waiting (the owed delete also stays on record and is retried at that phone's
    /// next connection).
    pub fn forget_pin(&self, serial: &str) {
        self.lock_event(LockEvent::Forget {
            serial: serial.to_owned(),
        });
    }

    /// Phone `serial`'s stretch ended in an unlock: the opens it blocked on that phone within
    /// [`REOPEN_WITHIN`] are reopened: his go to the prompt ([`LockEvent::Reopen`]), an
    /// agent's to the run loop, which spawns it as an agent's ([`Self::take_agent_opens`]).
    fn unlocked(&mut self, serial: &str) {
        if let Some(link) = self.link_mut(serial) {
            link.locked = false;
        }
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reopens)
            .into_iter()
            .filter(|(.., at)| at.elapsed() < REOPEN_WITHIN)
            .partition(|(s, ..)| s == serial);
        self.reopens = others;
        let mut reopens: Vec<(String, u32)> = Vec::new();
        for (serial, pkg, user, for_agent, _) in mine {
            if for_agent {
                tracing::info!(
                    serial,
                    pkg,
                    user,
                    "reopening an agent's app after the unlock"
                );
                self.agents.reopens.push((serial, pkg, user));
            } else {
                reopens.push((pkg, user));
            }
        }
        if !reopens.is_empty() {
            self.lock_event(LockEvent::Reopen {
                serial: serial.to_owned(),
                apps: reopens,
            });
        }
    }

    /// Remembers `pkg`/`user` on phone `serial` for a reopen after its unlock (once per app;
    /// stale ones go). `for_agent`: the blocked window was an agent's open; when he and an
    /// agent both opened the app while locked, his open wins (it reopens as his window).
    fn blocked_open(&mut self, serial: &str, pkg: String, user: u32, for_agent: bool) {
        let mut for_agent = for_agent;
        self.reopens.retain(|(s, p, u, agent, at)| {
            let same = s == serial && *p == pkg && *u == user;
            if same && at.elapsed() < REOPEN_WITHIN {
                for_agent &= *agent;
            }
            at.elapsed() < REOPEN_WITHIN && !same
        });
        self.reopens
            .push((serial.to_owned(), pkg, user, for_agent, Instant::now()));
    }

    /// Sends `pin` to phone `serial`'s helper as one `unlock` frame on stream 0, only while
    /// that phone's live session is `session` (the one the PIN was asked in, design A16) and its
    /// lock stretch is open. `Ok(false)`: not sent (no link, another session, no stretch, or its
    /// helper queue already closed); the PIN is wiped either way. Every path
    /// that does not send (`Ok(false)` and `Err`) also tells the prompt
    /// [`LockEvent::NotSent`], so a saved PIN that never left lanternd is kept. Neither the
    /// frame nor the PIN is logged.
    pub async fn send_unlock(
        &mut self,
        serial: &str,
        session: u64,
        handoff: u64,
        pin: Pin,
    ) -> Result<bool, HelperWedged> {
        // Design A16: only the session the PIN was asked for. The check and the queueing below
        // happen in this one `&mut self` call, and the helper sender is that session's own, so
        // a new session can never receive it.
        let Some(helper) = self
            .link(serial)
            .filter(|link| link.locked && link.session == session)
            .map(|link| link.helper.clone())
        else {
            drop(pin);
            self.not_sent(serial, session, handoff);
            return Ok(false);
        };
        // A stopped agent action's releases go before the unlock (I-B). A helper that does
        // not take them is wedged: the PIN is not sent.
        if let Err(wedged) = self.flush_owed(serial).await {
            drop(pin);
            self.not_sent(serial, session, handoff);
            return Err(wedged);
        }
        let frame = control(0, Control::Unlock { pin: pin.secret() });
        drop(pin);
        // As `to_helper`, except that a closed queue counts as not sent (the session is
        // ending; `to_helper` reports it as sent).
        let sent = match helper.try_send(frame) {
            Ok(()) => Ok(true),
            Err(TrySendError::Closed(_)) => Ok(false),
            Err(TrySendError::Full(frame)) => {
                match timeout(HELPER_SEND_TIMEOUT, helper.send(frame)).await {
                    Ok(Ok(())) => Ok(true),
                    Ok(Err(_)) => Ok(false),
                    Err(_) => Err(HelperWedged {
                        serial: serial.to_owned(),
                    }),
                }
            }
        };
        match sent {
            Ok(true) => tracing::info!(serial, "unlock sent to the helper"),
            _ => {
                tracing::info!(
                    serial,
                    "unlock not sent: the helper queue is closed or full"
                );
                self.not_sent(serial, session, handoff);
            }
        }
        sent
    }

    /// Tells the prompt that the PIN handed for phone `serial` (session `session`, the prompt's
    /// hand-off number `handoff`, echoed unchanged: design A18) was not sent.
    fn not_sent(&self, serial: &str, session: u64, handoff: u64) {
        self.lock_event(LockEvent::NotSent {
            serial: serial.to_owned(),
            session,
            handoff,
        });
    }

    /// The `lantern connect|disconnect` commands received since the last call, oldest first,
    /// each resolved to its phone.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    /// The run loop's phones, for `lantern status` and for resolving `daemon{cmd}`.
    pub fn set_view(&mut self, view: &View) {
        if self.view != *view {
            self.view = view.clone();
        }
    }

    /// The device records `lantern status` reads `connected_at` from.
    pub fn set_state_dir(&mut self, state_dir: Option<PathBuf>) {
        self.state_dir = state_dir;
    }

    /// `$LANTERN_SERIAL`, so a command naming another phone is refused with that reason.
    pub fn set_configured(&mut self, configured: Option<String>) {
        self.configured = configured;
    }

    /// The menu name of `pkg` for `user` (from any phone's entry), else `pkg`.
    pub fn app_name(&self, pkg: &str, user: u32) -> String {
        match &self.catalog {
            Some(catalog) => super::catalog::app_name(catalog.dirs(), pkg, user),
            None => pkg.to_owned(),
        }
    }

    /// The command `daemon{cmd, serial}` asks for. Without a serial it is for the only plugged-in
    /// phone; `Err` is the reply when there is none or several. A named serial must be a phone
    /// the view lists (plugged in or known): a typo must not create a device record. Under
    /// `$LANTERN_SERIAL` any other serial is refused, saying why.
    fn daemon_command(&self, cmd: DaemonCmd, serial: Option<String>) -> Result<Command, String> {
        let serial = match serial {
            Some(serial) if self.configured.as_ref().is_some_and(|c| *c != serial) => {
                let only = self.configured.as_deref().unwrap_or_default();
                return Err(format!(
                    "phone {serial} is not served: lanternd serves only {only} because \
                     LANTERN_SERIAL={only} is set"
                ));
            }
            Some(serial) if self.view.phone(&serial).is_none() => {
                let known: Vec<String> = self
                    .view
                    .phones
                    .iter()
                    .map(|p| format!("{} ({})", p.display_name(), p.serial))
                    .collect();
                return Err(if known.is_empty() {
                    format!("no phone {serial} is plugged in or known; no phone is known")
                } else {
                    format!(
                        "no phone {serial} is plugged in or known; known phones: {}",
                        known.join(", ")
                    )
                });
            }
            Some(serial) => serial,
            None => {
                let plugged: Vec<_> = self.view.phones.iter().filter(|p| p.plugged).collect();
                match plugged.as_slice() {
                    [] => return Err("no phone is plugged in".to_owned()),
                    [one] => one.serial.clone(),
                    several => {
                        let list: Vec<String> = several
                            .iter()
                            .map(|p| format!("{} ({})", p.display_name(), p.serial))
                            .collect();
                        let verb = match cmd {
                            DaemonCmd::Connect => "connect",
                            DaemonCmd::Disconnect => "disconnect",
                        };
                        return Err(format!(
                            "several phones are plugged in: {}; name one: lantern {verb} <serial>",
                            list.join(", ")
                        ));
                    }
                }
            }
        };
        Ok(match cmd {
            DaemonCmd::Connect => Command::Connect { serial, open: None },
            DaemonCmd::Disconnect => Command::Disconnect { serial },
        })
    }

    /// Follows the user's settings: while `clipboard_sync` is false nothing crosses either way.
    pub fn set_settings(&mut self, settings: watch::Receiver<Settings>) {
        self.clip_was_on = settings.borrow().clipboard_sync;
        self.settings = Some(settings);
        self.audio_settings_start();
    }

    /// Whether clipboard sync is on now. Turning it back on resets [`ClipFan`]: what it
    /// remembered may be stale after changes it never saw. (Checked at each clipboard event,
    /// which is equivalent: nothing reads `clip` in between.)
    fn clip_on(&mut self) -> bool {
        let on = self
            .settings
            .as_ref()
            .is_none_or(|settings| settings.borrow().clipboard_sync);
        if on && !self.clip_was_on {
            tracing::debug!("clipboard sync back on");
            self.clip.reset();
        }
        self.clip_was_on = on;
        on
    }

    /// Phone `clip`s are put on the PC clipboard through `handle`.
    pub fn set_clipboard(&mut self, handle: ClipHandle) {
        self.clip_out = Some(handle);
    }

    /// The PC selection changed: its text goes to each live phone [`ClipFan::pc_changed`]
    /// names, as `clip{text}` on stream 0, after the agent releases owed to that phone. Every
    /// send is tried at once; helpers whose queue is full then share one [`HELPER_SEND_TIMEOUT`]
    /// wait. Each one still full (or whose owed releases could not be sent) is returned, and
    /// only its session should end.
    pub async fn on_pc_clip(&mut self, offer: PcOffer) -> Vec<HelperWedged> {
        if !self.clip_on() {
            let len = offer.text.as_ref().map_or(0, String::len);
            tracing::debug!("clipboard sync off; {len} chars not synced");
            return Vec::new();
        }
        let sends = self.clip.pc_changed(&offer);
        if sends.is_empty() {
            tracing::debug!(
                secret = offer.secret,
                len = offer.text.as_ref().map(String::len),
                "PC clipboard change not sent"
            );
            return Vec::new();
        }
        let mut full = Vec::new();
        let mut wedged = Vec::new();
        for (serial, text) in sends {
            // Releases owed to that phone go before its clip too (S2).
            if let Err(w) = self.flush_owed(&serial).await {
                wedged.push(w);
                continue;
            }
            let Some(link) = self.link(&serial) else {
                continue;
            };
            tracing::debug!(serial, len = text.len(), "PC clipboard sent to the phone");
            match link.helper.try_send(control(0, Control::Clip { text })) {
                Ok(()) | Err(TrySendError::Closed(_)) => {}
                Err(TrySendError::Full(frame)) => full.push((serial, link.helper.clone(), frame)),
            }
        }
        if full.is_empty() {
            return wedged;
        }
        let deadline = Instant::now() + HELPER_SEND_TIMEOUT;
        let still_full = join_all(full.into_iter().map(|(serial, helper, frame)| async move {
            match tokio::time::timeout_at(deadline, helper.send(frame)).await {
                Ok(_) => None,
                Err(_) => Some(HelperWedged { serial }),
            }
        }))
        .await;
        wedged.extend(still_full.into_iter().flatten());
        wedged
    }

    /// A `clip` from phone `serial`: onto the PC clipboard (the other phones get it when its
    /// selection comes back through [`Self::on_pc_clip`]; `serial` never does).
    fn on_phone_clip(&mut self, serial: &str, text: String) {
        let len = text.len();
        if !self.clip_on() {
            tracing::debug!("clipboard sync off; {len} chars not synced");
            return;
        }
        if text.is_empty() || len > MAX_CLIP {
            tracing::warn!(len, "phone clip empty or over MAX_CLIP; ignored");
            return;
        }
        let Some(out) = &self.clip_out else {
            tracing::debug!(len, "phone clip ignored: no PC clipboard");
            return;
        };
        tracing::debug!(serial, len, "phone clipboard put on the PC");
        out.set(self.clip.from_phone(serial, text));
    }

    /// A `notif` from phone `serial`'s helper: checked, listed for agents (Plan 8b, while the
    /// `notifications` setting is on, also the focused app's), held back while its app's window
    /// on that phone has the focus, else handed to the notifications task with the phone's
    /// name, the app's name and its menu entry on that phone. Only key, package, user and sizes
    /// are logged; an invalid one is dropped and the session goes on.
    #[allow(clippy::too_many_arguments)]
    fn on_notif(
        &mut self,
        serial: &str,
        key: String,
        pkg: String,
        user: u32,
        title: NotifText,
        text: NotifText,
        when: u64,
        silent: bool,
    ) {
        let (title_len, text_len) = (title.len(), text.len());
        let why = if !valid_notif_key(&key) {
            Some("invalid key")
        } else if !valid_pkg(&pkg) {
            Some("invalid package")
        } else if !limits::USER.contains(&user) {
            Some("user out of range")
        } else if title_len > MAX_NOTIF_TITLE {
            Some("title too long")
        } else if text_len > MAX_NOTIF_TEXT {
            Some("text too long")
        } else {
            None
        };
        if let Some(why) = why {
            tracing::debug!(
                serial,
                key_len = key.len(),
                pkg_len = pkg.len(),
                pkg = if valid_pkg(&pkg) { pkg.as_str() } else { "?" },
                user,
                title_len,
                text_len,
                why,
                "phone notification dropped"
            );
            return;
        }
        if self.link(serial).is_some() && self.notifs_on() {
            self.agents_list_notif(serial, &key, &pkg, user, title.clone(), text.clone(), when);
        }
        if self.focused_on(serial, &pkg, user) {
            tracing::debug!(
                serial,
                key,
                pkg,
                user,
                "phone notification of the focused window; not shown"
            );
            return;
        }
        let Some(session) = self.link(serial).map(|link| link.session) else {
            return;
        };
        tracing::debug!(
            serial,
            key,
            pkg,
            user,
            title_len,
            text_len,
            silent,
            "phone notification"
        );
        let phone = self
            .view
            .phone(serial)
            .map_or_else(|| serial.to_owned(), |p| p.display_name().to_owned());
        let app = self.app_name(&pkg, user);
        let desktop_entry = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.app_id_for(serial, &pkg, user));
        self.notif_event(NotifEvent::Show(Box::new(Shown {
            serial: serial.to_owned(),
            session,
            key,
            pkg,
            user,
            title,
            text,
            silent,
            phone,
            app,
            desktop_entry,
        })));
    }

    /// A click on a phone notification, from the notifications task. It acts only on the phone
    /// the notification came from, and only while that phone's link still has the session
    /// number it was shown under. Its app's window there (if open) gets the focus with the
    /// click's activation token and the helper `notif_open{key, win}`; otherwise the click
    /// waits up to [`CLICK_WAIT`] for that window's `opened` ([`ClickOutcome::Open`]: the
    /// caller opens it). Nothing here connects a phone or changes a per-phone choice. The token
    /// is never logged.
    pub async fn notif_click(&mut self, click: NotifClick) -> Result<ClickOutcome, HelperWedged> {
        self.prune_clicks();
        let NotifClick {
            serial,
            session,
            key,
            pkg,
            user,
            token,
        } = click;
        let helper = self
            .link(&serial)
            .filter(|link| link.session == session)
            .map(|link| link.helper.clone());
        let Some(helper) = helper.filter(|_| valid_notif_key(&key)) else {
            // The caller logs the drop.
            tracing::debug!(
                serial,
                session,
                pkg,
                user,
                "phone notification click dropped: {CLICK_SESSION_GONE}"
            );
            return Ok(ClickOutcome::Dropped(CLICK_SESSION_GONE));
        };
        let win = self
            .info
            .values()
            .find(|w| w.phone.as_deref() == Some(serial.as_str()) && w.pkg == pkg && w.user == user)
            .map(|w| w.id);
        if let Some(win) = win {
            // Its window gets the focus (and with it the activation token) whether or not it
            // has opened yet.
            if let Some(&(owner, _)) = self.windows.get(&win) {
                self.send_to_client(
                    owner,
                    control(
                        win,
                        Control::Focus {
                            activation_token: token.clone(),
                        },
                    ),
                )
                .await?;
            }
        }
        let outcome = match win.filter(|win| self.windows.contains_key(win)) {
            Some(win) if self.opened.contains(&win) => {
                tracing::info!(
                    serial,
                    session,
                    key,
                    pkg,
                    user,
                    win,
                    "phone notification click: notif_open"
                );
                // A stopped agent action's releases go first (I-B).
                self.flush_owed(&serial).await?;
                to_helper(
                    &serial,
                    &helper,
                    control(0, Control::NotifOpen { key, win }),
                )
                .await?;
                return Ok(ClickOutcome::Sent { win });
            }
            Some(_) => ClickOutcome::Waiting,
            None => ClickOutcome::Open,
        };
        tracing::info!(
            serial,
            session,
            key,
            pkg,
            user,
            open = outcome == ClickOutcome::Open,
            "phone notification click: waiting for its window"
        );
        self.clicks.push(WaitingClick {
            serial,
            session,
            key,
            pkg,
            user,
            since: Instant::now(),
        });
        Ok(outcome)
    }

    /// Forgets waiting clicks older than [`CLICK_WAIT`].
    fn prune_clicks(&mut self) {
        self.drop_clicks(
            |c| c.since.elapsed() >= CLICK_WAIT,
            "its window did not open in time",
        );
    }

    /// Forgets the waiting clicks `which` selects, one info line each.
    fn drop_clicks(&mut self, which: impl Fn(&WaitingClick) -> bool, why: &str) {
        self.clicks.retain(|c| {
            let drop = which(c);
            if drop {
                tracing::info!(
                    serial = c.serial,
                    session = c.session,
                    pkg = c.pkg,
                    user = c.user,
                    "phone notification click dropped: {why}"
                );
            }
            !drop
        });
    }

    /// Window `win` on phone `serial` got `opened`: the clicks waiting for its app on that
    /// phone get `notif_open` now, if that phone's link still has their session number.
    async fn opened_clicks(&mut self, serial: &str, win: u32) -> Result<(), HelperWedged> {
        self.prune_clicks();
        let Some((pkg, user)) = self.info.get(&win).map(|w| (w.pkg.clone(), w.user)) else {
            return Ok(());
        };
        let Some((session, helper)) = self
            .link(serial)
            .map(|link| (link.session, link.helper.clone()))
        else {
            return Ok(());
        };
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.clicks)
            .into_iter()
            .partition(|c| c.serial == serial && c.pkg == pkg && c.user == user);
        self.clicks = rest;
        for c in mine {
            if c.session != session {
                tracing::info!(
                    serial,
                    pkg,
                    user,
                    "phone notification click dropped: {CLICK_SESSION_GONE}"
                );
                continue;
            }
            tracing::info!(
                serial,
                session,
                key = c.key,
                pkg,
                user,
                win,
                "phone notification click: notif_open"
            );
            self.flush_owed(serial).await?;
            to_helper(
                serial,
                &helper,
                control(0, Control::NotifOpen { key: c.key, win }),
            )
            .await?;
        }
        Ok(())
    }

    /// Whether the focused window is `pkg` for `user` on phone `serial`.
    fn focused_on(&self, serial: &str, pkg: &str, user: u32) -> bool {
        self.focused
            .and_then(|win| self.info.get(&win))
            .is_some_and(|w| w.phone.as_deref() == Some(serial) && w.pkg == pkg && w.user == user)
    }

    /// Keeps `catalog` in step with the helper's catalogue messages.
    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = Some(catalog);
    }

    /// `app`/`apps_end`/`app_removed` from phone `serial`'s helper. Catalogue file writes are
    /// small and synchronous; kbuildsycoca6 runs off this loop.
    fn on_catalogue(&mut self, serial: &str, c: Control) {
        let Some(catalog) = self.catalog.as_mut() else {
            return;
        };
        match c {
            Control::App {
                pkg,
                user,
                label,
                work,
                icon,
            } => {
                let entry = AppEntry::from_message(pkg, user, label, work, &icon);
                if let Err(error) = catalog.upsert(serial, &entry) {
                    tracing::warn!(
                        serial,
                        pkg = entry.pkg,
                        user,
                        error = format!("{error:#}"),
                        "catalogue entry not written"
                    );
                }
            }
            Control::AppRemoved { pkg, user } => {
                if let Err(error) = catalog.remove(serial, &pkg, user) {
                    tracing::warn!(
                        serial,
                        pkg,
                        user,
                        error = format!("{error:#}"),
                        "catalogue removal failed"
                    );
                }
            }
            // `end_sync` also opens the next window (a companion relink, a profile change).
            Control::AppsEnd { count } => match catalog.end_sync(serial, count) {
                Ok(removed) => tracing::info!(serial, count, removed, "catalogue synced"),
                Err(error) => {
                    tracing::warn!(
                        serial,
                        error = format!("{error:#}"),
                        "catalogue prune failed"
                    )
                }
            },
            _ => {}
        }
    }

    /// The top level of `lantern status` when no phone is ready: the first phone in view order
    /// whose start is in flight as `starting`, else the paused phone, else `idle`.
    fn not_ready(&self) -> (SessionState, Option<String>) {
        if let Some(phone) = self
            .view
            .phones
            .iter()
            .find(|p| p.state == PhoneState::Starting)
        {
            (SessionState::Starting, Some(phone.serial.clone()))
        } else if let Some(serial) = &self.paused {
            (SessionState::Paused, Some(serial.clone()))
        } else {
            (SessionState::Idle, None)
        }
    }

    /// The `lantern status` answer. The top level is the default phone as `ready` with its
    /// helper SHA-256 and companion, else [`Self::not_ready`]; then every open window by id,
    /// with its phone, and every phone in the view.
    pub fn status(&self) -> StatusReport {
        let mut windows: Vec<WindowInfo> = self
            .info
            .values()
            .cloned()
            .map(|mut info| {
                info.audio = self.audio_status(info.id);
                info
            })
            .collect();
        windows.sort_by_key(|w| w.id);
        let (state, serial, helper, companion) = match self.links.last() {
            Some(link) => (
                SessionState::Ready,
                Some(link.serial.clone()),
                Some(link.sha.clone()),
                link.companion.as_ref().map(|(companion, _)| *companion),
            ),
            None => {
                let (state, serial) = self.not_ready();
                (state, serial, None, None)
            }
        };
        let phones = self
            .view
            .phones
            .iter()
            .map(|phone| {
                let connected_at = self
                    .state_dir
                    .as_deref()
                    .and_then(|dir| super::companion::read_record(dir, &phone.serial))
                    .and_then(|record| record.connected_at);
                let mut report = phone.report(connected_at);
                report.notifications = self
                    .notifications(&phone.serial)
                    .map(|(state, msg)| NotifStatus { state, msg });
                report
            })
            .collect();
        StatusReport {
            state,
            serial,
            helper,
            windows,
            companion,
            phones,
        }
    }

    /// Phone `serial`'s last `companion` state with its `msg` (e.g. "keyboard off in Lantern
    /// settings"), if its live helper sent one.
    pub fn companion(&self, serial: &str) -> Option<(CompanionState, Option<String>)> {
        self.link(serial).and_then(|link| link.companion.clone())
    }

    /// Forgets window `win` (registry and status); agents waiting on it are answered.
    fn release(&mut self, win: u32) {
        self.agents_release(win);
        // Nothing he held pressed in it keeps its phone busy (F1).
        self.user.forget_window(win);
        if self.focused == Some(win) {
            self.focused = None;
            self.agents_focus_changed();
        }
        // Its player and capture end with it (A5).
        self.audio_release(win);
        self.opened.remove(&win);
        self.windows.remove(&win);
        self.info.remove(&win);
        self.registry.release(win);
    }

    /// The listener's socket path, if any.
    pub fn socket_path(&self) -> Option<PathBuf> {
        let addr = self.listener.as_ref()?.local_addr().ok()?;
        addr.as_pathname().map(Path::to_path_buf)
    }

    /// Accepts clients until one of them has something to say. Cancel-safe.
    pub async fn next_event(&mut self) -> ClientEvent {
        loop {
            let accepted = tokio::select! {
                event = self.events.recv() => return event.expect("hub holds a sender"),
                accepted = async { self.listener.as_ref().expect("guarded").accept().await },
                    if self.listener.is_some() => accepted,
            };
            match accepted {
                Ok((stream, _)) => self.add_client(stream),
                Err(error) => {
                    tracing::warn!(%error, "accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    fn add_client(&mut self, stream: UnixStream) {
        self.next_cid += 1;
        let cid = self.next_cid;
        // Whose process this is: a window of an agent's spawn is told apart by it.
        let pid = stream
            .peer_cred()
            .ok()
            .and_then(|cred| cred.pid())
            .and_then(|pid| u32::try_from(pid).ok());
        let (mut rd, mut wr) = stream.into_split();
        let (out, mut queue) = mpsc::channel::<Frame>(CLIENT_QUEUE);
        let events = self.events_tx.clone();
        let reader = tokio::spawn(async move {
            let mut first = true;
            loop {
                let read = read_frame_async(&mut rd);
                let read = if first {
                    first = false;
                    match timeout(OPEN_TIMEOUT, read).await {
                        Ok(read) => read,
                        Err(_) => {
                            tracing::warn!(cid, "client sent no open in time; closing it");
                            break;
                        }
                    }
                } else {
                    read.await
                };
                match read {
                    Ok(Some(frame)) => {
                        if events.send(ClientEvent::Frame(cid, frame)).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::debug!(cid, %error, "client read failed");
                        break;
                    }
                }
            }
            let _ = events.send(ClientEvent::Gone(cid)).await;
        });
        let writer = tokio::spawn(async move {
            while let Some(frame) = queue.recv().await {
                match timeout(CLIENT_WRITE_TIMEOUT, write_frame_async(&mut wr, &frame)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::debug!(cid, %error, "client write failed");
                        break;
                    }
                    Err(_) => {
                        tracing::warn!(cid, "client write timed out");
                        break;
                    }
                }
            }
            // Dropping the write half shuts it down: the client reads EOF.
        });
        tracing::debug!(cid, "client connected");
        self.clients.insert(
            cid,
            Client {
                out,
                kind: ClientKind::Pending,
                pid,
                reader: reader.abort_handle(),
                writer: writer.abort_handle(),
            },
        );
    }

    /// Sends `frame` to `cid` and closes it after the flush.
    fn reply_and_finish(&mut self, cid: u64, frame: Frame) {
        if let Some(client) = self.clients.remove(&cid) {
            let _ = client.out.try_send(frame);
            client.finish();
        }
    }

    /// The phone window `win` is on and that phone's helper queue (if its link is up).
    fn window_helper(&self, win: u32) -> Option<(String, mpsc::Sender<Frame>)> {
        let (_, serial) = self.windows.get(&win)?;
        let link = self.link(serial)?;
        Some((serial.clone(), link.helper.clone()))
    }

    /// Drops a client now. A window it owned is closed on its phone (close = quit) and
    /// released.
    async fn drop_client(&mut self, cid: u64) -> Result<(), HelperWedged> {
        if self.clients.get(&cid).map(|c| c.kind) == Some(ClientKind::Agent) {
            self.drop_agent(cid);
            return Ok(());
        }
        let Some(client) = self.clients.remove(&cid) else {
            return Ok(());
        };
        let win = match client.kind {
            ClientKind::Window(win) => Some(win),
            _ => None,
        };
        client.kill();
        if let Some(win) = win {
            let helper = self.window_helper(win);
            self.release(win);
            tracing::info!(cid, win, "window client gone; closing window");
            if let Some((serial, helper)) = helper {
                self.flush_owed(&serial).await?;
                return to_helper(&serial, &helper, control(win, Control::Close)).await;
            }
        }
        Ok(())
    }

    /// Handles one client event. A window's frames go only to its own phone's helper.
    pub async fn on_client(&mut self, event: ClientEvent) -> Result<(), HelperWedged> {
        let (cid, frame) = match event {
            ClientEvent::Gone(cid) => return self.drop_client(cid).await,
            ClientEvent::Frame(cid, frame) => (cid, frame),
            ClientEvent::AgentDone { rid, outcome } => {
                self.agents_done(rid, outcome);
                return Ok(());
            }
        };
        let Some(client) = self.clients.get(&cid) else {
            return Ok(());
        };
        let win = match client.kind {
            ClientKind::Pending => return self.on_open(cid, frame).await,
            ClientKind::Agent => return self.on_agent(cid, frame).await,
            ClientKind::Window(win) => win,
        };
        let (stream, kind) = (frame.stream, frame.kind);
        let mut moves_focus = false;
        if kind == Kind::Control {
            match Control::decode(&frame.payload) {
                // The answer to an agent's screenshot: host-only, never forwarded, and never a
                // protocol error (a stray one is dropped). Never formatted: it holds pixels.
                Ok(Control::ShotResult {
                    id,
                    w,
                    h,
                    scale,
                    png,
                    error,
                    code,
                }) => {
                    let failed = (error.is_some() || code.is_some()).then_some((error, code));
                    self.agents_shot_result(cid, win, stream, id, (w, h, scale), png, failed);
                    return Ok(());
                }
                // Tree reads and agents' typing go between lanternd and helpers only.
                Ok(
                    Control::UiTree { .. }
                    | Control::UiTreeResult { .. }
                    | Control::UiType { .. }
                    | Control::UiTypeResult { .. },
                ) => {
                    tracing::debug!(
                        cid,
                        win,
                        stream,
                        t = control_type(&frame.payload),
                        len = frame.payload.len(),
                        "tree frame from a window; dropped"
                    );
                    return Ok(());
                }
                // The focus rule: `focus` (forwarded below) marks this window focused; `blur`
                // is host-only and ends here. Only this window's own blur clears it: another
                // window's `focus` may have arrived before this late blur.
                Ok(Control::Blur) if stream == win => {
                    // An agent window's map-time leave: the PC focus went back to his window,
                    // and so does the phone's (fix 4, group B).
                    if self.agents_hand_back(win).await? {
                        return Ok(());
                    }
                    if self.focused == Some(win) {
                        self.focused = None;
                        self.agents_focus_changed();
                    }
                    tracing::debug!(cid, win, "window lost the focus");
                    return Ok(());
                }
                Ok(Control::Focus { .. }) if stream == win => {
                    self.agents_focus_from(win);
                    self.focused = Some(win);
                    self.agents_focus_changed();
                    moves_focus = true;
                }
                _ => {}
            }
        }
        // S1/D1: his key, `ime` or scroll on this window, when it has the PC focus, while the
        // phone's focus is on another window (an agent action moved it and was stopped, or its
        // restore dropped): `focus` for this window goes first.
        let mut refocus = false;
        if stream == win {
            let serial = self.windows.get(&win).map(|(_, s)| s.clone());
            if let Some(serial) = serial {
                let event = (kind == Kind::Input)
                    .then(|| InputEvent::decode(&frame.payload).ok())
                    .flatten();
                // His input: the phone is in use. Every running agent action on it stops (its
                // pointer cancelled) before his frame is forwarded, in this same call.
                if counts_as_his_input(&frame) {
                    // He works in this window: a hand-back armed on it is over.
                    self.agents.handback.remove(&win);
                    self.user.mark(&serial, Instant::now());
                    if let Some(event) = &event {
                        self.user.track(&serial, win, event);
                    }
                    self.agents_his_input(&serial);
                    let typing = match &event {
                        Some(InputEvent::Key { .. } | InputEvent::Scroll { .. }) => true,
                        Some(InputEvent::Pointer { .. }) => false,
                        None => kind == Kind::Control,
                    };
                    // Only the window with the PC focus can type: a hover scroll over another
                    // window (the wheel goes to the window under the cursor) moves no focus.
                    refocus = typing
                        && self.focused == Some(win)
                        && self.phone_focus(&serial).is_some_and(|on| on != win);
                }
                let down = matches!(
                    event,
                    Some(InputEvent::Pointer {
                        action: lantern_proto::PointerAction::Down,
                        ..
                    })
                );
                if moves_focus || down || refocus {
                    self.focused_on_phone.insert(serial, (win, Instant::now()));
                }
            }
        }
        match (stream == win)
            .then(|| client_frame_for_helper(frame))
            .flatten()
        {
            Some(frame) => match self.window_helper(win) {
                Some((serial, helper)) => {
                    // A stopped action's releases go before his frame (I-B), then the focus
                    // for his window (S1), all on the same path.
                    self.flush_owed(&serial).await?;
                    if refocus {
                        tracing::debug!(win, "his input: phone focus back to his window");
                        let focus = Control::Focus {
                            activation_token: None,
                        };
                        to_helper(&serial, &helper, control(win, focus)).await?;
                    }
                    to_helper(&serial, &helper, frame).await
                }
                None => Ok(()),
            },
            None => {
                tracing::warn!(
                    cid,
                    win,
                    stream,
                    ?kind,
                    "client protocol error; dropping it"
                );
                self.drop_client(cid).await
            }
        }
    }

    async fn on_open(&mut self, cid: u64, frame: Frame) -> Result<(), HelperWedged> {
        let open = (frame.kind == Kind::Control && frame.stream == 0)
            .then(|| Control::decode(&frame.payload).ok())
            .flatten();
        if matches!(open, Some(Control::Status)) {
            tracing::debug!(cid, "status request");
            let report = Control::StatusReport(self.status());
            self.reply_and_finish(cid, control(0, report));
            return Ok(());
        }
        if matches!(open, Some(Control::Agent)) {
            self.agent_hello(cid);
            return Ok(());
        }
        if let Some(Control::Daemon { cmd, serial }) = open {
            let reply = match self.daemon_command(cmd, serial) {
                Ok(command) => {
                    tracing::info!(cid, ?command, "daemon command");
                    // The reply is the state before the command applies.
                    let report = Control::StatusReport(self.status());
                    self.commands.push(command);
                    report
                }
                Err(msg) => {
                    tracing::info!(cid, ?cmd, msg, "daemon command refused");
                    Control::error(msg)
                }
            };
            self.reply_and_finish(cid, control(0, reply));
            return Ok(());
        }
        let Some(Control::Open {
            pkg,
            user,
            w,
            h,
            dpi,
            activation_token,
            phone,
            // A window's own wants are ignored: lanternd decides the open's audio.
            sound: _,
            mic: _,
        }) = open
        else {
            tracing::warn!(cid, "first client frame was not open on stream 0");
            let msg = "first frame must be open on stream 0".to_owned();
            self.reply_and_finish(cid, control(0, Control::error(msg)));
            return Ok(());
        };
        if !limits::USER.contains(&user) || !limits::geometry_ok(w, h, dpi) {
            tracing::warn!(cid, pkg, user, w, h, dpi, "open out of range; rejecting it");
            let msg = format!(
                "open out of range: user={user} (0..={}), w={w} h={h} (1..={}), dpi={dpi} (1..={})",
                limits::USER.end(),
                limits::SIZE.end(),
                limits::DPI.end()
            );
            self.reply_and_finish(cid, control(0, Control::error(msg)));
            return Ok(());
        }
        // The window chose a live phone: it goes there whatever the catalogue says.
        let (serial, chosen) = match phone {
            Some(serial) if self.link(&serial).is_some() => (serial, true),
            Some(serial) => {
                let msg = self.refuse_for_phone(cid, serial, pkg, user);
                self.reply_and_finish(cid, control(0, Control::error(msg)));
                return Ok(());
            }
            None => match self.default_phone() {
                Some(serial) => (serial.to_owned(), false),
                None => {
                    let msg = match self.not_ready().0 {
                        SessionState::Paused => PAUSED,
                        _ => NOT_CONNECTED,
                    };
                    self.reply_and_finish(cid, control(0, Control::error(msg)));
                    return Ok(());
                }
            },
        };
        if !chosen && self.not_on_this_phone(&serial, &pkg, user) {
            tracing::info!(
                cid,
                serial,
                pkg,
                user,
                "app not on this phone; refusing the open"
            );
            self.reply_and_finish(cid, control(0, Control::error(NOT_ON_THIS_PHONE)));
            return Ok(());
        }
        let key = format!("{serial}|{pkg}:{user}");
        let mut claim = self.registry.claim(&key);
        if let Claim::Existing(win) = claim {
            tracing::info!(cid, win, serial, pkg, user, "already open; focusing");
            if let Some(&(owner, _)) = self.windows.get(&win) {
                self.send_to_client(owner, control(win, Control::Focus { activation_token }))
                    .await?;
                if !self.clients.contains_key(&owner) {
                    // The owner could not take the focus and was dropped (its window closed
                    // and released): this open becomes a new window instead.
                    tracing::info!(cid, win, "owner gone; opening a new window");
                    claim = self.registry.claim(&key);
                }
            }
        }
        match claim {
            Claim::New(win) => {
                // An agent's window: its process is one lanternd spawned for an agent.
                let pid = self.clients.get(&cid).and_then(|client| client.pid);
                let agents = self.agents_pid(pid);
                tracing::info!(cid, win, serial, pkg, user, agents, "opening window");
                if let Some(client) = self.clients.get_mut(&cid) {
                    client.kind = ClientKind::Window(win);
                }
                // Agents waiting for this app's spawn on this phone wait for this window.
                self.agents_bind(&serial, &pkg, user, win, agents);
                self.windows.insert(win, (cid, serial.clone()));
                self.info.insert(
                    win,
                    WindowInfo {
                        id: win,
                        pkg: pkg.clone(),
                        user,
                        phone: Some(serial.clone()),
                        audio: None,
                    },
                );
                // From the settings; both off for an agent's window and without an audio part
                // (Decision 10: the app keeps the phone's own speaker and microphone).
                let (sound, mic) = self.audio_open(win, &serial, agents);
                let open = Control::Open {
                    pkg,
                    user,
                    w,
                    h,
                    dpi,
                    activation_token: None,
                    phone: None,
                    sound,
                    mic,
                };
                match self.link(&serial).map(|link| link.helper.clone()) {
                    Some(helper) => {
                        self.flush_owed(&serial).await?;
                        to_helper(&serial, &helper, control(win, open)).await
                    }
                    None => Ok(()),
                }
            }
            Claim::Existing(win) => {
                self.reply_and_finish(
                    cid,
                    control(
                        win,
                        Control::Focus {
                            activation_token: None,
                        },
                    ),
                );
                Ok(())
            }
        }
    }

    /// The refusal of an open naming `serial`, which has no live link. With the connect
    /// prompt, a phone the view lists (and isn't being undone) is offered: the open is queued for
    /// the prompt. Otherwise [`PAUSED`] for a phone switched off in Lantern, else
    /// [`NOT_CONNECTED`]; a serial lanternd doesn't know is never offered (no record, no row).
    fn refuse_for_phone(
        &mut self,
        cid: u64,
        serial: String,
        pkg: String,
        user: u32,
    ) -> &'static str {
        let state = self.view.phone(&serial).map(|p| p.state);
        let prompt_shows = self.connect_prompt
            && self
                .connect_health
                .as_ref()
                .is_none_or(crate::connect::Health::healthy);
        if self.connect_prompt && !prompt_shows {
            tracing::info!(
                serial,
                "connect prompt has no notification server; not offering"
            );
        }
        if prompt_shows && state.is_some_and(|s| s != PhoneState::Undoing) {
            tracing::info!(
                cid,
                serial,
                pkg,
                user,
                "open for a phone that isn't connected; offering to connect it"
            );
            self.refused.push((serial, pkg, user));
            return CONNECT_OFFERED;
        }
        tracing::info!(
            cid,
            serial,
            pkg,
            user,
            ?state,
            "open for a phone that isn't connected; refusing it"
        );
        if state == Some(PhoneState::Off) {
            PAUSED
        } else {
            NOT_CONNECTED
        }
    }

    /// Whether `pkg` for `user` is known to be only on other phones than `serial`: that
    /// phone's full catalogue has arrived, the app has a menu entry, and the entry does not
    /// list `serial`. Before the first sync nothing is refused.
    fn not_on_this_phone(&self, serial: &str, pkg: &str, user: u32) -> bool {
        let Some(catalog) = &self.catalog else {
            return false;
        };
        if !catalog.synced(serial) {
            return false;
        }
        let phones = catalog.phones(pkg, user);
        !phones.is_empty() && !phones.iter().any(|s| s == serial)
    }

    /// Queues `frame` for a window client; one that cannot keep up is dropped.
    async fn send_to_client(&mut self, cid: u64, frame: Frame) -> Result<(), HelperWedged> {
        let Some(client) = self.clients.get(&cid) else {
            return Ok(());
        };
        match client.out.try_send(frame) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                tracing::warn!(cid, kind = ?client.kind, "client queue overflowed; dropping it");
                self.drop_client(cid).await
            }
            Err(TrySendError::Closed(_)) => self.drop_client(cid).await,
        }
    }

    /// Handles one frame from phone `serial`'s helper. A frame for a window reaches its client
    /// only when that window is on `serial`.
    pub async fn on_helper(&mut self, serial: &str, frame: Frame) -> Result<(), HelperWedged> {
        if self.link(serial).is_none() {
            tracing::debug!(
                serial,
                stream = frame.stream,
                "frame from a phone with no live link; dropped"
            );
            return Ok(());
        }
        // Decision 2: stream 0 is reserved for the later whole-phone sound. Never decoded.
        if frame.stream == 0 && frame.kind == Kind::Audio {
            // One line per phone a minute, with a count.
            self.audio_stream0(serial, frame.payload.len());
            return Ok(());
        }
        if frame.stream == 0 {
            match Control::decode(&frame.payload) {
                Ok(Control::Error { msg, .. }) => {
                    tracing::error!(serial, msg, "helper session error")
                }
                Ok(Control::Companion { state, msg }) => {
                    match state {
                        CompanionState::Ready => tracing::info!(serial, "companion linked"),
                        CompanionState::Unavailable => {
                            tracing::warn!(
                                serial,
                                msg = msg.as_deref().unwrap_or(""),
                                "companion unavailable"
                            )
                        }
                    }
                    if let Some(link) = self.link_mut(serial) {
                        link.companion = Some((state, msg));
                    }
                }
                Ok(
                    c
                    @ (Control::App { .. } | Control::AppsEnd { .. } | Control::AppRemoved { .. }),
                ) => {
                    log_catalogue(&c);
                    // Before `on_catalogue`, which returns at once without a `Catalog`.
                    self.agents_catalogue(serial, &c);
                    self.on_catalogue(serial, c);
                }
                Ok(Control::Clip { text }) => self.on_phone_clip(serial, text),
                Ok(Control::UiTreeResult {
                    id,
                    win,
                    w,
                    h,
                    nodes,
                    truncated,
                    error,
                    code,
                }) => {
                    let failed = (error.is_some() || code.is_some()).then_some((error, code));
                    self.agents_tree_result(serial, id, win, w, h, nodes, truncated, failed);
                }
                Ok(Control::UiTypeResult {
                    id,
                    win,
                    error,
                    code,
                }) => {
                    let failed = (error.is_some() || code.is_some()).then_some((error, code));
                    self.agents_type_result(serial, id, win, failed).await?;
                }
                Ok(Control::LockState { id, state }) => self.agents_lock_state(serial, id, state),
                // Plan 8b: `error` is the helper's free text, never read; `code` is mapped.
                Ok(Control::ClipResult {
                    id,
                    text,
                    sensitive,
                    code,
                    error: _,
                }) => self.agents_clip_result(serial, id, text, sensitive, code),
                // Host-only types never come from a helper (never formatted: type and size).
                Ok(
                    Control::Agent
                    | Control::AgentCall { .. }
                    | Control::AgentReply { .. }
                    | Control::Shot { .. }
                    | Control::ShotResult { .. }
                    | Control::UiTree { .. }
                    | Control::UiType { .. }
                    | Control::LockQuery { .. }
                    | Control::ClipRead { .. }
                    | Control::ClipWrite { .. },
                ) => tracing::debug!(
                    serial,
                    t = control_type(&frame.payload),
                    len = frame.payload.len(),
                    "host-only frame from a helper; dropped"
                ),
                Ok(Control::Notif {
                    key,
                    pkg,
                    user,
                    title,
                    text,
                    when,
                    silent,
                }) => self.on_notif(serial, key, pkg, user, title, text, when, silent),
                Ok(Control::NotifRemoved { key }) => {
                    if valid_notif_key(&key) {
                        tracing::debug!(serial, key, "phone notification removed");
                        self.agents_unlist_notif(serial, &key);
                        self.notif_event(NotifEvent::Removed {
                            serial: serial.to_owned(),
                            key,
                        });
                    } else {
                        tracing::debug!(
                            serial,
                            len = key.len(),
                            "notif_removed with an invalid key; dropped"
                        );
                    }
                }
                Ok(Control::NotifState { state, msg }) => {
                    tracing::info!(
                        serial,
                        ?state,
                        msg = msg.as_deref().unwrap_or(""),
                        "phone notifications"
                    );
                    let Some(link) = self.link_mut(serial) else {
                        return Ok(());
                    };
                    let was_ready = matches!(link.notif, Some((CompanionState::Ready, _)));
                    let session = link.session;
                    link.notif = Some((state, msg));
                    if state == CompanionState::Ready {
                        // The start's access note no longer says why: a later `unavailable`
                        // shows the helper's own reason.
                        self.access_notes.remove(serial);
                    }
                    if was_ready && state == CompanionState::Unavailable {
                        // The companion can no longer remove or open what this session showed
                        // (its key table is gone): close them by the session-end path, without
                        // ending the session. Shown after the next ready, they are unaffected.
                        tracing::info!(
                            serial,
                            session,
                            "phone notifications stopped: closing them"
                        );
                        self.session_ended(serial, session);
                        // Nothing listed can be opened any more (Decision 8).
                        self.agents_notifs_stopped(serial);
                    }
                }
                // Only the start of a stretch goes on: a burst of `locked` must not fill the
                // prompt's queue and crowd out the `unlocked`/`unlock_result` behind it.
                Ok(Control::Locked { reason }) => {
                    let started = self
                        .link_mut(serial)
                        .is_some_and(|link| !std::mem::replace(&mut link.locked, true));
                    if started {
                        tracing::info!(serial, ?reason, "phone locked");
                        self.lock_event(LockEvent::Locked {
                            serial: serial.to_owned(),
                            reason,
                        });
                    }
                }
                Ok(Control::Unlocked) => {
                    tracing::info!(serial, "phone unlocked");
                    self.lock_event(LockEvent::Unlocked {
                        serial: serial.to_owned(),
                    });
                    self.unlocked(serial);
                }
                Ok(Control::UnlockResult { ok, reason }) => {
                    tracing::info!(
                        serial,
                        ok,
                        reason = reason.as_deref().unwrap_or(""),
                        "unlock result"
                    );
                    self.lock_event(LockEvent::Result {
                        serial: serial.to_owned(),
                        ok,
                        reason,
                    });
                    if ok {
                        self.unlocked(serial);
                    }
                }
                // Never dump whole frames: some carry icons or clipboard text.
                Ok(_) => tracing::debug!(
                    serial,
                    t = control_type(&frame.payload),
                    len = frame.payload.len(),
                    "helper stream-0 frame"
                ),
                Err(error) => {
                    tracing::debug!(serial, %error, len = frame.payload.len(), "undecodable helper stream-0 frame")
                }
            }
            return Ok(());
        }
        let win = frame.stream;
        // Unknown or already-released window (e.g. the closed answering our close): ignore.
        let Some((cid, on)) = self.windows.get(&win).cloned() else {
            return Ok(());
        };
        // Never across phones: another phone's helper can't reach this window.
        if on != serial {
            tracing::debug!(
                stream = win,
                serial,
                window_phone = on,
                "helper frame for another phone's window; dropped"
            );
            return Ok(());
        }
        // Window audio from the helper: to the window's PC player, never to the window.
        if frame.kind == Kind::Audio {
            self.audio_block(win, &frame.payload);
            return Ok(());
        }
        let decoded = (frame.kind == Kind::Control)
            .then(|| Control::decode(&frame.payload).ok())
            .flatten();
        // The window's audio messages stay in lanternd.
        match decoded {
            Some(Control::AudioState {
                sound,
                mic,
                sound_msg,
                mic_msg,
            }) => {
                self.audio_phone_state(win, sound, mic, sound_msg, mic_msg);
                return Ok(());
            }
            Some(Control::Recording { on }) => {
                self.audio_recording(win, on);
                return Ok(());
            }
            _ => {}
        }
        // Stream-0 only: never to a window (the type and size are logged, never the frame).
        if matches!(
            decoded,
            Some(
                Control::Notif { .. }
                    | Control::NotifRemoved { .. }
                    | Control::NotifState { .. }
                    | Control::NotifOpen { .. }
                    | Control::UiTree { .. }
                    | Control::UiTreeResult { .. }
                    | Control::UiType { .. }
                    | Control::UiTypeResult { .. }
                    | Control::Agent
                    | Control::AgentCall { .. }
                    | Control::AgentReply { .. }
                    | Control::Shot { .. }
                    | Control::ShotResult { .. }
                    | Control::LockQuery { .. }
                    | Control::LockState { .. }
                    | Control::ClipRead { .. }
                    | Control::ClipWrite { .. }
                    | Control::ClipResult { .. }
            )
        ) {
            tracing::debug!(
                serial,
                stream = win,
                t = control_type(&frame.payload),
                len = frame.payload.len(),
                "stream-0 or host-only frame on a window stream; dropped"
            );
            return Ok(());
        }
        let mut frame = frame;
        if matches!(decoded, Some(Control::Error { .. })) && !self.opened.contains(&win) {
            if let Some(info) = self.info.get(&win) {
                let (pkg, user) = (info.pkg.clone(), info.user);
                self.drop_clicks(
                    |c| c.serial == serial && c.pkg == pkg && c.user == user,
                    "its window failed to open",
                );
            }
        }
        let first_open =
            matches!(decoded, Some(Control::Opened { .. })) && !self.opened.contains(&win);
        // An agent's open (its process is an agent's spawn).
        let agents_open = first_open && self.agents_window(win);
        // An `error` before `opened`: the helper's msg, or `None` when the lock was in the way.
        let mut failed_open = match &decoded {
            Some(Control::Error { msg, .. }) if !self.opened.contains(&win) => {
                Some(Some(msg.clone()))
            }
            _ => None,
        };
        match &decoded {
            Some(Control::Opened { w, h, label, .. }) => {
                self.agents.sizes.insert(win, (*w, *h));
                self.opened.insert(win);
                if first_open {
                    self.audio_opened(serial, win, label.as_deref());
                }
            }
            Some(Control::Resized { w, h }) => {
                self.agents.sizes.insert(win, (*w, *h));
            }
            // The open failed while the lock was in the way (the helper sends `locked{open}`
            // before this error): the client is told so and the app reopened after the unlock.
            // Without the unlock prompt nobody asks for the PIN: the phone's error stands.
            Some(Control::Error { .. })
                if self.locked(serial)
                    && self.lock_events.is_some()
                    && !self.opened.contains(&win) =>
            {
                // An agent's spawn: reopened as an agent's whether or not an agent still waits.
                let for_agent = self.agents_window(win);
                if let Some(info) = self.info.get(&win) {
                    tracing::info!(
                        cid,
                        win,
                        serial,
                        pkg = info.pkg,
                        user = info.user,
                        for_agent,
                        "open blocked by the phone's lock"
                    );
                    let (pkg, user) = (info.pkg.clone(), info.user);
                    self.blocked_open(serial, pkg, user, for_agent);
                }
                frame = control(win, Control::error(PHONE_LOCKED));
                failed_open = Some(None);
            }
            _ => {}
        }
        // Notifications' opens of this window: their `notif_open`s go after the window got
        // its `opened` (as Plan 6's clicks' do).
        let notif_opens = if first_open {
            self.agents_opened(win)
        } else {
            Vec::new()
        };
        if let Some(msg) = failed_open {
            self.agents_open_failed(win, msg);
        }
        if matches!(decoded, Some(Control::Closed { .. })) {
            tracing::info!(cid, win, "window closed by helper");
            self.release(win);
            if let Some(client) = self.clients.get_mut(&cid) {
                client.kind = ClientKind::Pending;
            }
            self.reply_and_finish(cid, frame);
            return Ok(());
        }
        self.send_to_client(cid, frame).await?;
        if first_open {
            self.opened_clicks(serial, win).await?;
            self.agents_notif_opens(serial, win, notif_opens).await?;
        }
        // Android moved the phone's focus to the agent's display at the launch: his focused
        // window of this phone gets it back (fix 4, group B).
        if agents_open {
            self.agents_focus_back_after_open(serial, win).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "ipc_phones_tests.rs"]
mod phones_tests;

#[cfg(test)]
#[path = "ipc_notif_tests.rs"]
mod notif_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn companion(state: CompanionState, msg: Option<&str>) -> Frame {
        Frame {
            kind: Kind::Control,
            stream: 0,
            payload: Control::Companion {
                state,
                msg: msg.map(str::to_owned),
            }
            .encode(),
        }
    }

    fn link(hub: &mut Hub, serial: &str) -> mpsc::Receiver<Frame> {
        let (tx, rx) = mpsc::channel(16);
        hub.session_up(serial, tx, "sha");
        rx
    }

    /// `pause` and `resume` from a window go to its helper exactly as they came.
    #[test]
    fn pause_and_resume_from_a_window_are_forwarded() {
        for c in [Control::Pause, Control::Resume] {
            let frame = control(3, c);
            assert_eq!(client_frame_for_helper(frame.clone()), Some(frame));
        }
    }

    /// R7: a blocked open is reopened only after an unlock of the phone it was blocked on.
    /// A phone's session end keeps its own entries and leaves every other phone's alone.
    #[tokio::test]
    async fn reopens_wait_for_their_own_phone() {
        let mut hub = Hub::new(None);
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.set_lock_events(tx);
        let lock = |hub: &mut Hub, serial: &str| {
            hub.link_mut(serial).unwrap().locked = true;
        };
        let _a = link(&mut hub, "a");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Connected {
                serial: "a".into(),
                session: 1
            })
        );
        lock(&mut hub, "a");
        hub.blocked_open("a", "com.a".into(), 0, false);
        hub.session_down("a");
        // Unlocked on the end of a's session.
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Unlocked { serial: "a".into() })
        );
        let _b = link(&mut hub, "b");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Connected {
                serial: "b".into(),
                session: 2
            })
        );
        lock(&mut hub, "b");
        hub.blocked_open("b", "com.b".into(), 10, false);
        hub.unlocked("b");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Reopen {
                serial: "b".into(),
                apps: vec![("com.b".into(), 10)]
            }),
            "a's open waits for a"
        );
        // b's session end leaves a's entry alone.
        hub.session_down("b");
        assert!(rx.try_recv().is_err(), "b wasn't locked");
        let _a = link(&mut hub, "a");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Connected {
                serial: "a".into(),
                session: 3
            })
        );
        hub.unlocked("a");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Reopen {
                serial: "a".into(),
                apps: vec![("com.a".into(), 0)]
            })
        );
        hub.unlocked("a");
        assert!(rx.try_recv().is_err(), "nothing left to reopen");
    }

    /// Fix 4 (N0): an agent's blocked open is reopened by the run loop as an agent's, not by
    /// the prompt; when he and an agent both opened the app while locked, his open wins
    /// whichever came last.
    #[tokio::test]
    async fn agents_blocked_opens_reopen_as_agents_and_his_wins() {
        let mut hub = Hub::new(None);
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.set_lock_events(tx);
        let _a = link(&mut hub, "a");
        rx.try_recv().unwrap();
        hub.link_mut("a").unwrap().locked = true;
        hub.blocked_open("a", "com.agent".into(), 0, true);
        hub.blocked_open("a", "com.his".into(), 0, false);
        hub.blocked_open("a", "com.both".into(), 0, true);
        hub.blocked_open("a", "com.both".into(), 0, false);
        hub.blocked_open("a", "com.both2".into(), 0, false);
        hub.blocked_open("a", "com.both2".into(), 0, true);
        assert!(hub.take_agent_opens().is_empty(), "before the unlock");
        hub.unlocked("a");
        assert_eq!(
            rx.try_recv(),
            Ok(LockEvent::Reopen {
                serial: "a".into(),
                apps: vec![
                    ("com.his".into(), 0),
                    ("com.both".into(), 0),
                    ("com.both2".into(), 0)
                ]
            })
        );
        assert_eq!(
            hub.take_agent_opens(),
            [("a".to_owned(), "com.agent".to_owned(), 0)]
        );
        assert!(hub.take_agent_opens().is_empty(), "reopened once");
    }

    #[tokio::test]
    async fn hub_keeps_the_companion_msg() {
        let mut hub = Hub::new(None);
        let _rx = link(&mut hub, "a");
        assert_eq!(hub.companion("a"), None);
        let off = "keyboard off in Lantern settings";
        hub.on_helper("a", companion(CompanionState::Ready, Some(off)))
            .await
            .unwrap();
        assert_eq!(
            hub.companion("a"),
            Some((CompanionState::Ready, Some(off.to_owned())))
        );
        assert_eq!(hub.companion("b"), None, "per phone");
        hub.on_helper("a", companion(CompanionState::Ready, None))
            .await
            .unwrap();
        assert_eq!(hub.companion("a"), Some((CompanionState::Ready, None)));
        hub.session_down("a");
        assert_eq!(hub.companion("a"), None, "cleared when the session ends");
    }
}
