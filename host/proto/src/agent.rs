//! Agent messages (`lantern mcp` <-> lanternd), element trees and screenshots.
//!
//! Text read from a phone's screen (element text, descriptions), text an agent types, a node
//! list's JSON, a screenshot's bytes and an agent's clipboard text travel only inside [`UiText`],
//! [`UiTreeJson`], [`ShotPng`] and [`ClipText`], whose `Debug` prints the byte count only, and
//! [`UiNode`], whose `Debug` prints ids, bounds, flags and byte counts only; notification texts
//! stay [`NotifText`]. So a `{:?}` of any message that holds them (tracing's
//! `?field`, assert messages) never shows them.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{NotifText, PhoneState, MAX_UI_NODES, MAX_UI_TEXT, MAX_UI_TREE};

/// Defines a transparent string wrapper whose `Debug` prints `Name(<n> bytes)`.
macro_rules! redacting_string {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(s: String) -> Self {
                $name(s)
            }

            /// The string. Never log the result.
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

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({} bytes)"), self.0.len())
            }
        }
    };
}

redacting_string!(
    /// Text from an element tree (`text`, `desc`) or text an agent types: the bare string on the
    /// wire; `Debug` prints `UiText(<n> bytes)`. Read it only through [`UiText::expose`].
    UiText
);

redacting_string!(
    /// A node list as the helper sends it in `ui_tree_result.nodes`: a JSON array of [`UiNode`]
    /// carried as one string. `Debug` prints `UiTreeJson(<n> bytes)`; read it with
    /// [`UiTreeJson::parse`].
    UiTreeJson
);

redacting_string!(
    /// A screenshot: the base64 of a PNG (at most [`crate::MAX_SHOT_PNG`] bytes before base64).
    /// `Debug` prints `ShotPng(<n> bytes)`.
    ShotPng
);

redacting_string!(
    /// Clipboard text an agent reads or writes (`clip_write.text`, `clip_result.text`, the
    /// agent's `write_clip`/`clip`; at most [`crate::MAX_CLIP`] bytes): the bare string on the
    /// wire; `Debug` prints `ClipText(<n> bytes)`. Read it only through [`ClipText::expose`].
    ClipText
);

/// The helper's fresh read of the phone's lock (`lock_state.state`). `unknown`: the read failed
/// or was not sure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockRead {
    Locked,
    Unlocked,
    Unknown,
}

/// What `unlock_phone` found ([`AgentResult::Unlock`]): the phone was unlocked by the wait, was
/// already unlocked, or is still locked and waiting for him (with a detail from
/// [`unlock_detail`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockOutcome {
    Unlocked,
    AlreadyUnlocked,
    Waiting,
}

/// Why a [`UiTreeJson`] was refused. `Display` never quotes the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTreeError {
    /// Not a JSON array of nodes.
    Malformed,
    /// More than [`MAX_UI_NODES`] nodes.
    TooMany,
    /// A `t` or `d` over [`MAX_UI_TEXT`] bytes.
    TextTooLong,
    /// The string is over [`MAX_UI_TREE`] bytes.
    TooBig,
}

impl fmt::Display for UiTreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UiTreeError::Malformed => "node list is not a JSON array of nodes",
            UiTreeError::TooMany => "node list has too many nodes",
            UiTreeError::TextTooLong => "a node's text is too long",
            UiTreeError::TooBig => "node list is too big",
        })
    }
}

impl std::error::Error for UiTreeError {}

impl UiTreeJson {
    /// The nodes, checked against the caps. The size is checked before parsing; a parse error is
    /// reported as [`UiTreeError::Malformed`] only (serde_json's message would quote the input).
    pub fn parse(&self) -> Result<Vec<UiNode>, UiTreeError> {
        if self.len() > MAX_UI_TREE {
            return Err(UiTreeError::TooBig);
        }
        let nodes: Vec<UiNode> =
            serde_json::from_str(&self.0).map_err(|_| UiTreeError::Malformed)?;
        if nodes.len() > MAX_UI_NODES {
            return Err(UiTreeError::TooMany);
        }
        let too_long = |s: &Option<UiText>| s.as_ref().is_some_and(|s| s.len() > MAX_UI_TEXT);
        if nodes.iter().any(|n| too_long(&n.t) || too_long(&n.d)) {
            return Err(UiTreeError::TextTooLong);
        }
        Ok(nodes)
    }
}

