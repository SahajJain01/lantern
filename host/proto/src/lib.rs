//! Lantern wire protocol v1. See docs/protocol.md.
//!
//! All integers are big-endian. A frame is `u32 len` (bytes after this field), `u8 kind`,
//! `u32 stream`, then `payload[len-5]`.

use std::fmt;
use std::io::{self, ErrorKind, Read, Write};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub mod agent;

pub use agent::{
    code, unlock_detail, AgentApp, AgentCall, AgentError, AgentNotif, AgentPhone, AgentResult,
    AgentWindow, ClipText, LockRead, ShotPng, UiNode, UiText, UiTreeError, UiTreeJson,
    UnlockOutcome,
};

/// Largest payload accepted on either side (8 MiB).
pub const MAX_PAYLOAD: u32 = 8 << 20;

/// Largest `clip.text`, in UTF-8 bytes (1 MiB). Larger clipboard text is not sent.
pub const MAX_CLIP: usize = 1 << 20;

/// Largest `ime.text`, in UTF-8 bytes (64 KiB).
pub const MAX_IME_TEXT: usize = 1 << 16;

/// Largest icon PNG for `app.icon`, in bytes before base64 (1 MiB). A larger icon is sent as `""`.
pub const MAX_ICON: usize = 1 << 20;

/// Largest `notif.title`, in UTF-8 bytes (1 KiB).
pub const MAX_NOTIF_TITLE: usize = 1 << 10;

/// Largest `notif.text`, in UTF-8 bytes (4 KiB).
pub const MAX_NOTIF_TEXT: usize = 1 << 12;

/// Most nodes in one element tree (`ui_tree_result`); the helper's walk stops there and says
/// `truncated`.
pub const MAX_UI_NODES: usize = 2000;

/// Largest `t`/`d` of one tree node, in UTF-8 bytes (1 KiB); the helper cuts longer text on a
/// character boundary.
pub const MAX_UI_TEXT: usize = 1 << 10;

/// Largest node list (`ui_tree_result.nodes`), in bytes of its JSON (3 MiB). The list travels as
/// a JSON string, escaped again (Android's org.json also escapes `/`), so the frame stays within
/// twice this plus the envelope, under [`MAX_PAYLOAD`].
pub const MAX_UI_TREE: usize = 3 << 20;

/// Largest screenshot PNG before base64 (5 MiB); the window halves a bigger picture, at most
/// twice.
pub const MAX_SHOT_PNG: usize = 5 << 20;

/// Highest Android keycode an agent may send (`KEYCODE_*` ends at 316).
pub const MAX_KEYCODE: u32 = 316;

/// Length of a notification key (`notif.key`), in lowercase hex characters.
pub const NOTIF_KEY_LEN: usize = 32;

/// The one audio format of v1 (`audio` frames): s16le, 48 kHz, stereo.
pub const AUDIO_FORMAT: u8 = 1;

/// Samples of one 10 ms block in [`AUDIO_FORMAT`], in bytes (what both sides send in practice).
pub const AUDIO_BLOCK: usize = 1920;

/// Most sample bytes one `audio` frame may carry (50 ms in [`AUDIO_FORMAT`]).
pub const MAX_AUDIO_SAMPLES: usize = 9600;

/// Exactly NOTIF_KEY_LEN chars of [0-9a-f].
pub fn valid_notif_key(key: &str) -> bool {
    key.len() == NOTIF_KEY_LEN && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Bytes covered by `len` that are not payload: `u8 kind` + `u32 stream`.
const HEADER_AFTER_LEN: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    Control = 1,
    Video = 2,
    Input = 3,
    /// Window audio ([`AudioBlock`]): on window streams only; stream 0 is reserved.
    Audio = 4,
}

impl TryFrom<u8> for Kind {
    type Error = io::Error;
    fn try_from(v: u8) -> io::Result<Self> {
        match v {
            1 => Ok(Kind::Control),
            2 => Ok(Kind::Video),
            3 => Ok(Kind::Input),
            4 => Ok(Kind::Audio),
            _ => Err(invalid(format!("unknown frame kind {v}"))),
        }
    }
}

/// One frame. Its `Debug` prints an audio payload as its size only (never a sample); other kinds
/// print their payload bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: Kind,
    pub stream: u32,
    pub payload: Vec<u8>,
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("Frame");
        d.field("kind", &self.kind).field("stream", &self.stream);
        if self.kind == Kind::Audio {
            d.field("payload", &format_args!("{} bytes", self.payload.len()));
        } else {
            d.field("payload", &self.payload);
        }
        d.finish()
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, msg.into())
}

fn encode_header(f: &Frame) -> io::Result<[u8; 9]> {
    if f.payload.len() > MAX_PAYLOAD as usize {
        return Err(invalid(format!(
            "payload {} exceeds MAX_PAYLOAD",
            f.payload.len()
        )));
    }
    let len = f.payload.len() as u32 + HEADER_AFTER_LEN;
    let mut h = [0u8; 9];
    h[0..4].copy_from_slice(&len.to_be_bytes());
    h[4] = f.kind as u8;
    h[5..9].copy_from_slice(&f.stream.to_be_bytes());
    Ok(h)
}

/// Validates `len` and returns the payload length.
fn payload_len(len: u32) -> io::Result<usize> {
    if len < HEADER_AFTER_LEN {
        return Err(invalid(format!("frame len {len} shorter than header")));
    }
    let n = len - HEADER_AFTER_LEN;
    if n > MAX_PAYLOAD {
        return Err(invalid(format!("frame payload {n} exceeds MAX_PAYLOAD")));
    }
    Ok(n as usize)
}

fn parse_rest(rest: &[u8; 5]) -> io::Result<(Kind, u32)> {
    let kind = Kind::try_from(rest[0])?;
    let stream = u32::from_be_bytes(rest[1..5].try_into().unwrap());
    Ok((kind, stream))
}

pub fn write_frame(w: &mut impl Write, f: &Frame) -> io::Result<()> {
    let h = encode_header(f)?;
    w.write_all(&h)?;
    w.write_all(&f.payload)
}

/// Reads one frame. Returns `Ok(None)` on clean EOF at a frame boundary; EOF anywhere
/// inside a frame is `UnexpectedEof`.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = payload_len(u32::from_be_bytes(len))?;
    let mut rest = [0u8; 5];
    r.read_exact(&mut rest)?;
    let (kind, stream) = parse_rest(&rest)?;
    let mut payload = vec![0u8; n];
    r.read_exact(&mut payload)?;
    Ok(Some(Frame {
        kind,
        stream,
        payload,
    }))
}

pub async fn write_frame_async<W: AsyncWrite + Unpin + ?Sized>(
    w: &mut W,
    f: &Frame,
) -> io::Result<()> {
    let h = encode_header(f)?;
    w.write_all(&h).await?;
    w.write_all(&f.payload).await
}

/// Async variant of [`read_frame`], same EOF semantics.
pub async fn read_frame_async<R: AsyncRead + Unpin + ?Sized>(
    r: &mut R,
) -> io::Result<Option<Frame>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut len[got..]).await {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = payload_len(u32::from_be_bytes(len))?;
    let mut rest = [0u8; 5];
    r.read_exact(&mut rest).await?;
    let (kind, stream) = parse_rest(&rest)?;
    let mut payload = vec![0u8; n];
    r.read_exact(&mut payload).await?;
    Ok(Some(Frame {
        kind,
        stream,
        payload,
    }))
}

