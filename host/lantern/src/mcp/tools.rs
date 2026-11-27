//! The MCP tools: their list, argument parsing into [`AgentCall`]s, result rendering, and the
//! tree snapshots that element ids resolve against (Decision 4).
//!
//! Pure: no I/O. A [`ToolError`]'s message names the argument and the type it must have, never
//! the value the client sent; nothing here logs.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use lantern_proto::{
    code, AgentCall, AgentError, AgentNotif, AgentResult, ClipText, UiNode, UiText, UnlockOutcome,
    MAX_IME_TEXT,
};
use serde_json::{json, Map, Value};

use crate::daemon::agent_input::{video_size, MS_ERROR, TAP_MS};
use crate::daemon::ipc::{
    CLIP_LIMIT, CLOSE_LIMIT, LOCK_LIMIT, OPEN_LIMIT, SHOT_LIMIT, TREE_LIMIT, UNLOCK_LIMIT,
};

/// `lantern mcp` waits for lanternd this much longer than lanternd's own limit for the call.
pub const MCP_MARGIN: Duration = Duration::from_secs(5);
/// lanternd's limit for a call that names no other one.
const OTHER_LIMIT: Duration = Duration::from_secs(2);
/// A long press without `ms` (Decision 17: Android's long-press delay can be 1.5 s).
pub const LONG_PRESS_MS: u32 = 2000;
/// A swipe without `ms`.
pub const SWIPE_MS: u32 = 300;
/// A window id this process has not been given on the current connection (Decision 4).
pub const NOT_LISTED: &str = "lanternd restarted or this window was not listed; list windows again";
/// `read_tree`'s note when no element has text or a description.
pub const NO_TEXT_NOTE: &str =
    "the tree has no text; the app may draw its own content: use screenshot";
/// `unlock_phone`'s note with `outcome: waiting`.
pub const WAITING_NOTE: &str = "Lantern has made the lock known: its unlock notice is shown \
    unless the user dismissed it, and the tray's Unlock row remains. The user unlocks the phone. \
    Call unlock_phone again to check.";

/// `press_key`'s key names and their Android keycodes.
pub const KEYS: [(&str, u32); 16] = [
    ("back", 4),
    ("enter", 66),
    ("tab", 61),
    ("escape", 111),
    ("backspace", 67),
    ("delete", 112),
    ("up", 19),
    ("down", 20),
    ("left", 21),
    ("right", 22),
    ("space", 62),
    ("page_up", 92),
    ("page_down", 93),
    ("move_home", 122),
    ("move_end", 123),
    ("menu", 82),
];

/// Element flags, one letter each in [`UiNode::f`], and their names in `read_tree`.
const FLAGS: [(char, &str); 10] = [
    ('c', "clickable"),
    ('l', "long_clickable"),
    ('f', "focusable"),
    ('F', "focused"),
    ('e', "editable"),
    ('k', "checked"),
    ('n', "enabled"),
    ('s', "scrollable"),
    ('S', "selected"),
    ('p', "password"),
];

/// One tree as `read_tree` returned it: snapshot `n` of a `w`×`h` window.
pub struct Snapshot {
    pub n: u64,
    pub w: u32,
    pub h: u32,
    pub nodes: Vec<UiNode>,
}

/// Per `lantern mcp` process: the next snapshot number (from 1), each window's latest snapshot,
/// and the window ids lanternd returned on the current connection (`generation`). A new
/// connection clears both (lanternd's window ids restart with each run).
pub struct Snapshots {
    pub next: u64,
    pub latest: HashMap<u32, Snapshot>,
    pub known: HashSet<u32>,
    pub generation: u64,
}

impl Default for Snapshots {
    fn default() -> Self {
        Snapshots {
            next: 1,
            latest: HashMap::new(),
            known: HashSet::new(),
            generation: 0,
        }
    }
}

impl Snapshots {
    /// Notes that lanternd is (or was) reached on connection `generation`. A newer one clears
    /// every snapshot and window id. Returns whether `generation` is the current one (false for
    /// an older connection's result, which must teach nothing).
    pub fn observe(&mut self, generation: u64) -> bool {
        if generation > self.generation {
            self.generation = generation;
            self.latest.clear();
            self.known.clear();
        }
        generation == self.generation
    }

    /// Remembers the window ids a result of the current connection names.
    fn learn(&mut self, result: &AgentResult) {
        match result {
            AgentResult::Opened { win, .. } => {
                self.known.insert(*win);
            }
            AgentResult::Windows { windows } => self.known.extend(windows.iter().map(|w| w.win)),
            AgentResult::Phones { phones } => {
                self.known
                    .extend(phones.iter().flat_map(|p| p.windows.iter().copied()));
            }
            AgentResult::Closed { win } => {
                self.known.remove(win);
                self.latest.remove(win);
            }
            _ => {}
        }
    }
}

/// Why a `tools/call` was not sent to lanternd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    /// No such tool: a JSON-RPC `-32602` error, not a tool result.
    UnknownTool,
    /// Answered as a tool result with `isError: true`.
    Refused(AgentError),
}

fn bad(msg: impl Into<String>) -> ToolError {
    ToolError::Refused(AgentError::new(code::BAD_REQUEST, msg))
}

fn refused(code: &str, msg: impl Into<String>) -> ToolError {
    ToolError::Refused(AgentError::new(code, msg))
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
}