/// One element of a window's tree. `i` is its index in the list, `p` its parent's (`-1` for a
/// root), `c` the class, `t` the text, `d` the content description, `r` the resource id, `b` its
/// bounds `[left, top, right, bottom]` in the display's pixels, and `f` its flags, one letter
/// each: `c` clickable, `l` long-clickable, `f` focusable, `F` focused, `e` editable, `k` checked,
/// `n` enabled, `s` scrollable, `S` selected, `p` password. `Debug` prints `i`, `p`, `b`, `f` and
/// the byte counts of `c`, `t`, `d`, `r`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiNode {
    pub i: u32,
    pub p: i32,
    pub c: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<UiText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d: Option<UiText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<String>,
    pub b: [i32; 4],
    pub f: String,
}

impl fmt::Debug for UiNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UiNode")
            .field("i", &self.i)
            .field("p", &self.p)
            .field("b", &self.b)
            .field("f", &self.f)
            .field("c_bytes", &self.c.len())
            .field("t_bytes", &self.t.as_ref().map(UiText::len))
            .field("d_bytes", &self.d.as_ref().map(UiText::len))
            .field("r_bytes", &self.r.as_ref().map(String::len))
            .finish()
    }
}

/// What an agent asks lanternd to do (`agent_call.call`). Coordinates are whole window pixels;
/// `size` is the `[w, h]` of the tree snapshot the point came from (lanternd refuses the action
/// with `stale_tree` when the window's size differs), absent for a plain point. `dx`/`dy` are in
/// wheel notches; `ms` is a gesture's duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AgentCall {
    ListPhones,
    Connect {
        serial: String,
    },
    Disconnect {
        serial: String,
    },
    ListApps {
        serial: String,
    },
    OpenApp {
        serial: String,
        pkg: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<u32>,
    },
    CloseWindow {
        win: u32,
    },
    ListWindows {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        serial: Option<String>,
    },
    ReadTree {
        win: u32,
    },
    Screenshot {
        win: u32,
    },
    Tap {
        win: u32,
        x: i32,
        y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[u32; 2]>,
    },
    LongPress {
        win: u32,
        x: i32,
        y: i32,
        ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[u32; 2]>,
    },
    Swipe {
        win: u32,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[u32; 2]>,
    },
    Scroll {
        win: u32,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[u32; 2]>,
    },
    Key {
        win: u32,
        keycode: u32,
    },
    /// The text is never logged; [`UiText`]'s `Debug` prints its size only.
    Type {
        win: u32,
        text: UiText,
    },
    /// Read the phone's lock and, when it is locked, wait for Plan 7's unlock outcome. Never
    /// makes an attempt of its own.
    Unlock {
        serial: String,
    },
    ReadClip {
        serial: String,
    },
    /// The text is never logged; [`ClipText`]'s `Debug` prints its size only.
    WriteClip {
        serial: String,
        text: ClipText,
    },
    ListNotifs {
        serial: String,
    },
    /// Open the listed notification `key` (a [`AgentNotif::key`]).
    OpenNotif {
        serial: String,
        key: String,
    },
}

/// lanternd's answer to an [`AgentCall`] (`agent_reply.ok`). Every action's result carries the
/// window's current size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AgentResult {
    Phones {
        phones: Vec<AgentPhone>,
    },
    Queued,
    Apps {
        serial: String,
        synced: bool,
        apps: Vec<AgentApp>,
    },
    Opened {
        win: u32,
        reused: bool,
    },
    Closed {
        win: u32,
    },
    Windows {
        windows: Vec<AgentWindow>,
    },
    Tree {
        win: u32,
        w: u32,
        h: u32,
        nodes: Vec<UiNode>,
        truncated: bool,
    },
    Shot {
        win: u32,
        w: u32,
        h: u32,
        scale: u32,
        png: ShotPng,
    },
    Done {
        win: u32,
        w: u32,
        h: u32,
    },
    /// `unlock`'s answer. `detail` (one of [`unlock_detail`]'s values) is absent when `None`.
    Unlock {
        serial: String,
        outcome: UnlockOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// `read_clip`'s answer: the phone's clipboard text (absent when the clipboard holds none);
    /// `sensitive` when the phone marked the clip sensitive. Never logged.
    Clip {
        serial: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<ClipText>,
        sensitive: bool,
    },
    /// `write_clip`'s answer: the phone's clipboard now holds the text.
    ClipWritten {
        serial: String,
    },
    /// `list_notifs`'s answer: the phone's current notifications, oldest first.
    Notifs {
        serial: String,
        notifs: Vec<AgentNotif>,
    },
}