// ---------------------------------------------------------------------------------------------
// Control (UTF-8 JSON payload)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    Closed,
    AppExited,
    Error,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Control {
    Hello {
        version: u32,
        token: String,
        /// Whether the session switches the phone to the Lantern keyboard. False gives the
        /// stay-awake-only session (no keyboard setting touched). Absent on the wire when true,
        /// so every v1 `hello` is byte-identical; a missing field decodes as true.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        keyboard: bool,
        /// Whether the session turns the phone's own screen (panel) off. Absent on the wire
        /// when true, so a v1 `hello` keeps its bytes; a missing field decodes as true.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        screen_off: bool,
        /// Whether the session forwards the phone's notifications (lanternd's `notifications`
        /// setting). Absent on the wire when true, so a v1 `hello` keeps its bytes; a missing
        /// field decodes as true.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        notifications: bool,
    },
    Open {
        pkg: String,
        user: u32,
        w: u32,
        h: u32,
        dpi: u32,
        /// XDG activation token of the `lantern open` process (host-only; the daemon strips it
        /// before forwarding to the helper). Absent on the wire when `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        activation_token: Option<String>,
        /// The serial of the phone the window wants (host-only: window -> lanternd; the daemon
        /// strips it before forwarding to the helper). Absent on the wire when `None`, so a v1
        /// `open` is byte-identical.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phone: Option<String>,
        /// Whether the helper puts the app's sound on the PC (lanternd -> helper; lanternd
        /// ignores it from a window). Absent on the wire when true, so a v1 `open` is
        /// byte-identical; a missing field decodes as true.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        sound: bool,
        /// Whether the helper feeds the app the PC's microphone while it records (lanternd ->
        /// helper; lanternd ignores it from a window). Absent when true, like `sound`.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        mic: bool,
    },
    Opened {
        display: i32,
        task: i32,
        codec: String,
        w: u32,
        h: u32,
        /// The task existed before the launch (it was open on the phone or in its recents) and
        /// Android moved it onto the Lantern display, so closing the window quits it. Absent on the
        /// wire when false, so a v1 `opened` is byte-identical.
        #[serde(default, skip_serializing_if = "is_false")]
        moved: bool,
        /// The app's launcher label, for the window title. Absent when unknown.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// The app runs in a work (managed) profile. Absent when false.
        #[serde(default, skip_serializing_if = "is_false")]
        work: bool,
    },
    Resize {
        w: u32,
        h: u32,
        dpi: u32,
    },
    Resized {
        w: u32,
        h: u32,
    },
    /// `{"t":"focus"}` when `activation_token` is `None`, byte-identical to the v1 unit form.
    Focus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        activation_token: Option<String>,
    },
    Close,
    Closed {
        reason: CloseReason,
    },
    /// `code`/`version` are optional and absent on the wire when `None`, so `{"t":"error","msg":..}`
    /// is unchanged. The helper sets `code:"version"` plus its own `version` on a handshake
    /// version mismatch (docs/protocol.md).
    Error {
        msg: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<u32>,
    },
    Bye,
    /// Host-only (`lantern status` -> lanternd, stream 0, first frame). Never sent to the helper.
    Status,
    /// Host-only: lanternd's answer to [`Control::Status`].
    StatusReport(StatusReport),
    /// Host-only (`lantern connect|disconnect` -> lanternd, stream 0, first frame): queue `cmd`.
    /// lanternd answers with its current `status_report` and closes. Never sent to the helper.
    Daemon {
        cmd: DaemonCmd,
        /// The phone the command is for (`lantern connect <serial>`). Absent when `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        serial: Option<String>,
    },
    /// Helper -> daemon, stream 0: one launcher app of the catalogue. `icon` is a base64 PNG
    /// (at most [`MAX_ICON`] bytes before base64) or `""`.
    App {
        pkg: String,
        user: u32,
        label: String,
        /// Absent when false.
        #[serde(default, skip_serializing_if = "is_false")]
        work: bool,
        icon: String,
    },
    /// Helper -> daemon, stream 0: a full catalogue of `count` `app` messages was just sent.
    AppsEnd {
        count: u32,
    },
    /// Helper -> daemon, stream 0: the app is gone for that user.
    AppRemoved {
        pkg: String,
        user: u32,
    },
    /// Helper -> daemon, stream 0: whether the companion app is linked.
    Companion {
        state: CompanionState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        msg: Option<String>,
    },
    /// Stream 0, both directions: clipboard text (at most [`MAX_CLIP`] bytes).
    Clip {
        text: String,
    },
    /// Window stream N, window -> daemon -> helper: text input (at most [`MAX_IME_TEXT`] bytes).
    /// `finish` carries `text: ""`.
    Ime {
        op: ImeOp,
        text: String,
    },
    /// Helper -> daemon, stream 0: the phone's PIN lock is in the way (sent once per locked
    /// stretch, which ends with [`Control::Unlocked`]).
    Locked {
        reason: LockReason,
    },
    /// Helper -> daemon, stream 0: the locked stretch is over.
    Unlocked,
    /// Daemon -> helper, stream 0: one unlock attempt with this PIN (4-16 ASCII digits). Never
    /// logged by either side; [`SecretPin`]'s `Debug` redacts it.
    Unlock {
        pin: SecretPin,
    },
    /// Helper -> daemon, stream 0: the outcome of one [`Control::Unlock`]. `reason` is absent when
    /// `None`.
    UnlockResult {
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Helper -> daemon, stream 0: a phone notification was posted or updated. `key` is the
    /// companion's opaque id ([`valid_notif_key`]); `title` (at most [`MAX_NOTIF_TITLE`] bytes)
    /// and `text` (at most [`MAX_NOTIF_TEXT`] bytes) are never logged, and [`NotifText`]'s `Debug`
    /// prints their size only. `when` is in ms since the epoch. `silent` (an alert-once update)
    /// is absent when false.
    Notif {
        key: String,
        pkg: String,
        user: u32,
        title: NotifText,
        text: NotifText,
        when: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        silent: bool,
    },
    /// Helper -> daemon, stream 0: the notification `key` is gone from the phone.
    NotifRemoved {
        key: String,
    },
    /// Daemon -> helper, stream 0: the PC clicked notification `key`; fire its intent on window
    /// `win`'s display.
    NotifOpen {
        key: String,
        win: u32,
    },
    /// Helper -> daemon, stream 0: whether the phone's notifications reach the PC.
    NotifState {
        state: CompanionState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        msg: Option<String>,
    },
    /// Host-only (window -> daemon, on the window's stream): the window lost the keyboard focus.
    /// lanternd never forwards it to the helper.
    Blur,
    /// Host-only (`lantern mcp` -> lanternd, stream 0, first frame): this connection is an agent.
    /// It then sends [`Control::AgentCall`]s and gets [`Control::AgentReply`]s. Never sent to
    /// the helper.
    Agent,
    /// Host-only (`lantern mcp` -> lanternd, stream 0): one request; `id` is `lantern mcp`'s own
    /// counter, echoed by the [`Control::AgentReply`]. Never sent to the helper.
    AgentCall {
        id: u64,
        call: AgentCall,
    },
    /// Host-only (lanternd -> `lantern mcp`, stream 0): the answer to the [`Control::AgentCall`]
    /// with this `id`: exactly one of `ok` and `err` (each absent when `None`).
    AgentReply {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<AgentResult>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        err: Option<AgentError>,
    },
    /// Daemon -> helper, stream 0: read the element tree of window `win`'s display. `id` is
    /// lanternd's request id, echoed by the [`Control::UiTreeResult`].
    UiTree {
        id: u64,
        win: u32,
    },
    /// Helper -> daemon, stream 0: the answer to the [`Control::UiTree`] with this `id`. `w`/`h`
    /// are the display's size; `nodes` is the node list's JSON ([`UiTreeJson`]), `truncated`
    /// (absent when false) says a cap or the walk's time limit cut it; on failure `nodes` is
    /// absent and `error`/`code` say why. Each optional field is absent when `None`.
    UiTreeResult {
        id: u64,
        win: u32,
        w: u32,
        h: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nodes: Option<UiTreeJson>,
        #[serde(default, skip_serializing_if = "is_false")]
        truncated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// Daemon -> helper, stream 0: an agent's `type_text` (design amendment 21). The helper sets
    /// the text of the field that has input focus on window `win`'s display, through its
    /// UiAutomation connection (never the keyboard, never moving a focus): the field's text plus
    /// `text` (at most [`MAX_IME_TEXT`] bytes). `id` is lanternd's request id, echoed by the
    /// [`Control::UiTypeResult`]. The text is never logged; [`UiText`]'s `Debug` prints its size.
    UiType {
        id: u64,
        win: u32,
        text: UiText,
    },
    /// Helper -> daemon, stream 0: the answer to the [`Control::UiType`] with this `id`. Without
    /// `error` and `code` the field now ends with the text (`done`); else `code` says why
    /// (`no_field`, `not_applied`, `ui_in_use`, ...). Each optional field is absent when `None`.
    UiTypeResult {
        id: u64,
        win: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// Host-only (daemon -> window, on the window's stream): take a screenshot of the current
    /// picture. `id` is lanternd's request id, echoed by the [`Control::ShotResult`].
    Shot {
        id: u64,
    },
    /// Host-only (window -> daemon, on the window's stream): the answer to the [`Control::Shot`]
    /// with this `id`. `w`/`h` are the frame's size (the captured video size), `scale` (1, 2 or
    /// 4; 1 when absent) how much the PNG was shrunk to fit [`MAX_SHOT_PNG`] (its own size is
    /// `w/scale` by `h/scale`, rounded up); on failure `png` is absent and `error`/`code` say why.
    /// Each optional field is absent when `None`.
    ShotResult {
        id: u64,
        w: u32,
        h: u32,
        #[serde(default = "one")]
        scale: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        png: Option<ShotPng>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// Daemon -> helper, stream 0 only: read the phone's lock now (an agent's `unlock_phone`).
    /// `id` is lanternd's request id, echoed by the [`Control::LockState`]. On a sure read of
    /// locked with no locked stretch open, the helper also opens one with
    /// [`LockReason::Agent`].
    LockQuery {
        id: u64,
    },
    /// Helper -> daemon, stream 0 only: the answer to the [`Control::LockQuery`] with this `id`.
    LockState {
        id: u64,
        state: LockRead,
    },
    /// Daemon -> helper, stream 0 only: read the phone's clipboard for an agent. `id` is
    /// lanternd's request id, echoed by the [`Control::ClipResult`].
    ClipRead {
        id: u64,
    },
    /// Daemon -> helper, stream 0 only: set the phone's clipboard to `text` (at most
    /// [`MAX_CLIP`] bytes) for an agent. `id` is echoed by the [`Control::ClipResult`]. The text
    /// is never logged; [`ClipText`]'s `Debug` prints its size.
    ClipWrite {
        id: u64,
        text: ClipText,
    },
    /// Helper -> daemon, stream 0 only: the answer to the [`Control::ClipRead`] or
    /// [`Control::ClipWrite`] with this `id`. A read's `text` (absent when the clipboard holds
    /// none) and `sensitive` (absent when false); on failure `code`/`error` say why (`locked`,
    /// `clip_unavailable`, `stale`, ...). A write's success has only `id`. Each optional field is
    /// absent when `None`.
    ClipResult {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<ClipText>,
        #[serde(default, skip_serializing_if = "is_false")]
        sensitive: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Helper -> daemon, window stream N: the window's audio halves (sent once per open and on
    /// every change). Each `*_msg` says why its half is `unavailable` and is absent when `None`.
    /// `pending` is host-only: lanternd ignores it from a helper.
    AudioState {
        sound: AudioOn,
        mic: AudioOn,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sound_msg: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mic_msg: Option<String>,
    },
    /// Helper -> daemon, window stream N: the window's app started (`on`) or stopped recording
    /// while its microphone half is on.
    Recording {
        on: bool,
    },
}

/// One half of a window's audio (sound or microphone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOn {
    /// Host-only: lanternd has not heard the helper's `audio_state` yet.
    Pending,
    On,
    Off,
    Unavailable,
}

/// Whether a window's capture runs through lanternd's echo canceller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoState {
    On,
    Off,
    Unavailable,
}

/// One half of `status_report.windows[].audio`: its state and, when it says why, a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioHalf {
    pub state: AudioOn,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

/// Host-only: a window's audio in `status_report.windows[].audio`. `recording` is absent when
/// false, `echo` when `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowAudio {
    pub sound: AudioHalf,
    pub mic: AudioHalf,
    #[serde(default, skip_serializing_if = "is_false")]
    pub recording: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo: Option<EchoState>,
}

/// A notification title or text: the bare string on the wire; Debug prints `NotifText(<n> bytes)`,
/// so a `{:?}` of any message that holds it (tracing's `?field`, assert messages) never shows the
/// text. Read it only through [`NotifText::expose`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NotifText(String);

impl NotifText {
    pub fn new(s: String) -> Self {
        NotifText(s)
    }

    /// The text. Never log the result.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Size in UTF-8 bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for NotifText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NotifText({} bytes)", self.0.len())
    }
}

/// A phone's notification state in `status_report.phones[].notifications` (the last
/// `notif_state`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifStatus {
    pub state: CompanionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

/// A PIN on the wire (`unlock.pin`): serialized as the bare string, but its `Debug` prints
/// `SecretPin(<redacted>)`, so a `{:?}` of any message that holds it (tracing's `?field`, assert
/// messages) never shows the digits. Read it only through [`SecretPin::expose`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretPin(String);

impl SecretPin {
    pub fn new(pin: String) -> Self {
        SecretPin(pin)
    }

    /// The digits. Never log the result.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretPin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretPin(<redacted>)")
    }
}

/// Why the helper reported [`Control::Locked`]: a PC copy couldn't land / a phone copy read back
/// empty (`clipboard`), an app failed to open (`open`) while the phone was locked, the
/// session came up with the phone surely locked (`session`, sent at most once per helper
/// session), or an agent's [`Control::LockQuery`] read the phone surely locked (`agent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockReason {
    Clipboard,
    Open,
    Session,
    Agent,
}

/// What `lantern connect|disconnect` asks lanternd to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonCmd {
    /// Serve the phone again after a disconnect (and retry a backed-off start now).
    Connect,
    /// End the session and leave the phone alone until it is replugged or connected again.
    Disconnect,
}

/// Whether the companion app is linked to the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionState {
    Ready,
    Unavailable,
}

/// `commit` inserts text; `compose` replaces the composing region (preedit); `finish` ends
/// composition, keeping the composing text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImeOp {
    Commit,
    Compose,
    Finish,
}

/// The daemon's phone session, as `lantern status` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// No session and none starting (no phone, or waiting to retry).
    Idle,
    /// Helper deploy/handshake in flight.
    Starting,
    /// A helper session is live; windows can open.
    Ready,
    /// Host-only: the user disconnected the phone in Lantern (or it is undoing its setup);
    /// nothing starts until it is replugged or connected again. `serial` is that phone.
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub pkg: String,
    pub user: u32,
    /// Host-only: the serial of the phone the window is on (lanternd always fills it in;
    /// absent in a v1 report).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    /// Host-only: the window's audio as lanternd decided it. Absent when `None` (no audio
    /// decision), so a v1 report is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<WindowAudio>,
}

/// `serial` is the session's device (`null` when idle); `helper` is the live helper jar's
/// SHA-256 (`null` unless ready). `windows` are the open windows, by id. `companion` is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReport {
    pub state: SessionState,
    pub serial: Option<String>,
    pub helper: Option<String>,
    pub windows: Vec<WindowInfo>,
    /// The companion link's state while `ready`; absent otherwise (so a v1 report is unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion: Option<CompanionState>,
    /// Every known or plugged phone. Absent when empty (so a v1 report is unchanged).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phones: Vec<PhoneReport>,
}

/// One phone as lanternd sees it, in `status_report.phones`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneState {
    /// Known (it has a device record) but not plugged in.
    Unplugged,
    /// Plugged in, not connected, waiting for the user's say-so.
    Waiting,
    /// Plugged in and switched off in Lantern.
    Off,
    /// A session start is in flight or due.
    Starting,
    /// Its helper session is live.
    Ready,
    /// Its session start failed; retrying after a backoff.
    Retrying,
    /// It went offline while connected; within the unplug grace.
    Reconnecting,
    /// Lantern is undoing its setup on it.
    Undoing,
}

impl PhoneState {
    /// Whether this phone is the connected one (starting, ready, retrying or reconnecting).
    pub fn is_live(self) -> bool {
        matches!(
            self,
            PhoneState::Starting
                | PhoneState::Ready
                | PhoneState::Retrying
                | PhoneState::Reconnecting
        )
    }
}

/// `name` is the phone's recorded name, `off` whether it is switched off in Lantern (absent when
/// false), and `connected_at` when it last became ready (unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneReport {
    pub serial: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: PhoneState,
    pub plugged: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected_at: Option<u64>,
    /// Its notifications' state while live (the helper's last `notif_state`). Absent when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<NotifStatus>,
}