/// Every tool with its name, description and input schema.
pub fn list() -> Value {
    let serial = json!({"type": "string", "description": "the phone's serial (list_phones)"});
    let window = json!({"type": "integer", "minimum": 0,
                        "description": "a window id from list_windows, list_phones or open_app"});
    let element = json!({"type": "string",
                         "description": "an element id \"<snapshot>:<index>\" from this window's latest read_tree"});
    let x = json!({"type": "integer", "description": "window pixels from the left"});
    let y = json!({"type": "integer", "description": "window pixels from the top"});
    let point = json!({"oneOf": [
        {"type": "string", "description": "an element id from the latest read_tree"},
        {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2,
         "description": "[x, y] in window pixels"}]});
    let ms = |default: u32| {
        json!({"type": "integer", "minimum": 10, "maximum": 5000,
               "description": format!("duration in milliseconds (default {default})")})
    };
    let key_names: Vec<&str> = KEYS.iter().map(|(n, _)| *n).collect();
    json!([
        tool(
            "list_phones",
            "List the phones Lantern knows: serial, name, state (ready means \
              connected), whether it is locked, and its open windows' ids.",
            json!({}),
            &[]
        ),
        tool(
            "connect_phone",
            "Ask Lantern to connect a plugged-in phone (as the tray's \
              Connect does). Returns at once; poll list_phones for ready.",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "disconnect_phone",
            "Ask Lantern to disconnect a phone (as the tray does). \
              Closes its windows.",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "list_apps",
            "List a connected phone's launcher apps: package, Android user, \
              label, work profile. synced false means the list may still be incomplete.",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "open_app",
            "Open an app of a connected phone in its own Lantern window (or \
              return the window it already has). It takes no keyboard focus. Returns the \
              window id.",
            json!({"serial": serial,
                    "package": {"type": "string", "description": "the app's package name"},
                    "user": {"type": "integer", "minimum": 0,
                             "description": "Android user (default 0; 10 is often the work profile)"}}),
            &["serial", "package"]
        ),
        tool(
            "close_window",
            "Close a Lantern window (the app leaves its display).",
            json!({"window": window}),
            &["window"]
        ),
        tool(
            "list_windows",
            "List the open Lantern windows (all phones, or one): id, \
              phone, package, user, label, size in pixels, and whether it is opened.",
            json!({"serial": serial}),
            &[]
        ),
        tool(
            "read_tree",
            "Read a window's element tree: each element's id, parent, \
              class, text, description, resource id, bounds [left, top, right, bottom] in \
              window pixels and flags. Use the ids with tap, long_press, swipe and scroll; they \
              stay valid until the next read_tree of that window. An element marked \
              \"offscreen\": true is not visible in the window (e.g. a list row scrolled out of \
              view) and can't be tapped: scroll it into view and read the tree again.",
            json!({"window": window}),
            &["window"]
        ),
        tool(
            "screenshot",
            "The window's current picture as a PNG; width and height are \
              window pixels, scale says how much the PNG was shrunk to fit.",
            json!({"window": window}),
            &["window"]
        ),
        tool(
            "tap",
            "Tap an element (its visible centre) or a point of a window.",
            json!({"window": window, "element": element, "x": x, "y": y}),
            &["window"]
        ),
        tool(
            "long_press",
            "Press and hold an element or a point of a window.",
            json!({"window": window, "element": element, "x": x, "y": y,
                    "ms": ms(LONG_PRESS_MS)}),
            &["window"]
        ),
        tool(
            "swipe",
            "Swipe in a window from one element or point to another.",
            json!({"window": window, "from": point, "to": point, "ms": ms(SWIPE_MS)}),
            &["window", "from", "to"]
        ),
        tool(
            "scroll",
            "Scroll a window at an element or a point, in wheel notches; \
              dy < 0 scrolls the content up.",
            json!({"window": window, "element": element, "x": x, "y": y,
                    "dx": {"type": "integer", "description": "notches to the side (default 0)"},
                    "dy": {"type": "integer", "description": "notches; < 0 scrolls the content up"}}),
            &["window", "dy"]
        ),
        tool(
            "press_key",
            "Press a key in a window. Keys that act on the whole phone \
              (home, volume, power, ...) are refused.",
            json!({"window": window,
                    "key": {"oneOf": [{"type": "string", "enum": key_names},
                                      {"type": "integer", "minimum": 1, "maximum": 316,
                                       "description": "an Android keycode"}]}}),
            &["window", "key"]
        ),
        tool(
            "type_text",
            "Add text to the end of the window's focused text field (tap the field \
              first). The phone sets the field's text directly. The phone's focus may move to \
              this window for the moment of the set; Lantern hands it back to the owner's \
              window afterwards. In a password field the text replaces what is there. Refused \
              no_field when no text field has input focus, not_applied when the app did not \
              take the text, ui_in_use while another tool holds the phone's UI automation, \
              user_active while the owner is using the phone (nothing sent), stale when it \
              waited too long on the phone (nothing set; retry after retry_ms). Once sent, \
              the answer says what the phone did, even if the owner used it meanwhile.",
            json!({"window": window,
                    "text": {"type": "string", "description": "the text to type"}}),
            &["window", "text"]
        ),
        tool(
            "unlock_phone",
            "Check whether a phone is unlocked and, if it is locked, wait for Lantern's own \
              unlock; this can take up to 80 s. It never returns the PIN, and Lantern never \
              types a PIN for the agent: at most Lantern makes its one saved-PIN attempt (when \
              the user chose to save the PIN). outcome is already_unlocked, unlocked, or \
              waiting: waiting means Lantern has made the lock known: its unlock notice is \
              shown on the user's desktop unless the user dismissed it, and the tray's Unlock \
              row remains. Only the user unlocks the phone; call unlock_phone again to check.",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "read_clipboard",
            "Read the phone's clipboard only (never the PC's): its text, or null when it \
              holds none. sensitive is true when the phone flags the clip as sensitive (e.g. a \
              copied password). On a locked phone it waits for Lantern's unlock (up to about \
              80 s) and then answers locked with Lantern's unlock outcome.",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "write_clipboard",
            "Set the phone's clipboard only, never the PC's, to the text (at most 1 MiB). On \
              a locked phone nothing is written: it waits for Lantern's unlock (up to about \
              80 s) and answers locked with Lantern's unlock outcome; retry once the phone is \
              unlocked. While the owner is using the phone it is refused user_active, and a \
              write that reached the phone too late is refused stale; both carry retry_ms.",
            json!({"serial": serial,
                    "text": {"type": "string", "description": "the text to put on the phone's clipboard"}}),
            &["serial", "text"]
        ),
        tool(
            "list_notifications",
            "List the phone's notifications that arrived since the phone connected and are \
              still on the phone, oldest first: key, package, Android user, app label, title, \
              text and when (ms since the epoch).",
            json!({"serial": serial}),
            &["serial"]
        ),
        tool(
            "open_notification",
            "Open a listed notification in its app's Lantern window (opening the window if \
              the app has none; it takes no keyboard focus) and return that window's id, as \
              open_app does. While the owner is using the phone it is refused user_active with \
              retry_ms.",
            json!({"serial": serial,
                    "key": {"type": "string", "description": "a notification key from list_notifications"}}),
            &["serial", "key"]
        ),
    ])
}

/// What `initialize` tells the client about using these tools.
pub const INSTRUCTIONS: &str = "Lantern shows Android phone apps as windows on this PC. List \
    phones and windows, open an app with open_app, then read the window's element tree with \
    read_tree first and act on element ids (tap, long_press, swipe, scroll); use screenshot \
    as a fallback when the tree has no text (an app that draws its own content). Coordinates \
    are window pixels, the same as the tree's bounds and the screenshot. Element ids are valid \
    only until the window's next read_tree or resize. When the phone's owner uses any of that \
    phone's windows, actions there are refused with user_active for a few seconds (retry_ms \
    says when); reads keep working. The phone's PIN is never available; unlock_phone only \
    reports whether the phone got unlocked.";

fn args_object(args: &Value) -> Result<&Map<String, Value>, ToolError> {
    match args {
        Value::Object(map) => Ok(map),
        _ => Err(bad("arguments must be an object")),
    }
}

fn string(args: &Map<String, Value>, key: &str) -> Result<String, ToolError> {
    match args.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(bad(format!("{key} must be a string"))),
    }
}

fn opt_string(args: &Map<String, Value>, key: &str) -> Result<Option<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(bad(format!("{key} must be a string"))),
    }
}

fn opt_u32(args: &Map<String, Value>, key: &str, what: &str) -> Result<Option<u32>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be {what}"))),
    }
}

fn int(v: &Value) -> Option<i32> {
    v.as_i64().and_then(|n| i32::try_from(n).ok())
}

fn opt_i32(args: &Map<String, Value>, key: &str) -> Result<Option<i32>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => int(v)
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be an integer"))),
    }
}

/// The window id argument; it must be one lanternd returned on the current connection.
fn window(args: &Map<String, Value>, snaps: &Snapshots) -> Result<u32, ToolError> {
    let win = opt_u32(
        args,
        "window",
        "a window id (a non-negative integer) from list_windows",
    )?
    .ok_or_else(|| bad("window must be a window id (a non-negative integer) from list_windows"))?;
    if !snaps.known.contains(&win) {
        return Err(refused(code::NO_WINDOW, NOT_LISTED));
    }
    Ok(win)
}

/// `element` or `x` and `y`: the point and, for an element, its snapshot's size.
fn point(
    args: &Map<String, Value>,
    snaps: &Snapshots,
    win: u32,
) -> Result<(i32, i32, Option<[u32; 2]>), ToolError> {
    const EITHER: &str = "pass either element (a string) or x and y (integers)";
    let has = |k: &str| args.get(k).is_some_and(|v| !v.is_null());
    match (has("element"), has("x") || has("y")) {
        (true, false) => {
            let id = match args.get("element") {
                Some(Value::String(id)) => id,
                _ => return Err(bad("element must be a string \"<snapshot>:<index>\"")),
            };
            let (x, y, size) = element(snaps, win, id)?;
            Ok((x, y, Some(size)))
        }
        (false, true) => {
            let x = opt_i32(args, "x")?.ok_or_else(|| bad("x must be an integer"))?;
            let y = opt_i32(args, "y")?.ok_or_else(|| bad("y must be an integer"))?;
            Ok((x, y, None))
        }
        _ => Err(bad(EITHER)),
    }
}

/// A swipe end: an element id or `[x, y]`.
fn end(
    v: Option<&Value>,
    key: &str,
    snaps: &Snapshots,
    win: u32,
) -> Result<(i32, i32, Option<[u32; 2]>), ToolError> {
    match v {
        Some(Value::String(id)) => {
            let (x, y, size) = element(snaps, win, id)?;
            Ok((x, y, Some(size)))
        }
        Some(Value::Array(xy)) if xy.len() == 2 => match (int(&xy[0]), int(&xy[1])) {
            (Some(x), Some(y)) => Ok((x, y, None)),
            _ => Err(bad(format!(
                "{key} must be an element id (a string) or [x, y] (two integers)"
            ))),
        },
        _ => Err(bad(format!(
            "{key} must be an element id (a string) or [x, y] (two integers)"
        ))),
    }
}