/// One phone in [`AgentResult::Phones`]; `windows` are its open windows' ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPhone {
    pub serial: String,
    pub name: Option<String>,
    pub state: PhoneState,
    pub locked: bool,
    pub windows: Vec<u32>,
}

/// One launcher app in [`AgentResult::Apps`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentApp {
    pub pkg: String,
    pub user: u32,
    pub label: String,
    pub work: bool,
}

/// One notification in [`AgentResult::Notifs`]: `key` is the companion's opaque id, `label` the
/// app's launcher label (absent when unknown), `when` in ms since the epoch. `title` and `text`
/// are never logged; [`NotifText`]'s `Debug` prints their size only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNotif {
    pub key: String,
    pub pkg: String,
    pub user: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub title: NotifText,
    pub text: NotifText,
    pub when: u64,
}

/// One window in [`AgentResult::Windows`]; `opened` is whether its `opened` has arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWindow {
    pub win: u32,
    pub serial: String,
    pub pkg: String,
    pub user: u32,
    pub label: Option<String>,
    pub w: u32,
    pub h: u32,
    pub opened: bool,
}

/// A refused or failed [`AgentCall`] (`agent_reply.err`). `code` is one of [`code`]; `msg` is
/// for people and never quotes screen or typed text; `retry_ms` says when to try again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentError {
    pub code: String,
    pub msg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
}

impl AgentError {
    pub fn new(code: impl Into<String>, msg: impl Into<String>) -> Self {
        AgentError {
            code: code.into(),
            msg: msg.into(),
            retry_ms: None,
        }
    }
}

/// [`AgentError::code`] values.
pub mod code {
    pub const NOT_CONNECTED: &str = "not_connected";
    pub const NO_PHONE: &str = "no_phone";
    pub const NO_WINDOW: &str = "no_window";
    pub const NOT_OPENED: &str = "not_opened";
    pub const USER_ACTIVE: &str = "user_active";
    pub const BUSY: &str = "busy";
    pub const TOO_MANY: &str = "too_many";
    pub const TIMEOUT: &str = "timeout";
    pub const STALE_TREE: &str = "stale_tree";
    pub const OUTSIDE: &str = "outside";
    pub const UI_IN_USE: &str = "ui_in_use";
    pub const UI_UNAVAILABLE: &str = "ui_unavailable";
    pub const NO_CONTENT: &str = "no_content";
    pub const LOCKED: &str = "locked";
    pub const REFUSED_KEY: &str = "refused_key";
    /// No longer sent (design amendment 21: an agent's `type_text` needs no Lantern keyboard).
    /// Kept for old clients that match on it.
    pub const KEYBOARD_UNAVAILABLE: &str = "keyboard_unavailable";
    pub const SESSION_ENDED: &str = "session_ended";
    pub const WINDOW_CLOSED: &str = "window_closed";
    pub const OPEN_FAILED: &str = "open_failed";
    pub const NOT_ON_PHONE: &str = "not_on_phone";
    pub const TOO_LARGE: &str = "too_large";
    pub const BAD_REQUEST: &str = "bad_request";
    /// The window has no decoded picture yet (window -> lanternd `shot_result.code`).
    pub const NO_PICTURE: &str = "no_picture";
    /// The window could not encode its picture (window -> lanternd `shot_result.code`).
    pub const ENCODE_FAILED: &str = "encode_failed";
    /// `type_text`: no text field has input focus in the window (helper -> lanternd
    /// `ui_type_result.code`, design amendment 21).
    pub const NO_FIELD: &str = "no_field";
    /// `type_text`: the field did not take the text (the app ignored the set, or changed it).
    pub const NOT_APPLIED: &str = "not_applied";
    /// `type_text`: the type was over 1 s past its receipt before it ran or right before the
    /// set (the helper's UI queue, the attach, a fresh attach's window poll) and set nothing
    /// (helper -> lanternd `ui_type_result.code`); retryable, the reply to the agent carries
    /// `retry_ms` (fix 6 rounds 1 and 2).
    pub const STALE: &str = "stale";
    /// `unlock_phone`: the helper's fresh lock read was not sure (`lock_state.state: unknown`).
    pub const LOCK_UNKNOWN: &str = "lock_unknown";
    /// `unlock_phone`: the phone's unlock prompt is gone (Plan 7's unlock task is not running).
    pub const UNLOCK_UNAVAILABLE: &str = "unlock_unavailable";
    /// `read_clipboard`/`write_clipboard`: the phone's clipboard could not be read or set.
    pub const CLIP_UNAVAILABLE: &str = "clip_unavailable";
    /// Notification tools: the `notifications` setting is off.
    pub const NOTIFS_OFF: &str = "notifs_off";
    /// Notification tools: the phone's notifications do not reach the PC (`notif_state` is not
    /// ready).
    pub const NOTIFS_UNAVAILABLE: &str = "notifs_unavailable";
    /// `open_notification`: no listed notification has that key.
    pub const NO_NOTIFICATION: &str = "no_notification";
}