impl Control {
    /// A plain `error{msg}` (no `code`).
    pub fn error(msg: impl Into<String>) -> Self {
        Self::Error {
            msg: msg.into(),
            code: None,
            version: None,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("Control serializes")
    }

    /// The error names the failure's category, position and the payload's size only: serde_json's
    /// own message quotes offending values, and a payload may hold typed or clipboard text.
    pub fn decode(b: &[u8]) -> io::Result<Self> {
        serde_json::from_slice(b).map_err(|e| {
            invalid(format!(
                "bad control json ({:?} error at line {} column {}, {} bytes)",
                e.classify(),
                e.line(),
                e.column(),
                b.len()
            ))
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Video

const FLAG_CONFIG: u8 = 1 << 0;
const FLAG_KEY: u8 = 1 << 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoPacket {
    pub pts_us: u64,
    pub config: bool,
    pub key: bool,
    pub data: Vec<u8>,
}

impl VideoPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(9 + self.data.len());
        b.extend_from_slice(&self.pts_us.to_be_bytes());
        let mut flags = 0;
        if self.config {
            flags |= FLAG_CONFIG;
        }
        if self.key {
            flags |= FLAG_KEY;
        }
        b.push(flags);
        b.extend_from_slice(&self.data);
        b
    }

    pub fn decode(b: &[u8]) -> io::Result<Self> {
        let mut c = Cur(b);
        let pts_us = c.u64()?;
        let flags = c.u8()?;
        Ok(VideoPacket {
            pts_us,
            config: flags & FLAG_CONFIG != 0,
            key: flags & FLAG_KEY != 0,
            data: c.0.to_vec(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Audio

/// Bytes of an [`AudioBlock`] before its samples: `u64 pts_us` + `u8 format`.
const AUDIO_HEADER: usize = 9;

/// One audio frame's payload: `u64 pts_us` (the sender's monotonic clock at the block's first
/// sample, for counters only), `u8 format` ([`AUDIO_FORMAT`]), then whole stereo frames (4 to
/// [`MAX_AUDIO_SAMPLES`] bytes). Its `Debug` prints the sizes only, never a sample.
#[derive(Clone, PartialEq, Eq)]
pub struct AudioBlock {
    pub pts_us: u64,
    pub format: u8,
    pub samples: Vec<u8>,
}

impl AudioBlock {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(AUDIO_HEADER + self.samples.len());
        b.extend_from_slice(&self.pts_us.to_be_bytes());
        b.push(self.format);
        b.extend_from_slice(&self.samples);
        b
    }

    /// Refuses a short header, a format other than [`AUDIO_FORMAT`], no samples, a ragged stereo
    /// frame and more than [`MAX_AUDIO_SAMPLES`]; the errors name sizes and the format only.
    pub fn decode(b: &[u8]) -> io::Result<Self> {
        if b.len() < AUDIO_HEADER {
            return Err(invalid(format!(
                "audio frame of {} bytes is shorter than its header",
                b.len()
            )));
        }
        let format = b[8];
        if format != AUDIO_FORMAT {
            return Err(invalid(format!(
                "audio format {format} is not {AUDIO_FORMAT}"
            )));
        }
        let n = b.len() - AUDIO_HEADER;
        if n == 0 {
            return Err(invalid("audio frame without samples"));
        }
        if n > MAX_AUDIO_SAMPLES {
            return Err(invalid(format!(
                "audio frame of {n} sample bytes is over {MAX_AUDIO_SAMPLES}"
            )));
        }
        if !n.is_multiple_of(4) {
            return Err(invalid(format!(
                "audio frame of {n} sample bytes is not whole stereo frames"
            )));
        }
        Ok(AudioBlock {
            pts_us: u64::from_be_bytes(b[..8].try_into().unwrap()),
            format,
            samples: b[AUDIO_HEADER..].to_vec(),
        })
    }
}

impl fmt::Debug for AudioBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AudioBlock {{ pts_us: {}, format: {}, {} bytes }}",
            self.pts_us,
            self.format,
            self.samples.len()
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Input

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PointerAction {
    Down = 0,
    Up = 1,
    Move = 2,
    HoverMove = 3,
    Cancel = 4,
}

impl TryFrom<u8> for PointerAction {
    type Error = io::Error;
    fn try_from(v: u8) -> io::Result<Self> {
        Ok(match v {
            0 => PointerAction::Down,
            1 => PointerAction::Up,
            2 => PointerAction::Move,
            3 => PointerAction::HoverMove,
            4 => PointerAction::Cancel,
            _ => return Err(invalid(format!("unknown pointer action {v}"))),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KeyAction {
    Down = 0,
    Up = 1,
}

impl TryFrom<u8> for KeyAction {
    type Error = io::Error;
    fn try_from(v: u8) -> io::Result<Self> {
        Ok(match v {
            0 => KeyAction::Down,
            1 => KeyAction::Up,
            _ => return Err(invalid(format!("unknown key action {v}"))),
        })
    }
}

const INPUT_POINTER: u8 = 1;
const INPUT_SCROLL: u8 = 2;
const INPUT_KEY: u8 = 3;

/// Input event. `x`/`y` are normalized to 0..1 of the display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    Pointer {
        action: PointerAction,
        id: u64,
        x: f32,
        y: f32,
        buttons: u32,
        pressure: f32,
    },
    Scroll {
        x: f32,
        y: f32,
        h: f32,
        v: f32,
    },
    Key {
        action: KeyAction,
        keycode: u32,
        meta: u32,
        repeat: u32,
    },
}

impl InputEvent {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(26);
        match *self {
            InputEvent::Pointer {
                action,
                id,
                x,
                y,
                buttons,
                pressure,
            } => {
                b.push(INPUT_POINTER);
                b.push(action as u8);
                b.extend_from_slice(&id.to_be_bytes());
                b.extend_from_slice(&x.to_be_bytes());
                b.extend_from_slice(&y.to_be_bytes());
                b.extend_from_slice(&buttons.to_be_bytes());
                b.extend_from_slice(&pressure.to_be_bytes());
            }
            InputEvent::Scroll { x, y, h, v } => {
                b.push(INPUT_SCROLL);
                for f in [x, y, h, v] {
                    b.extend_from_slice(&f.to_be_bytes());
                }
            }
            InputEvent::Key {
                action,
                keycode,
                meta,
                repeat,
            } => {
                b.push(INPUT_KEY);
                b.push(action as u8);
                b.extend_from_slice(&keycode.to_be_bytes());
                b.extend_from_slice(&meta.to_be_bytes());
                b.extend_from_slice(&repeat.to_be_bytes());
            }
        }
        b
    }

    pub fn decode(b: &[u8]) -> io::Result<Self> {
        let mut c = Cur(b);
        let ev = match c.u8()? {
            INPUT_POINTER => InputEvent::Pointer {
                action: PointerAction::try_from(c.u8()?)?,
                id: c.u64()?,
                x: c.f32()?,
                y: c.f32()?,
                buttons: c.u32()?,
                pressure: c.f32()?,
            },
            INPUT_SCROLL => InputEvent::Scroll {
                x: c.f32()?,
                y: c.f32()?,
                h: c.f32()?,
                v: c.f32()?,
            },
            INPUT_KEY => InputEvent::Key {
                action: KeyAction::try_from(c.u8()?)?,
                keycode: c.u32()?,
                meta: c.u32()?,
                repeat: c.u32()?,
            },
            t => return Err(invalid(format!("unknown input type {t}"))),
        };
        if !c.0.is_empty() {
            return Err(invalid(format!(
                "{} trailing bytes in input event",
                c.0.len()
            )));
        }
        Ok(ev)
    }
}

/// Big-endian cursor over a payload; running short is `InvalidData` (the frame was complete).
struct Cur<'a>(&'a [u8]);

impl Cur<'_> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        if self.0.len() < N {
            return Err(invalid("payload too short"));
        }
        let (h, t) = self.0.split_at(N);
        self.0 = t;
        Ok(h.try_into().unwrap())
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take::<1>()?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        self.take().map(u32::from_be_bytes)
    }
    fn u64(&mut self) -> io::Result<u64> {
        self.take().map(u64::from_be_bytes)
    }
    fn f32(&mut self) -> io::Result<f32> {
        self.take().map(f32::from_be_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, ErrorKind};

    fn frames() -> Vec<Frame> {
        vec![
            Frame {
                kind: Kind::Control,
                stream: 0,
                payload: br#"{"t":"bye"}"#.to_vec(),
            },
            Frame {
                kind: Kind::Video,
                stream: 7,
                payload: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            },
            Frame {
                kind: Kind::Input,
                stream: 0xdead_beef,
                payload: vec![],
            },
        ]
    }

    /// serde_json's messages quote offending values (an unknown variant, a string of the wrong
    /// type), and decode errors are logged, so they must never carry the payload: it may hold typed
    /// or clipboard text.
    #[test]
    fn control_decode_error_never_echoes_the_payload() {
        for bad in [
            &br#"{"t":"ime","op":"hunter2 secret","text":""}"#[..],
            br#"{"t":"open","pkg":"x","user":"hunter2 secret","w":1,"h":1,"dpi":1}"#,
            br#"{"t":"hunter2 secret"}"#,
            br#"{"t":"clip","text":"hunter2 secret""#,
        ] {
            let error = Control::decode(bad).unwrap_err().to_string();
            assert!(!error.contains("hunter2"), "{error}");
            assert!(
                error.contains(&format!("{} bytes", bad.len())),
                "names the size: {error}"
            );
        }
    }

    #[test]
    fn frame_roundtrip() {
        let mut buf = Vec::new();
        for f in frames() {
            write_frame(&mut buf, &f).unwrap();
        }
        let mut r = Cursor::new(buf);
        for f in frames() {
            assert_eq!(read_frame(&mut r).unwrap(), Some(f));
        }
        assert_eq!(read_frame(&mut r).unwrap(), None);
    }

    #[test]
    fn frame_header_layout() {
        let mut buf = Vec::new();
        write_frame(
            &mut buf,
            &Frame {
                kind: Kind::Video,
                stream: 0x0102_0304,
                payload: vec![0xaa, 0xbb],
            },
        )
        .unwrap();
        assert_eq!(buf, [0, 0, 0, 7, 2, 1, 2, 3, 4, 0xaa, 0xbb]);
    }

    #[test]
    fn truncated_frame_is_error() {
        let mut bytes = vec![0, 0, 0, 10];
        bytes.extend_from_slice(&[1, 0, 0]);
        let e = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn truncated_header_is_error() {
        let e = read_frame(&mut Cursor::new(vec![0, 0])).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn oversize_rejected() {
        let mut bytes = (MAX_PAYLOAD + 6).to_be_bytes().to_vec();
        bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
        let e = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn oversize_rejected_on_write() {
        let f = Frame {
            kind: Kind::Video,
            stream: 1,
            payload: vec![0; MAX_PAYLOAD as usize + 1],
        };
        let e = write_frame(&mut Vec::new(), &f).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn bad_kind_and_short_len_rejected() {
        let e = read_frame(&mut Cursor::new(vec![0, 0, 0, 5, 9, 0, 0, 0, 0])).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
        let e = read_frame(&mut Cursor::new(vec![0, 0, 0, 4, 1, 0, 0, 0])).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn control_json_shape() {
        let c = Control::Open {
            pkg: "com.android.settings".into(),
            user: 0,
            w: 1280,
            h: 800,
            dpi: 160,
            activation_token: None,
            phone: None,
            sound: true,
            mic: true,
        };
        assert_eq!(
            serde_json::to_string(&c).unwrap(),
            r#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160}"#
        );
    }

    #[test]
    fn status_request_and_report_json_shape() {
        assert_eq!(Control::Status.encode(), br#"{"t":"status"}"#);
        let report = Control::StatusReport(StatusReport {
            state: SessionState::Ready,
            serial: Some("20e9318".into()),
            helper: Some("ab12".into()),
            windows: vec![WindowInfo {
                id: 1,
                pkg: "com.android.settings".into(),
                user: 0,
                phone: None,
                audio: None,
            }],
            companion: None,
            phones: vec![],
        });
        let json = r#"{"t":"status_report","state":"ready","serial":"20e9318","helper":"ab12","windows":[{"id":1,"pkg":"com.android.settings","user":0}]}"#;
        assert_eq!(String::from_utf8(report.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), report);
        // A window's phone, when known, rides along.
        let on = WindowInfo {
            id: 2,
            pkg: "com.x".into(),
            user: 10,
            phone: Some("ZD222LMDFV".into()),
            audio: None,
        };
        let on_json = r#"{"id":2,"pkg":"com.x","user":10,"phone":"ZD222LMDFV"}"#;
        assert_eq!(serde_json::to_string(&on).unwrap(), on_json);
        assert_eq!(serde_json::from_str::<WindowInfo>(on_json).unwrap(), on);
        let idle = Control::StatusReport(StatusReport {
            state: SessionState::Idle,
            serial: None,
            helper: None,
            windows: vec![],
            companion: None,
            phones: vec![],
        });
        assert_eq!(
            String::from_utf8(idle.encode()).unwrap(),
            r#"{"t":"status_report","state":"idle","serial":null,"helper":null,"windows":[]}"#
        );
        assert_eq!(
            serde_json::to_string(&SessionState::Starting).unwrap(),
            r#""starting""#
        );
    }

    #[test]
    fn activation_token_is_optional_on_open_and_focus() {
        let open = Control::Open {
            pkg: "p".into(),
            user: 0,
            w: 1,
            h: 2,
            dpi: 3,
            activation_token: Some("tok".into()),
            phone: None,
            sound: true,
            mic: true,
        };
        let s = serde_json::to_string(&open).unwrap();
        assert_eq!(
            s,
            r#"{"t":"open","pkg":"p","user":0,"w":1,"h":2,"dpi":3,"activation_token":"tok"}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), open);
        let bare: Control =
            serde_json::from_str(r#"{"t":"open","pkg":"p","user":0,"w":1,"h":2,"dpi":3}"#).unwrap();
        assert!(matches!(
            bare,
            Control::Open {
                activation_token: None,
                ..
            }
        ));

        let focus = Control::Focus {
            activation_token: Some("tok".into()),
        };
        let s = serde_json::to_string(&focus).unwrap();
        assert_eq!(s, r#"{"t":"focus","activation_token":"tok"}"#);
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), focus);
        assert_eq!(
            serde_json::from_str::<Control>(r#"{"t":"focus"}"#).unwrap(),
            Control::Focus {
                activation_token: None
            }
        );
    }

    #[test]
    fn error_code_fields_are_optional_and_absent_by_default() {
        // v1 bytes unchanged when there is no code.
        assert_eq!(
            serde_json::to_string(&Control::error("boom")).unwrap(),
            r#"{"t":"error","msg":"boom"}"#
        );
        assert_eq!(
            serde_json::from_str::<Control>(r#"{"t":"error","msg":"boom"}"#).unwrap(),
            Control::error("boom")
        );
        let v = Control::Error {
            msg: "m".into(),
            code: Some("version".into()),
            version: Some(2),
        };
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"t":"error","msg":"m","code":"version","version":2}"#
        );
    }

    #[test]
    fn control_unit_and_reason_shapes() {
        assert_eq!(
            serde_json::to_string(&Control::Focus {
                activation_token: None
            })
            .unwrap(),
            r#"{"t":"focus"}"#
        );
        assert_eq!(
            serde_json::to_string(&Control::Bye).unwrap(),
            r#"{"t":"bye"}"#
        );
        // `moved` is optional: absent when false (v1 bytes), defaulted when missing.
        let v1 = r#"{"t":"opened","display":12,"task":7,"codec":"h264","w":1280,"h":800}"#;
        let opened = |moved| Control::Opened {
            display: 12,
            task: 7,
            codec: "h264".into(),
            w: 1280,
            h: 800,
            moved,
            label: None,
            work: false,
        };
        assert_eq!(serde_json::to_string(&opened(false)).unwrap(), v1);
        assert_eq!(serde_json::from_str::<Control>(v1).unwrap(), opened(false));
        assert_eq!(
            serde_json::to_string(&opened(true)).unwrap(),
            r#"{"t":"opened","display":12,"task":7,"codec":"h264","w":1280,"h":800,"moved":true}"#
        );
        let c = Control::Closed {
            reason: CloseReason::AppExited,
        };
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(s, r#"{"t":"closed","reason":"app_exited"}"#);
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), c);
        let all = vec![
            Control::Hello {
                version: 1,
                token: "abc".into(),
                keyboard: true,
                screen_off: true,
                notifications: true,
            },
            Control::Hello {
                version: 1,
                token: "abc".into(),
                keyboard: false,
                screen_off: false,
                notifications: true,
            },
            Control::Opened {
                display: 12,
                task: -1,
                codec: "h264".into(),
                w: 1280,
                h: 800,
                moved: false,
                label: None,
                work: false,
            },
            Control::Opened {
                display: 12,
                task: 7,
                codec: "h265".into(),
                w: 1280,
                h: 800,
                moved: true,
                label: None,
                work: false,
            },
            Control::Resize { w: 1, h: 2, dpi: 3 },
            Control::Resized { w: 4, h: 5 },
            Control::Close,
            Control::Closed {
                reason: CloseReason::Error,
            },
            Control::error("boom"),
            Control::Error {
                msg: "old".into(),
                code: Some("version".into()),
                version: Some(2),
            },
        ];
        for c in all {
            let s = serde_json::to_string(&c).unwrap();
            assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), c);
        }
    }

    fn opened_v2(label: Option<&str>, work: bool) -> Control {
        Control::Opened {
            display: 12,
            task: 7,
            codec: "h264".into(),
            w: 1280,
            h: 800,
            moved: false,
            label: label.map(str::to_owned),
            work,
        }
    }

    fn hello(keyboard: bool) -> Control {
        Control::Hello {
            version: 1,
            token: "t".into(),
            keyboard,
            screen_off: true,
            notifications: true,
        }
    }

    #[test]
    fn hello_screen_off_omitted_when_true_and_decodes_true_when_absent() {
        let on = Control::Hello {
            version: 1,
            token: "t".into(),
            keyboard: true,
            screen_off: false,
            notifications: true,
        };
        let s = serde_json::to_string(&on).unwrap();
        assert_eq!(
            s,
            r#"{"t":"hello","version":1,"token":"t","screen_off":false}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), on);
        // Absent means true (the v1 behaviour); true is never written.
        assert_eq!(
            serde_json::to_string(&hello(true)).unwrap(),
            r#"{"t":"hello","version":1,"token":"t"}"#
        );
    }

    #[test]
    fn hello_without_keyboard_is_v1_bytes() {
        // keyboard defaults to true and is omitted then, so every existing hello is unchanged.
        let v1 = r#"{"t":"hello","version":1,"token":"t"}"#;
        assert_eq!(serde_json::to_string(&hello(true)).unwrap(), v1);
        assert_eq!(hello(true).encode(), v1.as_bytes());
    }

    #[test]
    fn hello_keyboard_false_json_shape() {
        let s = serde_json::to_string(&hello(false)).unwrap();
        assert_eq!(
            s,
            r#"{"t":"hello","version":1,"token":"t","keyboard":false}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), hello(false));
    }

    #[test]
    fn hello_missing_keyboard_decodes_true() {
        assert_eq!(
            serde_json::from_str::<Control>(r#"{"t":"hello","version":1,"token":"t"}"#).unwrap(),
            hello(true)
        );
        // The helper's echo (empty token) also decodes with the default.
        assert_eq!(
            Control::decode(br#"{"t":"hello","version":1,"token":""}"#).unwrap(),
            Control::Hello {
                version: 1,
                token: String::new(),
                keyboard: true,
                screen_off: true,
                notifications: true,
            }
        );
    }

    #[test]
    fn opened_without_label_is_v1_bytes() {
        let v1 = r#"{"t":"opened","display":12,"task":7,"codec":"h264","w":1280,"h":800}"#;
        assert_eq!(serde_json::to_string(&opened_v2(None, false)).unwrap(), v1);
        assert_eq!(
            serde_json::from_str::<Control>(v1).unwrap(),
            opened_v2(None, false)
        );
        let full = opened_v2(Some("Settings"), true);
        let s = serde_json::to_string(&full).unwrap();
        assert_eq!(
            s,
            r#"{"t":"opened","display":12,"task":7,"codec":"h264","w":1280,"h":800,"label":"Settings","work":true}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), full);
    }

    #[test]
    fn ime_json_shape() {
        let c = Control::Ime {
            op: ImeOp::Compose,
            text: "việ".into(),
        };
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(s, r#"{"t":"ime","op":"compose","text":"việ"}"#);
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), c);
        for (op, name) in [
            (ImeOp::Commit, "commit"),
            (ImeOp::Compose, "compose"),
            (ImeOp::Finish, "finish"),
        ] {
            assert_eq!(serde_json::to_string(&op).unwrap(), format!("\"{name}\""));
        }
        assert_eq!(
            Control::Ime {
                op: ImeOp::Finish,
                text: String::new()
            }
            .encode(),
            br#"{"t":"ime","op":"finish","text":""}"#
        );
        assert!(Control::decode(br#"{"t":"ime","op":"paste","text":""}"#).is_err());
    }

    #[test]
    fn clip_roundtrip_unicode() {
        let text = "Grüße, việt 日本語 🎉\n\t\"quoted\" \\ \u{0}";
        let c = Control::Clip { text: text.into() };
        let b = c.encode();
        assert_eq!(Control::decode(&b).unwrap(), c);
        assert!(String::from_utf8(b)
            .unwrap()
            .starts_with(r#"{"t":"clip","text":""#));
    }

    #[test]
    fn app_json_shape() {
        let app = |work| Control::App {
            pkg: "com.android.settings".into(),
            user: 0,
            label: "Settings".into(),
            work,
            icon: String::new(),
        };
        let s = serde_json::to_string(&app(false)).unwrap();
        assert_eq!(
            s,
            r#"{"t":"app","pkg":"com.android.settings","user":0,"label":"Settings","icon":""}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), app(false));
        let s = serde_json::to_string(&app(true)).unwrap();
        assert_eq!(
            s,
            r#"{"t":"app","pkg":"com.android.settings","user":0,"label":"Settings","work":true,"icon":""}"#
        );
        assert_eq!(serde_json::from_str::<Control>(&s).unwrap(), app(true));
    }

    #[test]
    fn catalogue_and_companion_shapes() {
        let cases: Vec<(Control, &str)> = vec![
            (
                Control::AppsEnd { count: 42 },
                r#"{"t":"apps_end","count":42}"#,
            ),
            (
                Control::AppRemoved {
                    pkg: "com.x".into(),
                    user: 10,
                },
                r#"{"t":"app_removed","pkg":"com.x","user":10}"#,
            ),
            (
                Control::Companion {
                    state: CompanionState::Ready,
                    msg: None,
                },
                r#"{"t":"companion","state":"ready"}"#,
            ),
            (
                Control::Companion {
                    state: CompanionState::Unavailable,
                    msg: Some("not installed".into()),
                },
                r#"{"t":"companion","state":"unavailable","msg":"not installed"}"#,
            ),
        ];
        for (c, json) in cases {
            assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
            assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        }
    }

    #[test]
    fn status_report_companion_is_optional() {
        let mut r = StatusReport {
            state: SessionState::Ready,
            serial: None,
            helper: None,
            windows: vec![],
            companion: None,
            phones: vec![],
        };
        let v1 =
            r#"{"t":"status_report","state":"ready","serial":null,"helper":null,"windows":[]}"#;
        assert_eq!(
            String::from_utf8(Control::StatusReport(r.clone()).encode()).unwrap(),
            v1
        );
        assert_eq!(
            Control::decode(v1.as_bytes()).unwrap(),
            Control::StatusReport(r.clone())
        );
        r.companion = Some(CompanionState::Unavailable);
        let s = String::from_utf8(Control::StatusReport(r.clone()).encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"status_report","state":"ready","serial":null,"helper":null,"windows":[],"companion":"unavailable"}"#
        );
        assert_eq!(
            Control::decode(s.as_bytes()).unwrap(),
            Control::StatusReport(r)
        );
    }

    #[test]
    fn session_state_paused_json() {
        assert_eq!(
            serde_json::to_string(&SessionState::Paused).unwrap(),
            r#""paused""#
        );
        let report = Control::StatusReport(StatusReport {
            state: SessionState::Paused,
            serial: Some("20e9318".into()),
            helper: None,
            windows: vec![],
            companion: None,
            phones: vec![],
        });
        let json = r#"{"t":"status_report","state":"paused","serial":"20e9318","helper":null,"windows":[]}"#;
        assert_eq!(String::from_utf8(report.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), report);
    }

    #[test]
    fn daemon_cmd_json_shape() {
        for (cmd, json) in [
            (DaemonCmd::Connect, r#"{"t":"daemon","cmd":"connect"}"#),
            (
                DaemonCmd::Disconnect,
                r#"{"t":"daemon","cmd":"disconnect"}"#,
            ),
        ] {
            let c = Control::Daemon { cmd, serial: None };
            assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
            assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        }
        assert!(Control::decode(br#"{"t":"daemon","cmd":"quit"}"#).is_err());
        assert!(Control::decode(br#"{"t":"daemon"}"#).is_err());
    }

    fn open_with_phone(phone: Option<&str>) -> Control {
        Control::Open {
            pkg: "com.android.settings".into(),
            user: 0,
            w: 1280,
            h: 800,
            dpi: 160,
            activation_token: None,
            phone: phone.map(str::to_owned),
            sound: true,
            mic: true,
        }
    }

    #[test]
    fn open_without_phone_is_v1_bytes() {
        let v1 = r#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160}"#;
        assert_eq!(open_with_phone(None).encode(), v1.as_bytes());
        assert_eq!(
            Control::decode(v1.as_bytes()).unwrap(),
            open_with_phone(None)
        );
    }

    #[test]
    fn open_phone_json_shape() {
        let c = open_with_phone(Some("ZD222LMDFV"));
        let s = String::from_utf8(c.encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160,"phone":"ZD222LMDFV"}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), c);
    }

    #[test]
    fn daemon_serial_optional() {
        let bare = Control::Daemon {
            cmd: DaemonCmd::Connect,
            serial: None,
        };
        let json = r#"{"t":"daemon","cmd":"connect"}"#;
        assert_eq!(String::from_utf8(bare.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), bare);
        let named = Control::Daemon {
            cmd: DaemonCmd::Connect,
            serial: Some("a".into()),
        };
        let json = r#"{"t":"daemon","cmd":"connect","serial":"a"}"#;
        assert_eq!(String::from_utf8(named.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), named);
    }

    #[test]
    fn status_report_without_phones_is_unchanged() {
        let r = StatusReport {
            state: SessionState::Ready,
            serial: Some("20e9318".into()),
            helper: None,
            windows: vec![],
            companion: None,
            phones: vec![],
        };
        let v1 = r#"{"t":"status_report","state":"ready","serial":"20e9318","helper":null,"windows":[]}"#;
        assert_eq!(
            String::from_utf8(Control::StatusReport(r.clone()).encode()).unwrap(),
            v1
        );
        assert_eq!(
            Control::decode(v1.as_bytes()).unwrap(),
            Control::StatusReport(r.clone())
        );
        let with = StatusReport {
            phones: vec![PhoneReport {
                serial: "a".into(),
                name: Some("Xiaomi 11T Pro".into()),
                state: PhoneState::Ready,
                plugged: true,
                off: false,
                connected_at: Some(42),
                notifications: None,
            }],
            ..r
        };
        let s = String::from_utf8(Control::StatusReport(with.clone()).encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"status_report","state":"ready","serial":"20e9318","helper":null,"windows":[],"phones":[{"serial":"a","name":"Xiaomi 11T Pro","state":"ready","plugged":true,"connected_at":42}]}"#
        );
        assert_eq!(
            Control::decode(s.as_bytes()).unwrap(),
            Control::StatusReport(with)
        );
    }

    #[test]
    fn phone_report_json_shape() {
        let p = PhoneReport {
            serial: "a".into(),
            name: None,
            state: PhoneState::Waiting,
            plugged: true,
            off: false,
            connected_at: None,
            notifications: None,
        };
        let json = r#"{"serial":"a","state":"waiting","plugged":true}"#;
        assert_eq!(serde_json::to_string(&p).unwrap(), json);
        assert_eq!(serde_json::from_str::<PhoneReport>(json).unwrap(), p);
        let off = PhoneReport {
            state: PhoneState::Off,
            plugged: false,
            off: true,
            ..p
        };
        let json = r#"{"serial":"a","state":"off","plugged":false,"off":true}"#;
        assert_eq!(serde_json::to_string(&off).unwrap(), json);
        assert_eq!(serde_json::from_str::<PhoneReport>(json).unwrap(), off);
        for (state, name, live) in [
            (PhoneState::Unplugged, "unplugged", false),
            (PhoneState::Waiting, "waiting", false),
            (PhoneState::Off, "off", false),
            (PhoneState::Starting, "starting", true),
            (PhoneState::Ready, "ready", true),
            (PhoneState::Retrying, "retrying", true),
            (PhoneState::Reconnecting, "reconnecting", true),
            (PhoneState::Undoing, "undoing", false),
        ] {
            assert_eq!(
                serde_json::to_string(&state).unwrap(),
                format!("\"{name}\"")
            );
            assert_eq!(state.is_live(), live, "{name}");
        }
    }

    #[test]
    fn locked_json_shape() {
        for (reason, json) in [
            (
                LockReason::Clipboard,
                r#"{"t":"locked","reason":"clipboard"}"#,
            ),
            (LockReason::Open, r#"{"t":"locked","reason":"open"}"#),
        ] {
            let c = Control::Locked { reason };
            assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
            assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        }
        assert!(Control::decode(br#"{"t":"locked","reason":"pattern"}"#).is_err());
        assert_eq!(Control::Unlocked.encode(), br#"{"t":"unlocked"}"#);
        assert_eq!(
            Control::decode(br#"{"t":"unlocked"}"#).unwrap(),
            Control::Unlocked
        );
        let unlock = Control::Unlock {
            pin: SecretPin::new("1234".into()),
        };
        let s = String::from_utf8(unlock.encode()).unwrap();
        assert_eq!(s, r#"{"t":"unlock","pin":"1234"}"#);
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), unlock);
    }

    #[test]
    fn locked_session_json_shape() {
        let c = Control::Locked {
            reason: LockReason::Session,
        };
        let json = r#"{"t":"locked","reason":"session"}"#;
        assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
    }

    #[test]
    fn unlock_result_json_shape() {
        let ok = Control::UnlockResult {
            ok: true,
            reason: None,
        };
        let json = r#"{"t":"unlock_result","ok":true}"#;
        assert_eq!(String::from_utf8(ok.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), ok);
        let failed = Control::UnlockResult {
            ok: false,
            reason: Some("lock screen not reached".into()),
        };
        let json = r#"{"t":"unlock_result","ok":false,"reason":"lock screen not reached"}"#;
        assert_eq!(String::from_utf8(failed.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), failed);
    }

    /// The PIN must never reach a log through `{:?}` (tracing's `?field`, assert messages).
    #[test]
    fn unlock_debug_is_redacted() {
        let c = Control::Unlock {
            pin: SecretPin::new("975310".into()),
        };
        let d = format!("{c:?}");
        assert_eq!(d, "Unlock { pin: SecretPin(<redacted>) }");
        let no_digits = |s: String| !s.chars().any(|c| c.is_ascii_digit());
        assert!(no_digits(d));
        assert!(no_digits(format!("{c:#?}")));
        assert!(no_digits(format!("{:?}", Some(&c))));
        assert!(no_digits(format!("{:#?}", Some(&c))));
        if let Control::Unlock { pin } = &c {
            assert_eq!(pin.expose(), "975310");
        }
        // Every other variant keeps the derived format.
        assert_eq!(
            format!("{:?}", Control::Clip { text: "x".into() }),
            r#"Clip { text: "x" }"#
        );
        assert_eq!(format!("{:?}", Control::Bye), "Bye");
        assert_eq!(
            format!(
                "{:?}",
                Control::Locked {
                    reason: LockReason::Open
                }
            ),
            "Locked { reason: Open }"
        );
        assert_eq!(
            format!(
                "{:?}",
                Control::UnlockResult {
                    ok: false,
                    reason: None
                }
            ),
            "UnlockResult { ok: false, reason: None }"
        );
        assert_eq!(
            format!(
                "{:?}",
                Control::Daemon {
                    cmd: DaemonCmd::Connect,
                    serial: None,
                }
            ),
            "Daemon { cmd: Connect, serial: None }"
        );
        assert_eq!(
            format!(
                "{:?}",
                Control::StatusReport(StatusReport {
                    state: SessionState::Idle,
                    serial: None,
                    helper: None,
                    windows: vec![],
                    companion: None,
                    phones: vec![],
                })
            ),
            "StatusReport(StatusReport { state: Idle, serial: None, helper: None, windows: [], companion: None, phones: [] })"
        );
        assert_eq!(
            format!("{:?}", Control::error("boom")),
            r#"Error { msg: "boom", code: None, version: None }"#
        );
        assert_eq!(format!("{:?}", Control::Close), "Close");
        assert_eq!(
            format!("{:#?}", Control::Resized { w: 1, h: 2 }),
            "Resized {\n    w: 1,\n    h: 2,\n}"
        );
    }

    const K: &str = "0123456789abcdef0123456789abcdef";

    fn notif(silent: bool) -> Control {
        Control::Notif {
            key: K.into(),
            pkg: "com.example.chat".into(),
            user: 0,
            title: NotifText::new("Synthetic title".into()),
            text: NotifText::new("Synthetic text body".into()),
            when: 1_794_960_000_000,
            silent,
        }
    }

    /// Titles and texts must never reach a log through `{:?}` (tracing's `?field`, asserts).
    #[test]
    fn notif_text_debug_is_redacted() {
        let c = notif(false);
        for d in [
            format!("{c:?}"),
            format!("{c:#?}"),
            format!("{:?}", Some(&c)),
        ] {
            assert!(!d.contains("Synthetic title"), "title leaked");
            assert!(!d.contains("Synthetic text"), "text leaked");
            assert!(d.contains("15 bytes"), "names the title's size");
            assert!(d.contains("19 bytes"), "names the text's size");
        }
        let t = NotifText::new("Synthetic title".into());
        assert_eq!(format!("{t:?}"), "NotifText(15 bytes)");
        assert_eq!(t.expose(), "Synthetic title");
        assert_eq!(t.len(), 15);
        assert!(!t.is_empty());
        assert!(NotifText::new(String::new()).is_empty());
    }

    #[test]
    fn notif_silent_omitted_when_false() {
        let s = String::from_utf8(notif(false).encode()).unwrap();
        assert!(!s.contains("silent"), "{s}");
        assert_eq!(
            s,
            r#"{"t":"notif","key":"0123456789abcdef0123456789abcdef","pkg":"com.example.chat","user":0,"title":"Synthetic title","text":"Synthetic text body","when":1794960000000}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), notif(false));
        let loud = String::from_utf8(notif(true).encode()).unwrap();
        assert!(loud.ends_with(r#","silent":true}"#), "{loud}");
        assert_eq!(Control::decode(loud.as_bytes()).unwrap(), notif(true));
    }

    #[test]
    fn hello_notifications_omitted_when_true() {
        let all_true = Control::Hello {
            version: 1,
            token: "t".into(),
            keyboard: true,
            screen_off: true,
            notifications: true,
        };
        let v1 = r#"{"t":"hello","version":1,"token":"t"}"#;
        assert_eq!(all_true.encode(), v1.as_bytes());
        assert!(matches!(
            Control::decode(v1.as_bytes()).unwrap(),
            Control::Hello {
                notifications: true,
                ..
            }
        ));
        let off = Control::Hello {
            version: 1,
            token: "t".into(),
            keyboard: true,
            screen_off: true,
            notifications: false,
        };
        let s = String::from_utf8(off.encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"hello","version":1,"token":"t","notifications":false}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), off);
    }

    #[test]
    fn valid_notif_key_accepts_32_lower_hex_only() {
        assert_eq!(NOTIF_KEY_LEN, 32);
        assert!(valid_notif_key(K));
        assert!(!valid_notif_key(&K[..31]));
        assert!(!valid_notif_key(&format!("{K}0")));
        assert!(!valid_notif_key(&K.to_uppercase()));
        assert!(!valid_notif_key(&format!("g{}", &K[1..])));
        assert!(!valid_notif_key(""));
    }

    #[test]
    fn phone_report_without_notifications_is_unchanged() {
        let p = PhoneReport {
            serial: "a".into(),
            name: None,
            state: PhoneState::Ready,
            plugged: true,
            off: false,
            connected_at: None,
            notifications: None,
        };
        let json = r#"{"serial":"a","state":"ready","plugged":true}"#;
        assert_eq!(serde_json::to_string(&p).unwrap(), json);
        assert_eq!(serde_json::from_str::<PhoneReport>(json).unwrap(), p);
        let with = PhoneReport {
            notifications: Some(NotifStatus {
                state: CompanionState::Unavailable,
                msg: Some("notification access not granted".into()),
            }),
            ..p
        };
        let json = r#"{"serial":"a","state":"ready","plugged":true,"notifications":{"state":"unavailable","msg":"notification access not granted"}}"#;
        assert_eq!(serde_json::to_string(&with).unwrap(), json);
        assert_eq!(serde_json::from_str::<PhoneReport>(json).unwrap(), with);
        let ready = NotifStatus {
            state: CompanionState::Ready,
            msg: None,
        };
        assert_eq!(
            serde_json::to_string(&ready).unwrap(),
            r#"{"state":"ready"}"#
        );
    }

    #[test]
    fn pause_and_resume_roundtrip() {
        assert_eq!(Control::Pause.encode(), br#"{"t":"pause"}"#);
        assert_eq!(Control::Resume.encode(), br#"{"t":"resume"}"#);
        assert_eq!(Control::decode(br#"{"t":"pause"}"#).unwrap(), Control::Pause);
        assert_eq!(
            Control::decode(br#"{"t":"resume"}"#).unwrap(),
            Control::Resume
        );
        assert_eq!(
            Control::decode(br#"{"t":"pause","x":1}"#).unwrap(),
            Control::Pause
        );
    }

    #[test]
    fn video_paused_is_omitted_when_false() {
        let before = r#"{"t":"status_report","state":"ready","serial":"20e9318","helper":"ab12","windows":[{"id":1,"pkg":"com.android.settings","user":0}]}"#;
        let report = Control::StatusReport(StatusReport {
            state: SessionState::Ready,
            serial: Some("20e9318".into()),
            helper: Some("ab12".into()),
            windows: vec![WindowInfo {
                id: 1,
                pkg: "com.android.settings".into(),
                user: 0,
                phone: None,
                audio: None,
                video_paused: false,
            }],
            companion: None,
            phones: vec![],
        });
        assert_eq!(String::from_utf8(report.encode()).unwrap(), before);
        // A report without the key decodes as not paused.
        assert_eq!(Control::decode(before.as_bytes()).unwrap(), report);
        let paused = WindowInfo {
            id: 2,
            pkg: "com.x".into(),
            user: 0,
            phone: None,
            audio: None,
            video_paused: true,
        };
        let paused_json = r#"{"id":2,"pkg":"com.x","user":0,"video_paused":true}"#;
        assert_eq!(serde_json::to_string(&paused).unwrap(), paused_json);
        assert_eq!(
            serde_json::from_str::<WindowInfo>(paused_json).unwrap(),
            paused
        );
    }

    #[test]
    fn blur_is_its_own_type() {
        assert_eq!(Control::Blur.encode(), br#"{"t":"blur"}"#);
        assert_eq!(Control::decode(br#"{"t":"blur"}"#).unwrap(), Control::Blur);
    }

    #[test]
    fn notif_removed_open_state_shapes() {
        let cases: Vec<(Control, String)> = vec![
            (
                Control::NotifRemoved { key: K.into() },
                format!(r#"{{"t":"notif_removed","key":"{K}"}}"#),
            ),
            (
                Control::NotifOpen {
                    key: K.into(),
                    win: 3,
                },
                format!(r#"{{"t":"notif_open","key":"{K}","win":3}}"#),
            ),
            (
                Control::NotifState {
                    state: CompanionState::Ready,
                    msg: None,
                },
                r#"{"t":"notif_state","state":"ready"}"#.to_owned(),
            ),
            (
                Control::NotifState {
                    state: CompanionState::Unavailable,
                    msg: Some("companion unavailable".into()),
                },
                r#"{"t":"notif_state","state":"unavailable","msg":"companion unavailable"}"#
                    .to_owned(),
            ),
        ];
        for (c, json) in cases {
            assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
            assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        }
    }

    /// A bad notif frame's decode error names its size only, never its title or text.
    #[test]
    fn notif_decode_error_never_echoes_the_text() {
        let bad = br#"{"t":"notif","key":"k","pkg":"p","user":"Synthetic secret","title":"Synthetic secret","text":"x","when":1}"#;
        let error = Control::decode(bad).unwrap_err().to_string();
        assert!(!error.contains("Synthetic"), "{error}");
        assert!(error.contains(&format!("{} bytes", bad.len())), "{error}");
    }

    #[test]
    fn notif_limits() {
        assert_eq!(MAX_NOTIF_TITLE, 1024);
        assert_eq!(MAX_NOTIF_TEXT, 4096);
    }

    #[test]
    fn text_limits() {
        assert_eq!(MAX_CLIP, 1 << 20);
        assert_eq!(MAX_IME_TEXT, 1 << 16);
        assert_eq!(MAX_ICON, 1 << 20);
        // A maximal clip still fits one frame even if every byte becomes a 6-byte `\u00XX` escape.
        const { assert!(6 * MAX_CLIP + 64 <= MAX_PAYLOAD as usize) };
    }

    #[test]
    fn input_roundtrip() {
        let events = vec![
            InputEvent::Pointer {
                action: PointerAction::HoverMove,
                id: u64::MAX - 3,
                x: 0.25,
                y: 0.75,
                buttons: 1,
                pressure: 0.5,
            },
            InputEvent::Scroll {
                x: 0.5,
                y: 0.125,
                h: -1.0,
                v: 2.5,
            },
            InputEvent::Key {
                action: KeyAction::Up,
                keycode: 66,
                meta: 0x1000,
                repeat: 3,
            },
        ];
        for e in events {
            assert_eq!(InputEvent::decode(&e.encode()).unwrap(), e);
        }
    }

    #[test]
    fn input_layout_and_errors() {
        let k = InputEvent::Key {
            action: KeyAction::Down,
            keycode: 29,
            meta: 1,
            repeat: 0,
        };
        assert_eq!(k.encode(), [3, 0, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 0, 0]);
        assert_eq!(
            InputEvent::Pointer {
                action: PointerAction::Down,
                id: 0,
                x: 0.0,
                y: 0.0,
                buttons: 0,
                pressure: 0.0
            }
            .encode()
            .len(),
            1 + 1 + 8 + 4 + 4 + 4 + 4
        );
        assert_eq!(
            InputEvent::decode(&[9]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            InputEvent::decode(&[3, 0, 0]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            InputEvent::decode(&[]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            InputEvent::decode(&[
                1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ])
            .unwrap_err()
            .kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn video_flags_roundtrip() {
        for (config, key) in [(false, false), (true, false), (false, true), (true, true)] {
            let p = VideoPacket {
                pts_us: 0x0102_0304_0506_0708,
                config,
                key,
                data: vec![0, 0, 0, 1, 0x65],
            };
            let b = p.encode();
            assert_eq!(b[8], (config as u8) | ((key as u8) << 1));
            assert_eq!(VideoPacket::decode(&b).unwrap(), p);
        }
        assert_eq!(
            VideoPacket::decode(&[0; 8]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }

    #[tokio::test]
    async fn async_frame_roundtrip() {
        let mut buf = Vec::new();
        for f in frames() {
            write_frame_async(&mut buf, &f).await.unwrap();
        }
        let mut sync_buf = Vec::new();
        for f in frames() {
            write_frame(&mut sync_buf, &f).unwrap();
        }
        assert_eq!(buf, sync_buf);
        let mut r = &buf[..];
        for f in frames() {
            assert_eq!(read_frame_async(&mut r).await.unwrap(), Some(f));
        }
        assert_eq!(read_frame_async(&mut r).await.unwrap(), None);
        let mut t: &[u8] = &[0, 0, 0, 10, 1, 0, 0];
        assert_eq!(
            read_frame_async(&mut t).await.unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
    }

    // -----------------------------------------------------------------------------------------
    // Agent, element-tree and screenshot messages

    const SECRET: &str = "zq7-agent-secret-5813";

    fn secret_node() -> UiNode {
        UiNode {
            i: 1,
            p: 0,
            c: SECRET.into(),
            t: Some(UiText::new(SECRET.into())),
            d: Some(UiText::new(SECRET.into())),
            r: Some(SECRET.into()),
            b: [24, 96, 696, 160],
            f: "cn".into(),
        }
    }

    fn all_calls() -> Vec<AgentCall> {
        vec![
            AgentCall::ListPhones,
            AgentCall::Connect {
                serial: "20e9318".into(),
            },
            AgentCall::Disconnect {
                serial: "ZD222LMDFV".into(),
            },
            AgentCall::ListApps {
                serial: "20e9318".into(),
            },
            AgentCall::OpenApp {
                serial: "ZD222LMDFV".into(),
                pkg: "com.android.settings".into(),
                user: None,
            },
            AgentCall::OpenApp {
                serial: "ZD222LMDFV".into(),
                pkg: "com.android.settings".into(),
                user: Some(10),
            },
            AgentCall::CloseWindow { win: 3 },
            AgentCall::ListWindows { serial: None },
            AgentCall::ListWindows {
                serial: Some("20e9318".into()),
            },
            AgentCall::ReadTree { win: 3 },
            AgentCall::Screenshot { win: 3 },
            AgentCall::Tap {
                win: 3,
                x: 360,
                y: 512,
                size: None,
            },
            AgentCall::Tap {
                win: 3,
                x: -1,
                y: 512,
                size: Some([720, 1440]),
            },
            AgentCall::LongPress {
                win: 3,
                x: 1,
                y: 2,
                ms: 2000,
                size: Some([720, 1440]),
            },
            AgentCall::Swipe {
                win: 3,
                x1: 1,
                y1: 2,
                x2: 3,
                y2: 4,
                ms: 300,
                size: None,
            },
            AgentCall::Scroll {
                win: 3,
                x: 5,
                y: 6,
                dx: 0,
                dy: -3,
                size: None,
            },
            AgentCall::Key {
                win: 3,
                keycode: 66,
            },
            AgentCall::Type {
                win: 3,
                text: UiText::new("Lantern test ✓ \"q\"".into()),
            },
        ]
    }

    fn all_results() -> Vec<AgentResult> {
        vec![
            AgentResult::Phones {
                phones: vec![AgentPhone {
                    serial: "20e9318".into(),
                    name: Some("Xiaomi 11T Pro".into()),
                    state: PhoneState::Ready,
                    locked: false,
                    windows: vec![1, 3],
                }],
            },
            AgentResult::Queued,
            AgentResult::Apps {
                serial: "ZD222LMDFV".into(),
                synced: true,
                apps: vec![AgentApp {
                    pkg: "com.android.settings".into(),
                    user: 10,
                    label: "Settings".into(),
                    work: true,
                }],
            },
            AgentResult::Opened {
                win: 3,
                reused: true,
            },
            AgentResult::Closed { win: 3 },
            AgentResult::Windows {
                windows: vec![AgentWindow {
                    win: 3,
                    serial: "20e9318".into(),
                    pkg: "com.android.settings".into(),
                    user: 0,
                    label: None,
                    w: 720,
                    h: 1440,
                    opened: true,
                }],
            },
            AgentResult::Tree {
                win: 3,
                w: 720,
                h: 1440,
                nodes: vec![
                    UiNode {
                        i: 0,
                        p: -1,
                        c: "android.widget.FrameLayout".into(),
                        t: None,
                        d: None,
                        r: None,
                        b: [0, 0, 720, 1440],
                        f: "n".into(),
                    },
                    secret_node(),
                ],
                truncated: true,
            },
            AgentResult::Shot {
                win: 3,
                w: 720,
                h: 1440,
                scale: 2,
                png: ShotPng::new("iVBORw0KGgo=".into()),
            },
            AgentResult::Done {
                win: 3,
                w: 720,
                h: 1440,
            },
        ]
    }

    #[test]
    fn agent_types_roundtrip() {
        for call in all_calls() {
            let c = Control::AgentCall { id: 7, call };
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        for ok in all_results() {
            let c = Control::AgentReply {
                id: 7,
                ok: Some(ok),
                err: None,
            };
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        let err = Control::AgentReply {
            id: 8,
            ok: None,
            err: Some(AgentError::new(code::BUSY, "busy")),
        };
        let s = String::from_utf8(err.encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"agent_reply","id":8,"err":{"code":"busy","msg":"busy"}}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), err);
        for c in [
            Control::Agent,
            Control::UiTree { id: 41, win: 3 },
            Control::Shot { id: 42 },
        ] {
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        // Amendment 21: `ui_type_result` without error and code is `done`.
        let done = Control::UiTypeResult {
            id: 43,
            win: 3,
            error: None,
            code: None,
        };
        let s = String::from_utf8(done.encode()).unwrap();
        assert_eq!(s, r#"{"t":"ui_type_result","id":43,"win":3}"#);
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), done);
        assert_eq!(
            (code::NO_FIELD, code::NOT_APPLIED, code::STALE),
            ("no_field", "not_applied", "stale")
        );

        let tap = serde_json::to_string(&AgentCall::Tap {
            win: 3,
            x: 360,
            y: 512,
            size: None,
        })
        .unwrap();
        assert_eq!(tap, r#"{"op":"tap","win":3,"x":360,"y":512}"#);
        assert!(!tap.contains("size"));
        let open = serde_json::to_string(&AgentCall::OpenApp {
            serial: "s".into(),
            pkg: "p".into(),
            user: None,
        })
        .unwrap();
        assert_eq!(open, r#"{"op":"open_app","serial":"s","pkg":"p"}"#);
        assert!(!open.contains("user"));
        assert_eq!(
            serde_json::to_string(&AgentCall::ListWindows { serial: None }).unwrap(),
            r#"{"op":"list_windows"}"#
        );
        // An absent `scale` decodes as 1.
        assert_eq!(
            Control::decode(br#"{"t":"shot_result","id":1,"w":2,"h":3}"#).unwrap(),
            Control::ShotResult {
                id: 1,
                w: 2,
                h: 3,
                scale: 1,
                png: None,
                error: None,
                code: None,
            }
        );
        // `t`/`d`/`r` are omitted when `None`, `truncated` when false.
        let bare = UiNode {
            i: 0,
            p: -1,
            c: "c".into(),
            t: None,
            d: None,
            r: None,
            b: [0, 0, 1, 1],
            f: String::new(),
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"i":0,"p":-1,"c":"c","b":[0,0,1,1],"f":""}"#
        );
        assert_eq!(
            String::from_utf8(
                Control::UiTreeResult {
                    id: 1,
                    win: 2,
                    w: 3,
                    h: 4,
                    nodes: None,
                    truncated: false,
                    error: Some("ui unavailable".into()),
                    code: Some(code::UI_UNAVAILABLE.into()),
                }
                .encode()
            )
            .unwrap(),
            r#"{"t":"ui_tree_result","id":1,"win":2,"w":3,"h":4,"error":"ui unavailable","code":"ui_unavailable"}"#
        );
    }

    #[test]
    fn redacting_debug() {
        let cases = vec![
            Control::AgentCall {
                id: 7,
                call: AgentCall::Type {
                    win: 3,
                    text: UiText::new(SECRET.into()),
                },
            },
            Control::UiType {
                id: 43,
                win: 3,
                text: UiText::new(SECRET.into()),
            },
            Control::UiTreeResult {
                id: 41,
                win: 3,
                w: 720,
                h: 1440,
                nodes: Some(UiTreeJson::new(
                    serde_json::to_string(&vec![secret_node()]).unwrap(),
                )),
                truncated: false,
                error: None,
                code: None,
            },
            Control::AgentReply {
                id: 7,
                ok: Some(AgentResult::Tree {
                    win: 3,
                    w: 720,
                    h: 1440,
                    nodes: vec![secret_node()],
                    truncated: false,
                }),
                err: None,
            },
            Control::ShotResult {
                id: 42,
                w: 720,
                h: 1440,
                scale: 1,
                png: Some(ShotPng::new(SECRET.into())),
                error: None,
                code: None,
            },
            Control::AgentReply {
                id: 7,
                ok: Some(AgentResult::Shot {
                    win: 3,
                    w: 720,
                    h: 1440,
                    scale: 1,
                    png: ShotPng::new(SECRET.into()),
                }),
                err: None,
            },
        ];
        for c in &cases {
            for d in [format!("{c:?}"), format!("{c:#?}")] {
                assert!(!d.contains(SECRET), "secret leaked through Debug");
                assert!(!d.contains("5813"), "secret leaked through Debug");
            }
        }
        assert_eq!(
            format!("{:?}", UiText::new(SECRET.into())),
            "UiText(21 bytes)"
        );
        assert_eq!(
            format!("{:?}", UiTreeJson::new(SECRET.into())),
            "UiTreeJson(21 bytes)"
        );
        assert_eq!(
            format!("{:?}", ShotPng::new(SECRET.into())),
            "ShotPng(21 bytes)"
        );
        let d = format!("{:?}", secret_node());
        assert!(d.contains("24, 96, 696, 160"), "bounds are printed: {d}");
        assert!(d.contains("cn"), "flags are printed: {d}");
    }

    #[test]
    fn decode_error_quotes_nothing() {
        let full = Control::AgentCall {
            id: 7,
            call: AgentCall::Type {
                win: 3,
                text: UiText::new(SECRET.into()),
            },
        }
        .encode();
        let cut = &full[..full.len() - 3];
        let wrong =
            format!(r#"{{"t":"agent_call","id":7,"call":{{"op":"tap","win":"{SECRET}"}}}}"#);
        let wrong_op = format!(r#"{{"t":"agent_call","id":7,"call":{{"op":"{SECRET}"}}}}"#);
        for bad in [cut, wrong.as_bytes(), wrong_op.as_bytes()] {
            let error = Control::decode(bad).unwrap_err().to_string();
            assert!(!error.contains(SECRET), "{error}");
            assert!(!error.contains("zq7"), "{error}");
        }
    }

    #[test]
    fn ui_tree_result_fits_max_payload() {
        // The worst case for escaping: every byte of the list is one that JSON escapes again.
        let nodes: String = "\"\\/".repeat(MAX_UI_TREE / 3 + 1)[..MAX_UI_TREE].to_owned();
        assert_eq!(nodes.len(), MAX_UI_TREE);
        let c = Control::UiTreeResult {
            id: u64::MAX,
            win: u32::MAX,
            w: u32::MAX,
            h: u32::MAX,
            nodes: Some(UiTreeJson::new(nodes)),
            truncated: true,
            error: None,
            code: None,
        };
        assert!(c.encode().len() <= MAX_PAYLOAD as usize);
        // Android's org.json also escapes `/`: the Java side's bound is twice the list.
        const { assert!(2 * MAX_UI_TREE + 4096 <= MAX_PAYLOAD as usize) };
    }

    #[test]
    fn agent_caps() {
        assert_eq!(MAX_UI_NODES, 2000);
        assert_eq!(MAX_UI_TEXT, 1024);
        assert_eq!(MAX_UI_TREE, 3 << 20);
        assert_eq!(MAX_SHOT_PNG, 5 << 20);
        assert_eq!(MAX_KEYCODE, 316);
        // A maximal PNG's base64 stays under one frame.
        const { assert!(MAX_SHOT_PNG.div_ceil(3) * 4 + 4096 <= MAX_PAYLOAD as usize) };
    }

    // -----------------------------------------------------------------------------------------
    // Plan 8b: lock read, agent clipboard and notifications

    fn secret_notif() -> AgentNotif {
        AgentNotif {
            key: "0123456789abcdef0123456789abcdef".into(),
            pkg: "com.example.chat".into(),
            user: 0,
            label: None,
            title: NotifText::new(SECRET.into()),
            text: NotifText::new(SECRET.into()),
            when: 1_794_960_000_000,
        }
    }

    fn all_calls_8b() -> Vec<AgentCall> {
        vec![
            AgentCall::Unlock {
                serial: "ZD222LMDFV".into(),
            },
            AgentCall::ReadClip {
                serial: "20e9318".into(),
            },
            AgentCall::WriteClip {
                serial: "20e9318".into(),
                text: ClipText::new("Lantern test ✓ \"q\"".into()),
            },
            AgentCall::ListNotifs {
                serial: "20e9318".into(),
            },
            AgentCall::OpenNotif {
                serial: "20e9318".into(),
                key: "0123456789abcdef0123456789abcdef".into(),
            },
        ]
    }

    fn all_results_8b() -> Vec<AgentResult> {
        let mut labelled = secret_notif();
        labelled.label = Some("Settings".into());
        vec![
            AgentResult::Unlock {
                serial: "ZD222LMDFV".into(),
                outcome: UnlockOutcome::Waiting,
                detail: Some(unlock_detail::NO_SAVED_PIN.into()),
            },
            AgentResult::Unlock {
                serial: "ZD222LMDFV".into(),
                outcome: UnlockOutcome::Unlocked,
                detail: None,
            },
            AgentResult::Unlock {
                serial: "20e9318".into(),
                outcome: UnlockOutcome::AlreadyUnlocked,
                detail: None,
            },
            AgentResult::Clip {
                serial: "20e9318".into(),
                text: Some(ClipText::new("Lantern test ✓ \"q\"".into())),
                sensitive: true,
            },
            AgentResult::Clip {
                serial: "20e9318".into(),
                text: None,
                sensitive: false,
            },
            AgentResult::ClipWritten {
                serial: "20e9318".into(),
            },
            AgentResult::Notifs {
                serial: "20e9318".into(),
                notifs: vec![secret_notif(), labelled],
            },
        ]
    }

    #[test]
    fn agent_types_roundtrip_8b() {
        for call in all_calls_8b() {
            let c = Control::AgentCall { id: 7, call };
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        for ok in all_results_8b() {
            let c = Control::AgentReply {
                id: 7,
                ok: Some(ok),
                err: None,
            };
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        let ops: Vec<String> = all_calls_8b()
            .iter()
            .map(|c| {
                serde_json::to_value(c).unwrap()["op"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            ops,
            [
                "unlock",
                "read_clip",
                "write_clip",
                "list_notifs",
                "open_notif"
            ]
        );

        let unlock = serde_json::to_string(&AgentResult::Unlock {
            serial: "s".into(),
            outcome: UnlockOutcome::AlreadyUnlocked,
            detail: None,
        })
        .unwrap();
        assert_eq!(
            unlock,
            r#"{"op":"unlock","serial":"s","outcome":"already_unlocked"}"#
        );
        assert!(!unlock.contains("detail"));
        let clip = serde_json::to_string(&AgentResult::Clip {
            serial: "s".into(),
            text: None,
            sensitive: false,
        })
        .unwrap();
        assert_eq!(clip, r#"{"op":"clip","serial":"s","sensitive":false}"#);
        assert!(!clip.contains("text"));
        assert_eq!(
            serde_json::to_string(&AgentResult::ClipWritten { serial: "s".into() }).unwrap(),
            r#"{"op":"clip_written","serial":"s"}"#
        );
        let mut n = secret_notif();
        n.title = NotifText::new("t".into());
        n.text = NotifText::new("x".into());
        assert_eq!(
            serde_json::to_string(&n).unwrap(),
            r#"{"key":"0123456789abcdef0123456789abcdef","pkg":"com.example.chat","user":0,"title":"t","text":"x","when":1794960000000}"#
        );

        let bare = Control::ClipResult {
            id: 52,
            text: None,
            sensitive: false,
            code: None,
            error: None,
        };
        let s = String::from_utf8(bare.encode()).unwrap();
        assert_eq!(s, r#"{"t":"clip_result","id":52}"#);
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), bare);
        for c in [
            Control::LockQuery { id: 51 },
            Control::LockState {
                id: 51,
                state: LockRead::Unknown,
            },
            Control::ClipRead { id: 52 },
            Control::ClipWrite {
                id: 53,
                text: ClipText::new("Lantern test".into()),
            },
            Control::ClipResult {
                id: 53,
                text: None,
                sensitive: false,
                code: Some(code::STALE.into()),
                error: Some("stale".into()),
            },
        ] {
            assert_eq!(Control::decode(&c.encode()).unwrap(), c);
        }
        assert_eq!(
            Control::LockQuery { id: 1 }.encode(),
            br#"{"t":"lock_query","id":1}"#
        );
        for (state, s) in [
            (LockRead::Locked, "locked"),
            (LockRead::Unlocked, "unlocked"),
            (LockRead::Unknown, "unknown"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), s);
        }
        for (outcome, s) in [
            (UnlockOutcome::Unlocked, "unlocked"),
            (UnlockOutcome::AlreadyUnlocked, "already_unlocked"),
            (UnlockOutcome::Waiting, "waiting"),
        ] {
            assert_eq!(serde_json::to_value(outcome).unwrap(), s);
        }
        assert_eq!(
            [
                code::LOCK_UNKNOWN,
                code::UNLOCK_UNAVAILABLE,
                code::CLIP_UNAVAILABLE,
                code::NOTIFS_OFF,
                code::NOTIFS_UNAVAILABLE,
                code::NO_NOTIFICATION,
            ],
            [
                "lock_unknown",
                "unlock_unavailable",
                "clip_unavailable",
                "notifs_off",
                "notifs_unavailable",
                "no_notification",
            ]
        );
    }

    #[test]
    fn lock_reason_agent_roundtrip() {
        for (reason, s) in [
            (LockReason::Agent, "agent"),
            (LockReason::Clipboard, "clipboard"),
            (LockReason::Open, "open"),
            (LockReason::Session, "session"),
        ] {
            let json = format!(r#"{{"t":"locked","reason":"{s}"}}"#);
            let c = Control::Locked { reason };
            assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
            assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        }
    }

    #[test]
    fn redacting_debug_8b() {
        let cases = vec![
            Control::ClipWrite {
                id: 53,
                text: ClipText::new(SECRET.into()),
            },
            Control::ClipResult {
                id: 52,
                text: Some(ClipText::new(SECRET.into())),
                sensitive: true,
                code: None,
                error: None,
            },
            Control::AgentCall {
                id: 7,
                call: AgentCall::WriteClip {
                    serial: "20e9318".into(),
                    text: ClipText::new(SECRET.into()),
                },
            },
            Control::AgentReply {
                id: 7,
                ok: Some(AgentResult::Clip {
                    serial: "20e9318".into(),
                    text: Some(ClipText::new(SECRET.into())),
                    sensitive: false,
                }),
                err: None,
            },
            Control::AgentReply {
                id: 7,
                ok: Some(AgentResult::Notifs {
                    serial: "20e9318".into(),
                    notifs: vec![secret_notif()],
                }),
                err: None,
            },
        ];
        for c in &cases {
            for d in [format!("{c:?}"), format!("{c:#?}")] {
                assert!(!d.contains(SECRET), "secret leaked through Debug");
                assert!(!d.contains("5813"), "secret leaked through Debug");
            }
        }
        assert_eq!(
            format!("{:?}", ClipText::new(SECRET.into())),
            "ClipText(21 bytes)"
        );
        let t = ClipText::new(SECRET.into());
        assert_eq!((t.expose(), t.len(), t.is_empty()), (SECRET, 21, false));
        assert!(ClipText::new(String::new()).is_empty());
    }

    #[test]
    fn decode_error_quotes_nothing_8b() {
        let write = Control::ClipWrite {
            id: 53,
            text: ClipText::new(SECRET.into()),
        }
        .encode();
        let notifs = Control::AgentReply {
            id: 7,
            ok: Some(AgentResult::Notifs {
                serial: "20e9318".into(),
                notifs: vec![secret_notif()],
            }),
            err: None,
        }
        .encode();
        // Cut inside the secret and right after it.
        let at = |b: &[u8]| {
            b.windows(SECRET.len())
                .position(|w| w == SECRET.as_bytes())
                .unwrap()
        };
        let (w, n) = (at(&write), at(&notifs));
        // serde_json quotes a wrong-typed or unknown string value in its own message.
        let wrong_write = format!(r#"{{"t":"clip_write","id":"{SECRET}","text":"x"}}"#);
        let wrong_notif = String::from_utf8(notifs.clone())
            .unwrap()
            .replace("1794960000000", &format!("\"{SECRET}\""));
        for bad in [
            &write[..w + 10],
            &write[..write.len() - 3],
            &notifs[..n + 10],
            &notifs[..notifs.len() - 3],
            wrong_write.as_bytes(),
            wrong_notif.as_bytes(),
        ] {
            let error = Control::decode(bad).unwrap_err().to_string();
            assert!(!error.contains(SECRET), "{error}");
            assert!(!error.contains("zq7"), "{error}");
            assert!(!error.contains("5813"), "{error}");
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Window audio (frame kind 4, audio_state, recording, open.sound/open.mic, windows[].audio)

    #[test]
    fn audio_kind_roundtrip() {
        let f = Frame {
            kind: Kind::Audio,
            stream: 3,
            payload: vec![9, 8, 7],
        };
        let mut buf = Vec::new();
        write_frame(&mut buf, &f).unwrap();
        assert_eq!(buf[4], 4, "kind byte");
        assert_eq!(read_frame(&mut Cursor::new(buf)).unwrap(), Some(f));
        assert_eq!(Kind::try_from(4).unwrap(), Kind::Audio);
        // Kind 5 is still refused.
        assert!(Kind::try_from(5).is_err());
        let e = read_frame(&mut Cursor::new(vec![0, 0, 0, 5, 5, 0, 0, 0, 0])).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
    }

    fn golden_block() -> AudioBlock {
        AudioBlock {
            pts_us: 1_000_000,
            format: AUDIO_FORMAT,
            samples: vec![1, 0, 2, 0, 255, 255, 0, 128],
        }
    }

    #[test]
    fn audio_block_codec() {
        assert_eq!(AUDIO_FORMAT, 1);
        assert_eq!(AUDIO_BLOCK, 1920);
        assert_eq!(MAX_AUDIO_SAMPLES, 9600);
        let b = golden_block();
        let bytes = b.encode();
        assert_eq!(
            bytes,
            [0, 0, 0, 0, 0, 0x0f, 0x42, 0x40, 1, 1, 0, 2, 0, 255, 255, 0, 128]
        );
        assert_eq!(AudioBlock::decode(&bytes).unwrap(), b);
        let full = AudioBlock {
            pts_us: u64::MAX,
            format: AUDIO_FORMAT,
            samples: vec![7; MAX_AUDIO_SAMPLES],
        };
        assert_eq!(AudioBlock::decode(&full.encode()).unwrap(), full);
        let refuse = |b: &[u8]| {
            let e = AudioBlock::decode(b).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidData);
            e.to_string()
        };
        // Header short, format not 1, empty, not whole stereo frames.
        refuse(&bytes[..8]);
        refuse(&[]);
        let mut two = bytes.clone();
        two[8] = 2;
        assert!(refuse(&two).contains('2'));
        refuse(&bytes[..9]);
        refuse(&bytes[..15]);
        // Over MAX_AUDIO_SAMPLES: the error names the sizes, never a sample.
        let secret = SECRET.as_bytes();
        let mut over = bytes[..9].to_vec();
        over.extend((0..9604).map(|i| secret[i % secret.len()]));
        let e = refuse(&over);
        assert!(e.contains("9600"), "{e}");
        assert!(e.contains("9604"), "{e}");
        assert!(!e.contains("zq7") && !e.contains("5813"), "{e}");
        for x in secret.iter().filter(|x| **x >= 100) {
            assert!(!e.contains(&x.to_string()), "sample {x} in {e}");
        }
    }

    /// Fix round 1 (G4): a frame's `Debug` never prints an audio payload's samples (only their
    /// count), so a stray `?frame` in lanternd can't log a call.
    #[test]
    fn frame_debug_never_prints_audio_samples() {
        let secret = SECRET.as_bytes();
        let mut payload = golden_block().encode()[..9].to_vec();
        payload.extend_from_slice(&secret[..20]);
        let f = Frame {
            kind: Kind::Audio,
            stream: 3,
            payload,
        };
        for text in [format!("{f:?}"), format!("{f:#?}")] {
            assert!(text.contains("29 bytes"), "{text}");
            assert!(!text.contains("zq7") && !text.contains("5813"), "{text}");
            for x in secret[..20].iter().filter(|x| **x >= 100) {
                assert!(!text.contains(&x.to_string()), "sample {x} in {text}");
            }
        }
        assert_eq!(
            format!("{f:?}"),
            "Frame { kind: Audio, stream: 3, payload: 29 bytes }"
        );
        // Other kinds keep their payload in Debug (test messages rely on it).
        let v = Frame {
            kind: Kind::Video,
            stream: 1,
            payload: vec![7, 8],
        };
        assert_eq!(
            format!("{v:?}"),
            "Frame { kind: Video, stream: 1, payload: [7, 8] }"
        );
    }

    #[test]
    fn audio_block_debug_prints_sizes() {
        let mut b = golden_block();
        b.samples = SECRET.as_bytes()[..20].to_vec();
        assert_eq!(
            format!("{b:?}"),
            "AudioBlock { pts_us: 1000000, format: 1, 20 bytes }"
        );
    }

    fn open_audio(sound: bool, mic: bool) -> Control {
        Control::Open {
            pkg: "com.android.settings".into(),
            user: 0,
            w: 1280,
            h: 800,
            dpi: 160,
            activation_token: None,
            phone: None,
            sound,
            mic,
        }
    }

    #[test]
    fn open_audio_fields_are_omitted_when_true() {
        let golden = include_bytes!("../golden/control_open.bin");
        assert_eq!(open_audio(true, true).encode(), &golden[9..]);
        let v1 = r#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160}"#;
        assert_eq!(
            Control::decode(v1.as_bytes()).unwrap(),
            open_audio(true, true)
        );
        let off = open_audio(false, false);
        let s = String::from_utf8(off.encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160,"sound":false,"mic":false}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), off);
        let mic_only = String::from_utf8(open_audio(true, false).encode()).unwrap();
        assert!(
            mic_only.ends_with(r#""dpi":160,"mic":false}"#),
            "{mic_only}"
        );
        assert!(Control::decode(
            br#"{"t":"open","pkg":"p","user":0,"w":1,"h":1,"dpi":1,"sound":1}"#
        )
        .is_err());
    }

    #[test]
    fn audio_state_roundtrip() {
        let c = Control::AudioState {
            sound: AudioOn::On,
            mic: AudioOn::Unavailable,
            sound_msg: None,
            mic_msg: Some("the phone's limit of audio rules is reached".into()),
        };
        let json = r#"{"t":"audio_state","sound":"on","mic":"unavailable","mic_msg":"the phone's limit of audio rules is reached"}"#;
        assert_eq!(String::from_utf8(c.encode()).unwrap(), json);
        assert_eq!(Control::decode(json.as_bytes()).unwrap(), c);
        let both = Control::AudioState {
            sound: AudioOn::Off,
            mic: AudioOn::Pending,
            sound_msg: Some("s".into()),
            mic_msg: None,
        };
        let s = String::from_utf8(both.encode()).unwrap();
        assert_eq!(
            s,
            r#"{"t":"audio_state","sound":"off","mic":"pending","sound_msg":"s"}"#
        );
        assert_eq!(Control::decode(s.as_bytes()).unwrap(), both);
        assert!(Control::decode(br#"{"t":"audio_state","sound":"loud","mic":"on"}"#).is_err());
        let r = Control::Recording { on: true };
        assert_eq!(r.encode(), br#"{"t":"recording","on":true}"#);
        assert_eq!(
            Control::decode(br#"{"t":"recording","on":false}"#).unwrap(),
            Control::Recording { on: false }
        );
        for (e, j) in [
            (EchoState::On, r#""on""#),
            (EchoState::Off, r#""off""#),
            (EchoState::Unavailable, r#""unavailable""#),
        ] {
            assert_eq!(serde_json::to_string(&e).unwrap(), j);
        }
    }

    #[test]
    fn window_audio_is_omitted_when_none() {
        let v1 = r#"{"t":"status_report","state":"ready","serial":"20e9318","helper":"ab12","windows":[{"id":1,"pkg":"com.android.settings","user":0}]}"#;
        let report = Control::StatusReport(StatusReport {
            state: SessionState::Ready,
            serial: Some("20e9318".into()),
            helper: Some("ab12".into()),
            windows: vec![WindowInfo {
                id: 1,
                pkg: "com.android.settings".into(),
                user: 0,
                phone: None,
                audio: None,
            }],
            companion: None,
            phones: vec![],
        });
        assert_eq!(String::from_utf8(report.encode()).unwrap(), v1);
        assert_eq!(Control::decode(v1.as_bytes()).unwrap(), report);
        let mut w = WindowInfo {
            id: 2,
            pkg: "com.x".into(),
            user: 0,
            phone: None,
            audio: Some(WindowAudio {
                sound: AudioHalf {
                    state: AudioOn::On,
                    msg: None,
                },
                mic: AudioHalf {
                    state: AudioOn::Unavailable,
                    msg: Some("m".into()),
                },
                recording: false,
                echo: None,
            }),
        };
        let json = r#"{"id":2,"pkg":"com.x","user":0,"audio":{"sound":{"state":"on"},"mic":{"state":"unavailable","msg":"m"}}}"#;
        assert_eq!(serde_json::to_string(&w).unwrap(), json);
        assert_eq!(serde_json::from_str::<WindowInfo>(json).unwrap(), w);
        let a = w.audio.as_mut().unwrap();
        a.recording = true;
        a.echo = Some(EchoState::On);
        a.mic = AudioHalf {
            state: AudioOn::On,
            msg: None,
        };
        let json = r#"{"id":2,"pkg":"com.x","user":0,"audio":{"sound":{"state":"on"},"mic":{"state":"on"},"recording":true,"echo":"on"}}"#;
        assert_eq!(serde_json::to_string(&w).unwrap(), json);
        assert_eq!(serde_json::from_str::<WindowInfo>(json).unwrap(), w);
    }
}