fn ms(args: &Map<String, Value>, default: u32) -> Result<u32, ToolError> {
    let ms =
        opt_u32(args, "ms", "an integer number of milliseconds (10..5000)")?.unwrap_or(default);
    if !(10..=5000).contains(&ms) {
        return Err(bad(MS_ERROR));
    }
    Ok(ms)
}

/// `press_key`'s `key`: a name of [`KEYS`] or an Android keycode.
pub fn key_code(v: Option<&Value>) -> Result<u32, ToolError> {
    let names = || {
        let names: Vec<&str> = KEYS.iter().map(|(n, _)| *n).collect();
        bad(format!(
            "key must be one of {} or an Android keycode (an integer)",
            names.join(", ")
        ))
    };
    match v {
        Some(Value::String(name)) => KEYS
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, code)| *code)
            .ok_or_else(names),
        Some(n @ Value::Number(_)) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(names),
        _ => Err(names()),
    }
}

/// The element `id` (`"<n>:<i>"`) of window `win`: the centre of its bounds clipped to the
/// captured video, and the snapshot's size. `n` must be the window's latest snapshot, the node
/// must exist, and its clipped bounds must not be empty (Decision 4).
pub fn element(snaps: &Snapshots, win: u32, id: &str) -> Result<(i32, i32, [u32; 2]), ToolError> {
    let malformed = || bad("element must be a string \"<snapshot>:<index>\" from read_tree");
    let (n, i) = id.split_once(':').ok_or_else(malformed)?;
    let n: u64 = n.parse().map_err(|_| malformed())?;
    let i: u32 = i.parse().map_err(|_| malformed())?;
    let Some(snap) = snaps.latest.get(&win) else {
        return Err(refused(
            code::STALE_TREE,
            format!("window {win} has no tree read on this connection; read_tree first"),
        ));
    };
    if snap.n != n {
        return Err(refused(
            code::STALE_TREE,
            format!(
                "the element is not from window {win}'s latest tree (snapshot {}); \
                 use its ids or read the tree again",
                snap.n
            ),
        ));
    }
    let node = snap.nodes.iter().find(|node| node.i == i).ok_or_else(|| {
        bad(format!(
            "element is not in snapshot {} of window {win}",
            snap.n
        ))
    })?;
    let (x, y) = visible_centre(node.b, snap.w, snap.h).ok_or_else(|| {
        refused(
            code::OUTSIDE,
            "the element has no visible area in the window (read_tree marks it offscreen); \
             scroll it into view and read the tree again",
        )
    })?;
    Ok((x, y, [snap.w, snap.h]))
}

/// The centre of bounds `b` clipped to the captured video of a `w`×`h` window; `None` when
/// nothing of it is captured. `tap` and `read_tree`'s `offscreen` mark both decide by this.
fn visible_centre(b: [i32; 4], w: u32, h: u32) -> Option<(i32, i32)> {
    let (vw, vh) = video_size(w, h);
    let [l, t, r, b] = b;
    let (l, t) = (l.max(0), t.max(0));
    let (r, b) = (r.min(vw as i32), b.min(vh as i32));
    (l < r && t < b).then_some(((l + r) / 2, (t + b) / 2))
}

/// The [`AgentCall`] for tool `name` with `args`.
pub fn call(name: &str, args: &Value, snaps: &mut Snapshots) -> Result<AgentCall, ToolError> {
    // An unknown tool is a protocol error even when its arguments are bad too.
    if !KNOWN.contains(&name) {
        return Err(ToolError::UnknownTool);
    }
    let args = args_object(args)?;
    let snaps = &*snaps;
    Ok(match name {
        "list_phones" => AgentCall::ListPhones,
        "connect_phone" => AgentCall::Connect {
            serial: string(args, "serial")?,
        },
        "disconnect_phone" => AgentCall::Disconnect {
            serial: string(args, "serial")?,
        },
        "list_apps" => AgentCall::ListApps {
            serial: string(args, "serial")?,
        },
        "open_app" => AgentCall::OpenApp {
            serial: string(args, "serial")?,
            pkg: string(args, "package")?,
            user: opt_u32(
                args,
                "user",
                "an Android user number (a non-negative integer)",
            )?,
        },
        "list_windows" => AgentCall::ListWindows {
            serial: opt_string(args, "serial")?,
        },
        "close_window" => AgentCall::CloseWindow {
            win: window(args, snaps)?,
        },
        "read_tree" => AgentCall::ReadTree {
            win: window(args, snaps)?,
        },
        "screenshot" => AgentCall::Screenshot {
            win: window(args, snaps)?,
        },
        "tap" => {
            let win = window(args, snaps)?;
            let (x, y, size) = point(args, snaps, win)?;
            AgentCall::Tap { win, x, y, size }
        }
        "long_press" => {
            let win = window(args, snaps)?;
            let (x, y, size) = point(args, snaps, win)?;
            let ms = ms(args, LONG_PRESS_MS)?;
            AgentCall::LongPress {
                win,
                x,
                y,
                ms,
                size,
            }
        }
        "swipe" => {
            let win = window(args, snaps)?;
            let (x1, y1, s1) = end(args.get("from"), "from", snaps, win)?;
            let (x2, y2, s2) = end(args.get("to"), "to", snaps, win)?;
            let ms = ms(args, SWIPE_MS)?;
            AgentCall::Swipe {
                win,
                x1,
                y1,
                x2,
                y2,
                ms,
                size: s1.or(s2),
            }
        }
        "scroll" => {
            let win = window(args, snaps)?;
            let (x, y, size) = point(args, snaps, win)?;
            let dx = opt_i32(args, "dx")?.unwrap_or(0);
            let dy = opt_i32(args, "dy")?.ok_or_else(|| bad("dy must be an integer"))?;
            AgentCall::Scroll {
                win,
                x,
                y,
                dx,
                dy,
                size,
            }
        }
        "press_key" => AgentCall::Key {
            win: window(args, snaps)?,
            keycode: key_code(args.get("key"))?,
        },
        "type_text" => {
            let win = window(args, snaps)?;
            let text = match args.get("text") {
                Some(Value::String(t)) if !t.is_empty() => t.clone(),
                _ => return Err(bad("text must be a non-empty string")),
            };
            if text.len() > MAX_IME_TEXT {
                return Err(bad(format!(
                    "text must be at most {MAX_IME_TEXT} bytes of UTF-8"
                )));
            }
            AgentCall::Type {
                win,
                text: UiText::new(text),
            }
        }
        "unlock_phone" => AgentCall::Unlock {
            serial: string(args, "serial")?,
        },
        "read_clipboard" => AgentCall::ReadClip {
            serial: string(args, "serial")?,
        },
        "write_clipboard" => {
            let serial = string(args, "serial")?;
            // lanternd checks the size (`too_large` over 1 MiB); the text is never quoted.
            let text = match args.get("text") {
                Some(Value::String(t)) if !t.is_empty() => t.clone(),
                _ => return Err(bad("text must be a non-empty string")),
            };
            AgentCall::WriteClip {
                serial,
                text: ClipText::new(text),
            }
        }
        "list_notifications" => AgentCall::ListNotifs {
            serial: string(args, "serial")?,
        },
        "open_notification" => AgentCall::OpenNotif {
            serial: string(args, "serial")?,
            key: string(args, "key")?,
        },
        _ => return Err(ToolError::UnknownTool),
    })
}

/// The tool names, in [`list`]'s order.
pub const KNOWN: [&str; 20] = [
    "list_phones",
    "connect_phone",
    "disconnect_phone",
    "list_apps",
    "open_app",
    "close_window",
    "list_windows",
    "read_tree",
    "screenshot",
    "tap",
    "long_press",
    "swipe",
    "scroll",
    "press_key",
    "type_text",
    "unlock_phone",
    "read_clipboard",
    "write_clipboard",
    "list_notifications",
    "open_notification",
];

/// Whether `call` names a window (it is then only sent on the connection whose window ids
/// were checked).
pub fn names_window(call: &AgentCall) -> bool {
    !matches!(
        call,
        AgentCall::ListPhones
            | AgentCall::Connect { .. }
            | AgentCall::Disconnect { .. }
            | AgentCall::ListApps { .. }
            | AgentCall::OpenApp { .. }
            | AgentCall::ListWindows { .. }
            | AgentCall::Unlock { .. }
            | AgentCall::ReadClip { .. }
            | AgentCall::WriteClip { .. }
            | AgentCall::ListNotifs { .. }
            | AgentCall::OpenNotif { .. }
    )
}