/// [`AgentResult::Unlock::detail`] values: a fixed list, so no helper reason, PIN, dialog text
/// or wallet value ever reaches an agent.
pub mod unlock_detail {
    /// The stretch had no automatic attempt.
    pub const NO_SAVED_PIN: &str = "no saved PIN";
    /// The stretch's one automatic attempt was used before this call.
    pub const SAVED_PIN_TRIED: &str = "saved PIN already tried";

    const UNLOCK_FAILED: &str = "unlock failed";

    /// The detail for an attempt that ended with the helper's `unlock_result.reason`: the reason
    /// itself when it is one of the known ones, else `unlock failed` (also for `None`).
    pub fn of(reason: Option<&str>) -> &'static str {
        const KNOWN: [&str; 5] = [
            "wrong PIN",
            "unlock not confirmed",
            "lock screen not reached",
            "lock state unknown",
            "busy",
        ];
        reason
            .and_then(|r| KNOWN.into_iter().find(|k| *k == r))
            .unwrap_or(UNLOCK_FAILED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_UI_TREE;

    fn node_json(i: u32, t: &str) -> String {
        format!(
            r#"{{"i":{i},"p":-1,"c":"android.widget.TextView","t":"{t}","b":[0,0,10,10],"f":"n"}}"#
        )
    }

    #[test]
    fn unlock_detail_maps_unknown_reasons() {
        for r in [
            "wrong PIN",
            "unlock not confirmed",
            "lock screen not reached",
            "lock state unknown",
            "busy",
            "unlock failed",
        ] {
            assert_eq!(unlock_detail::of(Some(r)), r);
        }
        for r in [
            None,
            Some("1234"),
            Some("no saved PIN"),
            Some("zq7-agent-secret-5813"),
        ] {
            assert_eq!(
                unlock_detail::of(r),
                "unlock failed",
                "{:?}",
                r.map(str::len)
            );
        }
        assert_eq!(unlock_detail::NO_SAVED_PIN, "no saved PIN");
        assert_eq!(unlock_detail::SAVED_PIN_TRIED, "saved PIN already tried");
    }

    #[test]
    fn ui_tree_json_parse_caps() {
        let two = UiTreeJson::new(
            r#"[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test","b":[24,96,696,160],"f":"cn"}]"#
                .into(),
        );
        let nodes = two.parse().unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[1].t.as_ref().unwrap().expose(), "Lantern test");
        assert_eq!(nodes[0].t, None);

        let many: Vec<String> = (0..2001).map(|i| node_json(i, "x")).collect();
        let many = UiTreeJson::new(format!("[{}]", many.join(",")));
        assert!(many.len() <= MAX_UI_TREE);
        assert_eq!(many.parse(), Err(UiTreeError::TooMany));

        let long = UiTreeJson::new(format!("[{}]", node_json(0, &"a".repeat(1025))));
        assert_eq!(long.parse(), Err(UiTreeError::TextTooLong));
        let at_cap = UiTreeJson::new(format!("[{}]", node_json(0, &"a".repeat(1024))));
        assert_eq!(at_cap.parse().unwrap().len(), 1);
        let long_d = UiTreeJson::new(format!(
            r#"[{{"i":0,"p":-1,"c":"x","d":"{}","b":[0,0,1,1],"f":""}}]"#,
            "a".repeat(1025)
        ));
        assert_eq!(long_d.parse(), Err(UiTreeError::TextTooLong));

        assert_eq!(
            UiTreeJson::new("{}".into()).parse(),
            Err(UiTreeError::Malformed)
        );

        // Over the cap is refused before parsing: this string is not even JSON.
        let big = UiTreeJson::new("x".repeat(MAX_UI_TREE + 1));
        assert_eq!(big.parse(), Err(UiTreeError::TooBig));

        for e in [
            UiTreeError::Malformed,
            UiTreeError::TooMany,
            UiTreeError::TextTooLong,
            UiTreeError::TooBig,
        ] {
            assert!(!e.to_string().is_empty());
        }
    }
}