/// How long `lantern mcp` waits for lanternd's answer to `call`: lanternd's limit for that op
/// plus [`MCP_MARGIN`].
pub fn limit(call: &AgentCall) -> Duration {
    let ms = |ms: u64| Duration::from_millis(ms) + Duration::from_secs(1);
    let lanternd = match call {
        // `type_text` waits in the helper's UiAutomation queue as a tree read does.
        AgentCall::ReadTree { .. } | AgentCall::Type { .. } => TREE_LIMIT,
        AgentCall::Screenshot { .. } => SHOT_LIMIT,
        AgentCall::OpenApp { .. } | AgentCall::OpenNotif { .. } => OPEN_LIMIT,
        AgentCall::CloseWindow { .. } => CLOSE_LIMIT,
        // A fresh lock read, then (locked) the wait for Plan 7's unlock outcome.
        AgentCall::Unlock { .. } => LOCK_LIMIT + UNLOCK_LIMIT,
        // A locked phone's clipboard call waits for the same outcome (Decision 5).
        AgentCall::ReadClip { .. } | AgentCall::WriteClip { .. } => CLIP_LIMIT + UNLOCK_LIMIT,
        AgentCall::ListNotifs { .. } => OTHER_LIMIT,
        AgentCall::Tap { .. } => ms(TAP_MS),
        AgentCall::LongPress { ms: m, .. } | AgentCall::Swipe { ms: m, .. } => ms(u64::from(*m)),
        _ => OTHER_LIMIT,
    };
    lanternd + MCP_MARGIN
}

fn text_item(value: &Value) -> Value {
    json!({"type": "text", "text": value.to_string()})
}

fn tool_result(content: Vec<Value>, is_error: bool) -> Value {
    json!({"content": content, "isError": is_error})
}

/// A refusal as a tool result.
pub fn render_error(err: &AgentError) -> Value {
    let mut body = json!({"error": err.code, "message": err.msg});
    if let Some(retry) = err.retry_ms {
        body["retry_ms"] = json!(retry);
    }
    tool_result(vec![text_item(&body)], true)
}

/// The `CallToolResult` for tool `name`'s outcome. A tree becomes the window's latest snapshot
/// (numbered from [`Snapshots::next`]); window ids in the result become known.
pub fn render(name: &str, result: Result<AgentResult, AgentError>, snaps: &mut Snapshots) -> Value {
    let _ = name;
    let ok = match result {
        Ok(ok) => ok,
        Err(err) => return render_error(&err),
    };
    snaps.learn(&ok);
    match ok {
        AgentResult::Tree {
            win,
            w,
            h,
            nodes,
            truncated,
        } => {
            let n = snaps.next;
            snaps.next += 1;
            let mut body = json!({
                "window": win,
                "snapshot": n,
                "width": w,
                "height": h,
                "truncated": truncated,
            });
            if !nodes
                .iter()
                .any(|node| node.t.is_some() || node.d.is_some())
            {
                body["note"] = json!(NO_TEXT_NOTE);
            }
            body["elements"] = Value::Array(
                nodes
                    .iter()
                    .map(|node| element_json(n, node, w, h))
                    .collect(),
            );
            let item = text_item(&body);
            snaps.latest.insert(win, Snapshot { n, w, h, nodes });
            tool_result(vec![item], false)
        }
        AgentResult::Shot {
            win,
            w,
            h,
            scale,
            png,
        } => {
            let image = json!({"type": "image", "mimeType": "image/png", "data": png.expose()});
            let info = json!({"window": win, "width": w, "height": h, "scale": scale});
            tool_result(vec![image, text_item(&info)], false)
        }
        AgentResult::Unlock {
            serial,
            outcome,
            detail,
        } => {
            let mut body = json!({"serial": serial, "outcome": outcome});
            if let Some(detail) = detail {
                body["detail"] = json!(detail);
            }
            if outcome == UnlockOutcome::Waiting {
                body["note"] = json!(WAITING_NOTE);
            }
            tool_result(vec![text_item(&body)], false)
        }
        AgentResult::Clip {
            serial,
            text,
            sensitive,
        } => {
            let text = text.as_ref().map(ClipText::expose);
            let body = json!({"serial": serial, "text": text, "sensitive": sensitive});
            tool_result(vec![text_item(&body)], false)
        }
        AgentResult::ClipWritten { serial } => tool_result(
            vec![text_item(&json!({"serial": serial, "written": true}))],
            false,
        ),
        AgentResult::Notifs { serial, notifs } => {
            let list: Vec<Value> = notifs.iter().map(notif_json).collect();
            let body = json!({"serial": serial, "notifications": list});
            tool_result(vec![text_item(&body)], false)
        }
        // `open_notification`'s `Opened` is rendered as `open_app`'s (P4), below.
        other => {
            let value = serde_json::to_value(&other).unwrap_or(Value::Null);
            tool_result(vec![text_item(&value)], false)
        }
    }
}

/// One notification of `list_notifications`; `app` (the launcher label) only when known.
fn notif_json(n: &AgentNotif) -> Value {
    let mut v = json!({"key": n.key, "package": n.pkg, "user": n.user});
    if let Some(label) = &n.label {
        v["app"] = json!(label);
    }
    v["title"] = json!(n.title.expose());
    v["text"] = json!(n.text.expose());
    v["when"] = json!(n.when);
    v
}

/// One element of snapshot `n` of a `w`×`h` window. An element with no visible area in it
/// (e.g. a list row scrolled out of view, which Android's tree still lists) gets
/// `"offscreen": true`: `tap` and the other element actions refuse it `outside`.
fn element_json(n: u64, node: &UiNode, w: u32, h: u32) -> Value {
    let mut e = json!({
        "id": format!("{n}:{}", node.i),
        "parent": if node.p >= 0 { json!(format!("{n}:{}", node.p)) } else { Value::Null },
        "class": node.c,
    });
    if let Some(t) = &node.t {
        e["text"] = json!(t.expose());
    }
    if let Some(d) = &node.d {
        e["desc"] = json!(d.expose());
    }
    if let Some(r) = &node.r {
        e["res"] = json!(r);
    }
    e["bounds"] = json!(node.b);
    let flags: Vec<&str> = FLAGS
        .iter()
        .filter(|(letter, _)| node.f.contains(*letter))
        .map(|(_, name)| *name)
        .collect();
    e["flags"] = json!(flags);
    if visible_centre(node.b, w, h).is_none() {
        e["offscreen"] = json!(true);
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::ipc::{CLIP_LIMIT, LOCK_LIMIT, UNLOCK_LIMIT};
    use lantern_proto::{
        AgentNotif, AgentPhone, AgentWindow, ClipText, NotifText, PhoneState, ShotPng,
        UnlockOutcome,
    };

    fn node(i: u32, p: i32, b: [i32; 4], t: Option<&str>, f: &str) -> UiNode {
        UiNode {
            i,
            p,
            c: "android.widget.TextView".into(),
            t: t.map(|t| UiText::new(t.into())),
            d: None,
            r: None,
            b,
            f: f.into(),
        }
    }

    fn tree(win: u32, nodes: Vec<UiNode>) -> AgentResult {
        AgentResult::Tree {
            win,
            w: 720,
            h: 1440,
            nodes,
            truncated: false,
        }
    }

    /// Snapshots that know window `win` (as if list_windows had returned it).
    fn knowing(win: u32) -> Snapshots {
        let mut snaps = Snapshots::default();
        snaps.observe(1);
        snaps.known.insert(win);
        snaps
    }

    fn text_of(v: &Value) -> Value {
        serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn err_of(r: Result<AgentCall, ToolError>) -> AgentError {
        match r {
            Err(ToolError::Refused(e)) => e,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn tools_list_shapes() {
        let tools = list();
        let tools = tools.as_array().unwrap();
        assert_eq!(tools.len(), 20);
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, KNOWN);
        for t in tools {
            assert!(!t["description"].as_str().unwrap().is_empty());
            let schema = &t["inputSchema"];
            assert_eq!(schema["type"], "object", "{}", t["name"]);
            assert!(schema["properties"].is_object());
            let required = schema["required"].as_array().unwrap();
            for r in required {
                assert!(
                    schema["properties"].get(r.as_str().unwrap()).is_some(),
                    "{} requires an unknown property",
                    t["name"]
                );
            }
        }
        let required = |name: &str| -> Vec<String> {
            let t = tools.iter().find(|t| t["name"] == name).unwrap();
            serde_json::from_value(t["inputSchema"]["required"].clone()).unwrap()
        };
        assert_eq!(required("open_app"), ["serial", "package"]);
        assert_eq!(required("swipe"), ["window", "from", "to"]);
        assert_eq!(required("list_phones"), Vec::<String>::new());
        assert_eq!(required("type_text"), ["window", "text"]);
        // Amendment 21: the text is set in the focused field, not typed on a keyboard.
        let typing = tools.iter().find(|t| t["name"] == "type_text").unwrap();
        let d = typing["description"].as_str().unwrap();
        assert!(!d.contains("keyboard"), "{d}");
        // Fix 6 round 1: the set can move the phone's focus for a moment; Lantern hands it back.
        assert!(!d.contains("nothing else"), "{d}");
        // Fix 6 round 2: his input after the send no longer answers the type user_active (the
        // set may still happen); user_active is only the refusal before anything is sent.
        assert!(!d.contains("before it was set"), "{d}");
        for word in [
            "tap the field first",
            "no_field",
            "not_applied",
            "ui_in_use",
            "password",
            "stale",
            "user_active",
            "hands it back",
        ] {
            assert!(d.contains(word), "{word}: {d}");
        }
    }

    #[test]
    fn element_resolves_to_clipped_centre() {
        let mut snaps = knowing(7);
        render(
            "read_tree",
            Ok(tree(7, vec![node(0, -1, [-20, 100, 740, 200], None, "")])),
            &mut snaps,
        );
        assert_eq!(element(&snaps, 7, "1:0"), Ok((360, 150, [720, 1440])));
        // Clipped to the captured video (align16 down), not the display: 721x1447 -> 720x1440.
        let mut snaps = knowing(7);
        render(
            "read_tree",
            Ok(AgentResult::Tree {
                win: 7,
                w: 721,
                h: 1447,
                nodes: vec![node(0, -1, [700, 1400, 721, 1447], None, "")],
                truncated: false,
            }),
            &mut snaps,
        );
        assert_eq!(element(&snaps, 7, "1:0"), Ok((710, 1420, [721, 1447])));
        // tap by element carries the point and the snapshot's size.
        let call = call("tap", &json!({"window": 7, "element": "1:0"}), &mut snaps).unwrap();
        assert_eq!(
            call,
            AgentCall::Tap {
                win: 7,
                x: 710,
                y: 1420,
                size: Some([721, 1447])
            }
        );
    }

    #[test]
    fn old_snapshot_is_stale() {
        let mut snaps = knowing(7);
        snaps.next = 3;
        let nodes = || {
            vec![
                node(0, -1, [0, 0, 720, 1440], None, ""),
                node(1, 0, [0, 0, 10, 10], None, ""),
            ]
        };
        let first = render("read_tree", Ok(tree(7, nodes())), &mut snaps);
        assert_eq!(text_of(&first)["snapshot"], 3);
        let second = render("read_tree", Ok(tree(7, nodes())), &mut snaps);
        assert_eq!(text_of(&second)["snapshot"], 4);
        let e = err_of(call(
            "tap",
            &json!({"window": 7, "element": "3:1"}),
            &mut snaps,
        ));
        assert_eq!(e.code, code::STALE_TREE);
        assert!(e.msg.contains("snapshot 4"), "{}", e.msg);
        assert!(call("tap", &json!({"window": 7, "element": "4:1"}), &mut snaps).is_ok());
    }

    #[test]
    fn element_of_another_window_is_stale() {
        let mut snaps = knowing(7);
        snaps.known.insert(8);
        render(
            "read_tree",
            Ok(tree(7, vec![node(0, -1, [0, 0, 720, 1440], None, "")])),
            &mut snaps,
        );
        render(
            "read_tree",
            Ok(tree(8, vec![node(0, -1, [0, 0, 720, 1440], None, "")])),
            &mut snaps,
        );
        // "1:0" is window 7's; window 8's latest is snapshot 2.
        let e = err_of(call(
            "tap",
            &json!({"window": 8, "element": "1:0"}),
            &mut snaps,
        ));
        assert_eq!(e.code, code::STALE_TREE);
        // A window with no tree at all.
        snaps.known.insert(9);
        let e = err_of(call(
            "tap",
            &json!({"window": 9, "element": "1:0"}),
            &mut snaps,
        ));
        assert_eq!(e.code, code::STALE_TREE);
    }

    #[test]
    fn empty_bounds_refused() {
        let mut snaps = knowing(7);
        render(
            "read_tree",
            Ok(tree(
                7,
                vec![
                    node(0, -1, [100, 100, 100, 200], None, ""),
                    node(1, -1, [800, 0, 900, 100], None, ""),
                    node(2, -1, [0, 1440, 720, 1500], None, ""),
                    node(3, -1, [0, 0, 1, 1], None, ""),
                ],
            )),
            &mut snaps,
        );
        for id in ["1:0", "1:1", "1:2"] {
            assert_eq!(
                element(&snaps, 7, id).unwrap_err(),
                refused(
                    code::OUTSIDE,
                    "the element has no visible area in the window (read_tree marks it \
                     offscreen); scroll it into view and read the tree again"
                ),
                "{id}"
            );
        }
        assert_eq!(element(&snaps, 7, "1:3"), Ok((0, 0, [720, 1440])));
        // A node that is not in the snapshot, and malformed ids.
        assert!(
            matches!(element(&snaps, 7, "1:9"), Err(ToolError::Refused(e)) if e.code == code::BAD_REQUEST)
        );
        for id in ["", "1", "a:b", "1:-1", ":"] {
            assert!(
                matches!(element(&snaps, 7, id), Err(ToolError::Refused(e)) if e.code == code::BAD_REQUEST),
                "{id}"
            );
        }
    }

    /// Item 45 (acceptance 26 Nov): a tree lists elements the window doesn't show (list rows
    /// scrolled out of a shorter display). Each one `tap` refuses `outside` is marked
    /// `"offscreen": true` in `read_tree`, and only those: an unmarked element is never
    /// refused `outside`. The window is 721x1447, so its captured video (720x1440) leaves an
    /// uncaptured bottom strip and right column: a mark that used the raw size would miss them.
    #[test]
    fn offscreen_elements_are_marked_exactly_as_tap_refuses() {
        let mut snaps = knowing(7);
        let bounds = [
            [0, 0, 720, 1440],      // the whole display
            [24, 96, 696, 160],     // a row inside
            [0, 1440, 720, 1600],   // below the display (a row scrolled out)
            [0, 0, 0, 0],           // Android's empty rect for a clipped-out view
            [100, 100, 100, 200],   // zero width
            [-50, -80, -10, -1],    // above and left
            [0, 1440, 720, 1447],   // only in the uncaptured bottom strip
            [720, 0, 721, 1447],    // only in the uncaptured right column
            [700, 1400, 721, 1447], // partly captured: on-screen
            [-10, 1430, 30, 1500],  // a corner inside
        ];
        let nodes = (0..)
            .zip(bounds)
            .map(|(i, b)| node(i, -1, b, Some("Battery"), "cn"))
            .collect();
        let window = AgentResult::Tree {
            win: 7,
            w: 721,
            h: 1447,
            nodes,
            truncated: false,
        };
        let shown = render("read_tree", Ok(window), &mut snaps);
        let body = text_of(&shown);
        let marked: Vec<bool> = body["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| match e.get("offscreen") {
                None => false,
                Some(v) => {
                    assert_eq!(v, &json!(true), "only ever true: {e}");
                    true
                }
            })
            .collect();
        assert_eq!(
            marked,
            [false, false, true, true, true, true, true, true, false, false]
        );
        for (i, offscreen) in marked.iter().enumerate() {
            let tapped = element(&snaps, 7, &format!("1:{i}"));
            assert_eq!(tapped.is_err(), *offscreen, "element {i}: {tapped:?}");
        }
        // The tool's description tells an agent what the mark means.
        let list = list();
        let read_tree = list
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "read_tree")
            .unwrap();
        assert!(
            read_tree["description"]
                .as_str()
                .unwrap()
                .contains("offscreen"),
            "{read_tree}"
        );
    }

    #[test]
    fn press_key_names() {
        let mut snaps = knowing(7);
        let want = [
            4, 66, 61, 111, 67, 112, 19, 20, 21, 22, 62, 92, 93, 122, 123, 82,
        ];
        let names = [
            "back",
            "enter",
            "tab",
            "escape",
            "backspace",
            "delete",
            "up",
            "down",
            "left",
            "right",
            "space",
            "page_up",
            "page_down",
            "move_home",
            "move_end",
            "menu",
        ];
        for (name, code) in names.iter().zip(want) {
            assert_eq!(
                call("press_key", &json!({"window": 7, "key": name}), &mut snaps),
                Ok(AgentCall::Key {
                    win: 7,
                    keycode: code
                }),
                "{name}"
            );
        }
        assert_eq!(
            call("press_key", &json!({"window": 7, "key": 29}), &mut snaps),
            Ok(AgentCall::Key {
                win: 7,
                keycode: 29
            })
        );
        let e = err_of(call(
            "press_key",
            &json!({"window": 7, "key": "home"}),
            &mut snaps,
        ));
        assert_eq!(e.code, code::BAD_REQUEST);
        for name in names {
            assert!(e.msg.contains(name), "{}", e.msg);
        }
        let words = e.msg.split(|c: char| !c.is_alphanumeric() && c != '_');
        assert!(
            !words.into_iter().any(|w| w == "home"),
            "the message quotes the value: {}",
            e.msg
        );
        let e = err_of(call(
            "press_key",
            &json!({"window": 7, "key": -3}),
            &mut snaps,
        ));
        assert_eq!(e.code, code::BAD_REQUEST);
    }

    #[test]
    fn render_tree_note() {
        let mut snaps = knowing(7);
        let quiet = render(
            "read_tree",
            Ok(tree(7, vec![node(0, -1, [0, 0, 720, 1440], None, "cn")])),
            &mut snaps,
        );
        assert_eq!(quiet["isError"], false);
        let body = text_of(&quiet);
        assert_eq!(body["note"], NO_TEXT_NOTE);
        assert_eq!(body["window"], 7);
        assert_eq!(
            (body["width"].clone(), body["height"].clone()),
            (json!(720), json!(1440))
        );
        assert_eq!(body["truncated"], false);
        let e = &body["elements"][0];
        assert_eq!(e["id"], "1:0");
        assert_eq!(e["parent"], Value::Null);
        assert_eq!(e["flags"], json!(["clickable", "enabled"]));
        assert!(e.get("text").is_none());

        let mut n1 = node(1, 0, [24, 96, 696, 160], Some("Lantern test"), "ceknp");
        n1.d = Some(UiText::new("desc".into()));
        n1.r = Some("id/x".into());
        let texty = render(
            "read_tree",
            Ok(tree(7, vec![node(0, -1, [0, 0, 720, 1440], None, ""), n1])),
            &mut snaps,
        );
        let body = text_of(&texty);
        assert!(body.get("note").is_none());
        let e = &body["elements"][1];
        assert_eq!(e["id"], "2:1");
        assert_eq!(e["parent"], "2:0");
        assert_eq!(e["text"], "Lantern test");
        assert_eq!(e["desc"], "desc");
        assert_eq!(e["res"], "id/x");
        assert_eq!(e["bounds"], json!([24, 96, 696, 160]));
        assert_eq!(
            e["flags"],
            json!(["clickable", "editable", "checked", "enabled", "password"])
        );
        // A description alone is text enough.
        let mut d = node(0, -1, [0, 0, 1, 1], None, "");
        d.d = Some(UiText::new("x".into()));
        assert!(
            text_of(&render("read_tree", Ok(tree(7, vec![d])), &mut snaps))
                .get("note")
                .is_none()
        );
    }

    #[test]
    fn render_error() {
        let mut snaps = knowing(7);
        let mut err = AgentError::new(code::USER_ACTIVE, "he is using the phone");
        err.retry_ms = Some(1200);
        let v = render("tap", Err(err), &mut snaps);
        assert_eq!(v["isError"], true);
        assert_eq!(v["content"].as_array().unwrap().len(), 1);
        assert_eq!(
            text_of(&v),
            json!({"error": "user_active", "message": "he is using the phone", "retry_ms": 1200})
        );
        let v = render("tap", Err(AgentError::new(code::BUSY, "busy")), &mut snaps);
        assert_eq!(text_of(&v), json!({"error": "busy", "message": "busy"}));
    }

    #[test]
    fn render_screenshot_and_others() {
        let mut snaps = knowing(7);
        let v = render(
            "screenshot",
            Ok(AgentResult::Shot {
                win: 7,
                w: 720,
                h: 1440,
                scale: 2,
                png: ShotPng::new("iVBO".into()),
            }),
            &mut snaps,
        );
        assert_eq!(v["isError"], false);
        assert_eq!(
            v["content"][0],
            json!({"type": "image", "mimeType": "image/png", "data": "iVBO"})
        );
        let info: Value = serde_json::from_str(v["content"][1]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            info,
            json!({"window": 7, "width": 720, "height": 1440, "scale": 2})
        );
        let v = render(
            "tap",
            Ok(AgentResult::Done {
                win: 7,
                w: 720,
                h: 1440,
            }),
            &mut snaps,
        );
        assert_eq!(
            text_of(&v),
            json!({"op": "done", "win": 7, "w": 720, "h": 1440})
        );
    }

    #[test]
    fn window_ids_are_those_of_the_current_connection() {
        let mut snaps = Snapshots::default();
        // Nothing listed yet: refused before anything is sent.
        let e = err_of(call("read_tree", &json!({"window": 3}), &mut snaps));
        assert_eq!(
            (e.code.as_str(), e.msg.as_str()),
            (code::NO_WINDOW, NOT_LISTED)
        );
        assert!(snaps.observe(1));
        render(
            "list_windows",
            Ok(AgentResult::Windows {
                windows: vec![AgentWindow {
                    win: 3,
                    serial: "dev".into(),
                    pkg: "p".into(),
                    user: 0,
                    label: None,
                    w: 720,
                    h: 1440,
                    opened: true,
                }],
            }),
            &mut snaps,
        );
        render(
            "list_phones",
            Ok(AgentResult::Phones {
                phones: vec![AgentPhone {
                    serial: "dev".into(),
                    name: None,
                    state: PhoneState::Ready,
                    locked: false,
                    windows: vec![4],
                }],
            }),
            &mut snaps,
        );
        render(
            "open_app",
            Ok(AgentResult::Opened {
                win: 5,
                reused: false,
            }),
            &mut snaps,
        );
        for win in [3, 4, 5] {
            assert!(
                call("read_tree", &json!({"window": win}), &mut snaps).is_ok(),
                "{win}"
            );
        }
        render(
            "read_tree",
            Ok(tree(3, vec![node(0, -1, [0, 0, 9, 9], None, "")])),
            &mut snaps,
        );
        assert!(snaps.latest.contains_key(&3));
        // An older connection's result changes nothing; a new connection forgets everything.
        assert!(!{
            let mut s = Snapshots {
                generation: 2,
                ..Snapshots::default()
            };
            s.observe(1)
        });
        assert!(snaps.observe(1));
        assert!(snaps.observe(2));
        assert!(snaps.latest.is_empty());
        let e = err_of(call("read_tree", &json!({"window": 3}), &mut snaps));
        assert_eq!(e.code, code::NO_WINDOW);
        // Closed forgets the window.
        snaps.known.insert(3);
        render(
            "close_window",
            Ok(AgentResult::Closed { win: 3 }),
            &mut snaps,
        );
        assert_eq!(
            err_of(call("read_tree", &json!({"window": 3}), &mut snaps)).code,
            code::NO_WINDOW
        );
    }

    #[test]
    fn arguments_are_checked_and_never_quoted() {
        let secret = "zq7-agent-secret-5813";
        let mut snaps = knowing(7);
        assert_eq!(
            call("nope", &json!({}), &mut snaps),
            Err(ToolError::UnknownTool)
        );
        let bad_calls = [
            ("connect_phone", json!({})),
            ("connect_phone", json!({"serial": 5})),
            ("connect_phone", json!({"serial": [secret]})),
            (
                "open_app",
                json!({"serial": "dev", "package": {"p": secret}}),
            ),
            ("open_app", json!({"serial": "dev", "package": 5})),
            (
                "open_app",
                json!({"serial": secret, "package": "p", "user": secret}),
            ),
            (
                "open_app",
                json!({"serial": "dev", "package": "p", "user": -1}),
            ),
            ("list_windows", json!({"serial": [secret]})),
            ("read_tree", json!({"window": secret})),
            ("read_tree", json!({"window": -1})),
            ("tap", json!({"window": 7})),
            ("tap", json!({"window": 7, "x": 1})),
            (
                "tap",
                json!({"window": 7, "x": 1, "y": 1, "element": "1:0"}),
            ),
            ("tap", json!({"window": 7, "element": secret})),
            ("tap", json!({"window": 7, "x": secret, "y": 1})),
            ("long_press", json!({"window": 7, "x": 1, "y": 1, "ms": 5})),
            ("swipe", json!({"window": 7, "from": [1, 1]})),
            (
                "swipe",
                json!({"window": 7, "from": [1, 1], "to": [secret, 1]}),
            ),
            ("scroll", json!({"window": 7, "x": 1, "y": 1})),
            ("press_key", json!({"window": 7, "key": secret})),
            ("type_text", json!({"window": 7, "text": ""})),
            ("type_text", json!({"window": 7})),
            (
                "type_text",
                json!({"window": 7, "text": "x".repeat(MAX_IME_TEXT + 1)}),
            ),
            ("list_phones", json!([secret])),
        ];
        for (name, args) in bad_calls {
            let e = err_of(call(name, &args, &mut snaps));
            assert_eq!(e.code, code::BAD_REQUEST, "{name} {args}");
            assert!(
                !e.msg.contains(secret) && !e.msg.contains("5813"),
                "{name}: the message quotes the value"
            );
        }
        // The defaults.
        assert_eq!(
            call(
                "long_press",
                &json!({"window": 7, "x": 1, "y": 2}),
                &mut snaps
            ),
            Ok(AgentCall::LongPress {
                win: 7,
                x: 1,
                y: 2,
                ms: 2000,
                size: None
            })
        );
        assert_eq!(
            call(
                "swipe",
                &json!({"window": 7, "from": [1, 2], "to": [3, 4]}),
                &mut snaps
            ),
            Ok(AgentCall::Swipe {
                win: 7,
                x1: 1,
                y1: 2,
                x2: 3,
                y2: 4,
                ms: 300,
                size: None
            })
        );
        assert_eq!(
            call(
                "scroll",
                &json!({"window": 7, "x": 1, "y": 2, "dy": -1}),
                &mut snaps
            ),
            Ok(AgentCall::Scroll {
                win: 7,
                x: 1,
                y: 2,
                dx: 0,
                dy: -1,
                size: None
            })
        );
        assert_eq!(
            call(
                "open_app",
                &json!({"serial": "dev", "package": "p"}),
                &mut snaps
            ),
            Ok(AgentCall::OpenApp {
                serial: "dev".into(),
                pkg: "p".into(),
                user: None
            })
        );
        assert_eq!(
            call("type_text", &json!({"window": 7, "text": "hi"}), &mut snaps),
            Ok(AgentCall::Type {
                win: 7,
                text: UiText::new("hi".into())
            })
        );
        assert_eq!(
            call("list_windows", &json!({}), &mut snaps),
            Ok(AgentCall::ListWindows { serial: None })
        );
    }

    #[test]
    fn limits_are_lanternds_plus_the_margin() {
        let s = Duration::from_secs;
        assert_eq!(limit(&AgentCall::ReadTree { win: 1 }), s(15));
        assert_eq!(limit(&AgentCall::Screenshot { win: 1 }), s(10));
        assert_eq!(
            limit(&AgentCall::OpenApp {
                serial: "s".into(),
                pkg: "p".into(),
                user: None
            }),
            s(25)
        );
        assert_eq!(limit(&AgentCall::CloseWindow { win: 1 }), s(10));
        assert_eq!(
            limit(&AgentCall::Tap {
                win: 1,
                x: 0,
                y: 0,
                size: None
            }),
            Duration::from_millis(6050)
        );
        assert_eq!(
            limit(&AgentCall::LongPress {
                win: 1,
                x: 0,
                y: 0,
                ms: 2000,
                size: None
            }),
            s(8)
        );
        // Amendment 21: the helper sets the text through UiAutomation, as a tree read waits.
        assert_eq!(
            limit(&AgentCall::Type {
                win: 1,
                text: UiText::new("x".into())
            }),
            s(15)
        );
        assert_eq!(limit(&AgentCall::ListPhones), s(7));
        assert!(names_window(&AgentCall::Key { win: 1, keycode: 4 }));
        assert!(!names_window(&AgentCall::ListPhones));
    }

    // --- Plan 8b ---------------------------------------------------------------------------

    fn serial_call(name: &str) -> AgentCall {
        let mut snaps = Snapshots::default();
        call(
            name,
            &json!({"serial": "dev", "text": "t", "key": "k"}),
            &mut snaps,
        )
        .unwrap()
    }

    /// The five 8b tools: each schema an object with its `required`, in `KNOWN`'s order after
    /// 8a's fifteen, and the descriptions say what the brief asks.
    #[test]
    fn tools_list_has_20() {
        let tools = list();
        let tools = tools.as_array().unwrap();
        assert_eq!(tools.len(), 20);
        assert_eq!(KNOWN.len(), 20);
        let new = [
            ("unlock_phone", vec!["serial"]),
            ("read_clipboard", vec!["serial"]),
            ("write_clipboard", vec!["serial", "text"]),
            ("list_notifications", vec!["serial"]),
            ("open_notification", vec!["serial", "key"]),
        ];
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names[15..], new.iter().map(|(n, _)| *n).collect::<Vec<_>>());
        for (name, required) in &new {
            let t = tools.iter().find(|t| t["name"] == *name).unwrap();
            let schema = &t["inputSchema"];
            assert_eq!(schema["type"], "object", "{name}");
            let got: Vec<String> = serde_json::from_value(schema["required"].clone()).unwrap();
            assert_eq!(&got, required, "{name}");
            for r in required {
                assert_eq!(schema["properties"][r]["type"], "string", "{name} {r}");
            }
        }
        let desc = |name: &str| {
            tools.iter().find(|t| t["name"] == name).unwrap()["description"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let unlock = desc("unlock_phone");
        for want in [
            "never returns the PIN",
            "never types a PIN for the agent",
            "one saved-PIN attempt",
            "80 s",
            "waiting",
            "Lantern has made the lock known",
            "unlock notice is shown on the user's desktop unless the user dismissed it",
            "the tray's Unlock row remains",
            "call unlock_phone again to check",
        ] {
            assert!(unlock.contains(want), "{want}: {unlock}");
        }
        for gone in ["notice is on the user's desktop"] {
            assert!(!unlock.contains(gone), "{gone}: {unlock}");
        }
        let read = desc("read_clipboard");
        for want in [
            "phone's clipboard",
            "sensitive",
            "locked phone",
            "about 80 s",
        ] {
            assert!(read.contains(want), "{want}: {read}");
        }
        let write = desc("write_clipboard");
        for want in [
            "phone's clipboard only",
            "never the PC's",
            "locked phone",
            "about 80 s",
            "user_active",
            "stale",
            "retry_ms",
        ] {
            assert!(write.contains(want), "{want}: {write}");
        }
        let list_n = desc("list_notifications");
        for want in ["since the phone connected", "still on the phone"] {
            assert!(list_n.contains(want), "{want}: {list_n}");
        }
        let open_n = desc("open_notification");
        for want in ["Lantern window", "window's id", "user_active", "retry_ms"] {
            assert!(open_n.contains(want), "{want}: {open_n}");
        }
        assert!(INSTRUCTIONS.contains(
            "The phone's PIN is never available; unlock_phone only reports whether the phone \
             got unlocked."
        ));
        // The calls, and none of them names a window (they reach lanternd on any connection,
        // also after a restart).
        let calls = [
            (
                "unlock_phone",
                AgentCall::Unlock {
                    serial: "dev".into(),
                },
            ),
            (
                "read_clipboard",
                AgentCall::ReadClip {
                    serial: "dev".into(),
                },
            ),
            (
                "write_clipboard",
                AgentCall::WriteClip {
                    serial: "dev".into(),
                    text: ClipText::new("t".into()),
                },
            ),
            (
                "list_notifications",
                AgentCall::ListNotifs {
                    serial: "dev".into(),
                },
            ),
            (
                "open_notification",
                AgentCall::OpenNotif {
                    serial: "dev".into(),
                    key: "k".into(),
                },
            ),
        ];
        for (name, want) in calls {
            let got = serial_call(name);
            assert_eq!(got, want, "{name}");
            assert!(!names_window(&got), "{name} names no window");
        }
        // A serial is required (and never quoted).
        let mut snaps = Snapshots::default();
        for (name, _) in &new {
            let e = err_of(call(name, &json!({"serial": 5813}), &mut snaps));
            assert_eq!(e.code, code::BAD_REQUEST, "{name}");
            assert!(!e.msg.contains("5813"), "{name}: {}", e.msg);
        }
    }

    #[test]
    fn write_clipboard_needs_text() {
        let secret = "zq7-agent-secret-5813";
        let mut snaps = Snapshots::default();
        for args in [
            json!({"serial": "dev"}),
            json!({"serial": "dev", "text": null}),
            json!({"serial": "dev", "text": 5813}),
            json!({"serial": "dev", "text": [secret]}),
            json!({"serial": "dev", "text": {"t": secret}}),
            json!({"serial": "dev", "text": ""}),
        ] {
            let e = err_of(call("write_clipboard", &args, &mut snaps));
            assert_eq!(e.code, code::BAD_REQUEST, "{args}");
            assert!(
                e.msg.contains("text"),
                "the error names no argument: {}",
                e.msg
            );
            assert!(
                !e.msg.contains(secret) && !e.msg.contains("5813"),
                "the message quotes the value"
            );
        }
        assert_eq!(
            call(
                "write_clipboard",
                &json!({"serial": "dev", "text": secret}),
                &mut snaps
            ),
            Ok(AgentCall::WriteClip {
                serial: "dev".into(),
                text: ClipText::new(secret.into())
            })
        );
        // open_notification's key is a string too.
        let e = err_of(call(
            "open_notification",
            &json!({"serial": "dev", "key": 5813}),
            &mut snaps,
        ));
        assert!(
            e.msg.contains("key") && !e.msg.contains("5813"),
            "{}",
            e.msg
        );
    }

    fn unlock(outcome: UnlockOutcome, detail: Option<&str>) -> AgentResult {
        AgentResult::Unlock {
            serial: "dev".into(),
            outcome,
            detail: detail.map(str::to_owned),
        }
    }

    #[test]
    fn render_unlock_waiting_has_the_note() {
        let mut snaps = Snapshots::default();
        let v = render(
            "unlock_phone",
            Ok(unlock(UnlockOutcome::Waiting, Some("no saved PIN"))),
            &mut snaps,
        );
        assert_eq!(v["isError"], false);
        assert_eq!(v["content"].as_array().unwrap().len(), 1);
        assert_eq!(
            text_of(&v),
            json!({"serial": "dev", "outcome": "waiting", "detail": "no saved PIN",
                   "note": "Lantern has made the lock known: its unlock notice is shown \
                            unless the user dismissed it, and the tray's Unlock row remains. \
                            The user unlocks the phone. Call unlock_phone again to check."})
        );
        let v = render(
            "unlock_phone",
            Ok(unlock(UnlockOutcome::AlreadyUnlocked, None)),
            &mut snaps,
        );
        assert_eq!(
            text_of(&v),
            json!({"serial": "dev", "outcome": "already_unlocked"})
        );
        let v = render(
            "unlock_phone",
            Ok(unlock(UnlockOutcome::Unlocked, None)),
            &mut snaps,
        );
        assert_eq!(text_of(&v), json!({"serial": "dev", "outcome": "unlocked"}));
    }

    #[test]
    fn render_clip_null_text() {
        let mut snaps = Snapshots::default();
        let clip = |text: Option<&str>, sensitive| AgentResult::Clip {
            serial: "dev".into(),
            text: text.map(|t| ClipText::new(t.into())),
            sensitive,
        };
        let v = render("read_clipboard", Ok(clip(None, false)), &mut snaps);
        assert_eq!(v["isError"], false);
        assert_eq!(
            text_of(&v),
            json!({"serial": "dev", "text": null, "sensitive": false})
        );
        let v = render(
            "read_clipboard",
            Ok(clip(Some("Lantern test clip"), true)),
            &mut snaps,
        );
        assert_eq!(
            text_of(&v),
            json!({"serial": "dev", "text": "Lantern test clip", "sensitive": true})
        );
        let v = render(
            "write_clipboard",
            Ok(AgentResult::ClipWritten {
                serial: "dev".into(),
            }),
            &mut snaps,
        );
        assert_eq!(text_of(&v), json!({"serial": "dev", "written": true}));
    }

    #[test]
    fn render_notifications_shape() {
        let mut snaps = Snapshots::default();
        let n = |key: &str, label: Option<&str>, title: &str, when| AgentNotif {
            key: key.into(),
            pkg: "com.android.settings".into(),
            user: 10,
            label: label.map(str::to_owned),
            title: NotifText::new(title.into()),
            text: NotifText::new("Lantern test text".into()),
            when,
        };
        let v = render(
            "list_notifications",
            Ok(AgentResult::Notifs {
                serial: "dev".into(),
                notifs: vec![
                    n("k1", Some("Settings"), "Lantern test 1", 1000),
                    n("k2", None, "Lantern test 2", 2000),
                ],
            }),
            &mut snaps,
        );
        assert_eq!(v["isError"], false);
        assert_eq!(
            text_of(&v),
            json!({"serial": "dev", "notifications": [
                {"key": "k1", "package": "com.android.settings", "user": 10, "app": "Settings",
                 "title": "Lantern test 1", "text": "Lantern test text", "when": 1000},
                {"key": "k2", "package": "com.android.settings", "user": 10,
                 "title": "Lantern test 2", "text": "Lantern test text", "when": 2000}]})
        );
        let v = render(
            "list_notifications",
            Ok(AgentResult::Notifs {
                serial: "dev".into(),
                notifs: vec![],
            }),
            &mut snaps,
        );
        assert_eq!(text_of(&v), json!({"serial": "dev", "notifications": []}));
    }

    /// P4: open_notification answers exactly open_app's result, and its window id is known
    /// afterwards: a later `tap` on it passes the id check.
    #[test]
    fn open_notification_window_joins_the_known_set() {
        let mut snaps = Snapshots::default();
        snaps.observe(1);
        assert_eq!(
            err_of(call(
                "tap",
                &json!({"window": 9, "x": 1, "y": 1}),
                &mut snaps
            ))
            .code,
            code::NO_WINDOW
        );
        let v = render(
            "open_notification",
            Ok(AgentResult::Opened {
                win: 9,
                reused: true,
            }),
            &mut snaps,
        );
        assert_eq!(
            text_of(&v),
            json!({"op": "opened", "win": 9, "reused": true})
        );
        assert_eq!(
            call("tap", &json!({"window": 9, "x": 1, "y": 1}), &mut snaps),
            Ok(AgentCall::Tap {
                win: 9,
                x: 1,
                y: 1,
                size: None
            })
        );
    }

    #[test]
    fn limits_8b() {
        let s = Duration::from_secs;
        assert_eq!(limit(&serial_call("unlock_phone")), s(8 + 80 + 5));
        assert_eq!(limit(&serial_call("read_clipboard")), s(8 + 80 + 5));
        assert_eq!(limit(&serial_call("write_clipboard")), s(8 + 80 + 5));
        assert_eq!(limit(&serial_call("list_notifications")), s(2 + 5));
        assert_eq!(limit(&serial_call("open_notification")), s(20 + 5));
        assert_eq!(
            limit(&serial_call("unlock_phone")),
            LOCK_LIMIT + UNLOCK_LIMIT + MCP_MARGIN
        );
        assert_eq!(
            limit(&serial_call("read_clipboard")),
            CLIP_LIMIT + UNLOCK_LIMIT + MCP_MARGIN
        );
        assert_eq!(
            limit(&serial_call("open_notification")),
            OPEN_LIMIT + MCP_MARGIN
        );
    }
}
