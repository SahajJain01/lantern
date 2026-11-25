//! Notifications with actions, straight on `org.freedesktop.Notifications` (`notify-send`
//! can't wait for a click, and its texts are process arguments): lanternd's own (the unlock
//! prompt's and the connect prompt's, [`Notices::notify`]) and the phone's
//! ([`Notices::show`]). Every call has a 5 s timeout, so a hung server can't block a prompt for
//! longer; without a server each call fails quietly after one warning. Summaries and bodies are
//! never logged: a phone's are its notification's title and text.

use std::borrow::Cow;
use std::collections::HashMap;

use anyhow::Result;
use zbus::names::{BusName, UniqueName, WellKnownName};
use zbus::zvariant::Value;
use zbus::{Connection, MatchRule, MessageStream};

const BUS: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// How long a notification server call may take (it blocks the caller's loop meanwhile).
pub const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// `NotificationClosed` reasons (Desktop Notifications spec): it expired (Plasma moved it to
/// its history).
pub const CLOSED_EXPIRED: u32 = 1;
/// The user dismissed it.
pub const CLOSED_DISMISSED: u32 = 2;
/// A `CloseNotification` call closed it.
pub const CLOSED_BY_CALL: u32 = 3;
/// Undefined or reserved.
pub const CLOSED_UNDEFINED: u32 = 4;

/// A signal of the notification server, read by [`Notices::signal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// `ActionInvoked(id, key)`: a click on action `key`.
    Action { id: u32, key: String },
    /// `NotificationClosed(id, reason)`, reason one of the `CLOSED_*` values.
    Closed { id: u32, reason: u32 },
    /// `ActivationToken(id, token)`: the XDG activation token for the click that follows. The
    /// same body shape as `ActionInvoked`, and never an action.
    Token { id: u32, token: String },
}

/// A notification for [`Notices::show`].
pub struct Note<'a> {
    pub app_name: &'a str,
    /// The id it replaces (0: a new one).
    pub replaces: u32,
    pub icon: &'a str,
    /// Plain text in Plasma.
    pub summary: &'a str,
    /// Markup: escape it ([`escape_markup`]).
    pub body: &'a str,
    /// (key, label) pairs.
    pub actions: &'a [(&'a str, &'a str)],
    /// Hint `desktop-entry`: the app's menu entry (its name and icon in Plasma).
    pub desktop_entry: Option<&'a str>,
    /// Hint `x-kde-origin-name`: where it comes from (the phone's name).
    pub origin: Option<&'a str>,
}

/// `text` with `&`, `<` and `>` escaped, so Plasma's notification markup shows it as typed
/// (a phone or app name like `A&B <1>`).
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// `text` with every U+0000 replaced by U+FFFD: D-Bus forbids NUL in a string, and the bus
/// drops a connection that sends one (any phone app can put one in a title).
fn no_nul(text: &str) -> Cow<'_, str> {
    if text.contains('\0') {
        Cow::Owned(text.replace('\0', "\u{FFFD}"))
    } else {
        Cow::Borrowed(text)
    }
}

/// The notification server as a prompt uses it.
pub struct Notices {
    conn: Connection,
    /// The server's unique name, from its last reply: only its signals count, and every call
    /// carrying an id goes to it (the server instance that issued the id).
    server: Option<UniqueName<'static>>,
    /// Whether the missing-server warning was logged (reset by the next success).
    warned: bool,
    /// Test seam: accept signals from any sender (see [`Self::set_any_sender`]).
    any_sender: bool,
    /// See [`Self::server_generation`].
    generation: u64,
    /// The server's serial number of its reply to the last successful `Notify` (see
    /// [`Self::last_reply_serial`]).
    last_reply_serial: u32,
}

impl Notices {
    /// Notices on `conn`, and the stream of every signal of the notification interface on its
    /// path (filter it with [`Self::signal`] or [`Self::action`]).
    pub async fn new(conn: Connection) -> Result<(Notices, MessageStream)> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(BUS)?
            .path(PATH)?
            .build();
        let actions = MessageStream::for_match_rule(rule, &conn, None).await?;
        Ok((
            Notices {
                conn,
                server: None,
                warned: false,
                any_sender: false,
                generation: 0,
                last_reply_serial: 0,
            },
            actions,
        ))
    }

    /// Shows (or, with `replaces` != 0, replaces) one of Lantern's own notifications with
    /// `actions` as (key, label) pairs. Its id, or 0 if the server didn't answer within 5 s (one
    /// warning until the next success).
    pub async fn notify(
        &mut self,
        replaces: u32,
        summary: &str,
        body: &str,
        actions: &[(&str, &str)],
    ) -> u32 {
        self.show(&Note {
            app_name: "Lantern",
            replaces,
            icon: "smartphone",
            summary,
            body,
            actions,
            desktop_entry: None,
            origin: None,
        })
        .await
    }

    /// Shows (or replaces) `note`: hints urgency 1 (normal) plus its `desktop-entry` and
    /// `x-kde-origin-name`, never expiring by itself (timeout -1). Its id, or 0 if the server
    /// didn't answer within 5 s (one warning until the next success). Logs ids only.
    ///
    /// An id is only ever used with the server instance that issued it: a replace goes to that
    /// server's unique name, and if it has left the bus (a restart), `note` is shown as a new
    /// notification instead. When a different server answers than before,
    /// [`Self::server_generation`] moves on.
    pub async fn show(&mut self, note: &Note<'_>) -> u32 {
        // Without a known server no id can be live: nothing to replace.
        let mut replaces = if self.server.is_some() {
            note.replaces
        } else {
            0
        };
        let mut reply = self.call_notify(note, replaces).await;
        if replaces != 0 && matches!(&reply, Err(error) if server_gone(error)) {
            tracing::info!(
                replaces,
                "the notification server that showed it is gone: shown as a new one"
            );
            replaces = 0;
            reply = self.call_notify(note, 0).await;
        }
        match reply.and_then(|reply| {
            let sender = reply.header().sender().map(|s| s.to_owned());
            let serial = reply.primary_header().serial_num().get();
            reply
                .body()
                .deserialize::<u32>()
                .map(|id| (id, sender, serial))
        }) {
            Ok((id, sender, serial)) => {
                self.last_reply_serial = serial;
                tracing::info!(id, replaces, "notification shown");
                if let Some(sender) = sender {
                    if self.server.as_ref().is_some_and(|server| *server != sender) {
                        self.generation += 1;
                        tracing::info!(
                            generation = self.generation,
                            "another notification server answers (a restart): earlier ids are void"
                        );
                    }
                    self.server = Some(sender);
                }
                self.warned = false;
                id
            }
            Err(error) => {
                if !self.warned {
                    // The error is zbus's (a D-Bus error name and the server's message, or the
                    // timeout); it never quotes the call's arguments.
                    tracing::warn!(%error, replaces, "notification not shown (no notification server?)");
                    self.warned = true;
                }
                0
            }
        }
    }

    /// One `Notify` call (5 s at most): a replace to the server that issued `replaces`, a new
    /// one to whichever server owns the well-known name.
    /// Every string goes out through [`no_nul`].
    async fn call_notify(&self, note: &Note<'_>, replaces: u32) -> zbus::Result<zbus::Message> {
        let desktop_entry = note.desktop_entry.map(no_nul);
        let origin = note.origin.map(no_nul);
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("urgency", Value::U8(1));
        if let Some(entry) = &desktop_entry {
            hints.insert("desktop-entry", Value::from(&**entry));
        }
        if let Some(origin) = &origin {
            hints.insert("x-kde-origin-name", Value::from(&**origin));
        }
        let actions: Vec<Cow<'_, str>> = note
            .actions
            .iter()
            .flat_map(|(key, label)| [no_nul(key), no_nul(label)])
            .collect();
        let actions: Vec<&str> = actions.iter().map(|a| &**a).collect();
        let (app_name, icon) = (no_nul(note.app_name), no_nul(note.icon));
        let (summary, body) = (no_nul(note.summary), no_nul(note.body));
        let message = (
            &*app_name, replaces, &*icon, &*summary, &*body, actions, hints, -1i32,
        );
        let Some(destination) = self.destination(replaces != 0) else {
            return Err(zbus::Error::Failure("no notification server yet".into()));
        };
        tokio::time::timeout(
            CALL_TIMEOUT,
            self.conn
                .call_method(Some(destination), PATH, Some(BUS), "Notify", &message),
        )
        .await
        .unwrap_or_else(|_| Err(zbus::Error::Failure("no reply in time".into())))
    }

    /// Where a call goes: one carrying an id to the server that issued it (`None` before any
    /// server answered), any other to the well-known name.
    fn destination(&self, carries_id: bool) -> Option<BusName<'static>> {
        if carries_id {
            self.server.clone().map(BusName::Unique)
        } else {
            Some(BusName::WellKnown(
                WellKnownName::from_static_str_unchecked(BUS),
            ))
        }
    }

    /// The serial number the server gave its reply to the last successful [`Self::show`]. One
    /// sender numbers its messages in the order it sends them, so a signal of that server with
    /// a lower number ([`Self::server_serial`]) was sent before that reply.
    pub fn last_reply_serial(&self) -> u32 {
        self.last_reply_serial
    }

    /// `message`'s serial number when the server that answered our last `Notify` sent it
    /// (`None` from any other sender, e.g. through the test seam): only then is it comparable
    /// with [`Self::last_reply_serial`].
    pub fn server_serial(&self, message: &zbus::Message) -> Option<u32> {
        let header = message.header();
        let sender = header.sender()?;
        (Some(sender) == self.server.as_ref()).then(|| message.primary_header().serial_num().get())
    }

    /// Changes whenever a different notification server answers `Notify` than the one before
    /// (it restarted). Every id handed out before belongs to a server that is gone: forget
    /// them without closing anything.
    pub fn server_generation(&self) -> u64 {
        self.generation
    }

    /// Closes notification `id` (0: nothing) on the server that issued it, within 5 s; a
    /// failure (also: that server is gone) is only logged.
    pub async fn close(&self, id: u32) {
        if id == 0 {
            return;
        }
        let Some(destination) = self.destination(true) else {
            return;
        };
        let reply = tokio::time::timeout(
            CALL_TIMEOUT,
            self.conn
                .call_method(Some(destination), PATH, Some(BUS), "CloseNotification", &id),
        )
        .await;
        match reply {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::debug!(%error, id, "could not close the notification"),
            Err(_) => tracing::debug!(id, "closing the notification timed out"),
        }
    }

    /// The notification server's signal in `message`: `ActionInvoked`, `NotificationClosed` or
    /// `ActivationToken` (told apart by member, never by body), from the server that answered
    /// our last `Notify` (any sender with [`Self::set_any_sender`]). `None` for any other
    /// member, sender or a malformed body.
    pub fn signal(&self, message: &zbus::Message) -> Option<Signal> {
        let header = message.header();
        if !self.any_sender {
            let sender = header.sender()?;
            if Some(sender) != self.server.as_ref() {
                return None;
            }
        }
        let body = message.body();
        match header.member()?.as_str() {
            "ActionInvoked" => {
                let (id, key) = body.deserialize::<(u32, String)>().ok()?;
                Some(Signal::Action { id, key })
            }
            "NotificationClosed" => {
                let (id, reason) = body.deserialize::<(u32, u32)>().ok()?;
                Some(Signal::Closed { id, reason })
            }
            "ActivationToken" => {
                let (id, token) = body.deserialize::<(u32, String)>().ok()?;
                Some(Signal::Token { id, token })
            }
            _ => None,
        }
    }

    /// `(id, action)` of an `ActionInvoked` that [`Self::signal`] accepts; `None` for anything
    /// else.
    pub fn action(&self, message: &zbus::Message) -> Option<(u32, String)> {
        match self.signal(message)? {
            Signal::Action { id, key } => Some((id, key)),
            _ => None,
        }
    }

    /// Test seam (`LANTERN_TEST_NOTIF_ANY_SENDER`): accept signals from any sender, so a test
    /// can click with `busctl emit`. Off by default; set once at start, never per message.
    pub fn set_any_sender(&mut self, on: bool) {
        self.any_sender = on;
    }

    /// The bus connection (for [`server_answers`] from another task).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

/// Whether `error` says the destination is no longer on the bus (the server that issued an id
/// exited).
fn server_gone(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, _, _)
        if matches!(name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner"))
}

/// Whether a notification server answers `GetServerInformation` within 5 s.
pub async fn server_answers(conn: &Connection) -> bool {
    let reply = tokio::time::timeout(
        CALL_TIMEOUT,
        conn.call_method(Some(BUS), PATH, Some(BUS), "GetServerInformation", &()),
    )
    .await;
    matches!(reply, Ok(Ok(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_markup_escapes_amp_lt_gt() {
        assert_eq!(escape_markup("A&B <1>"), "A&amp;B &lt;1&gt;");
        assert_eq!(escape_markup("Xiaomi 11T Pro"), "Xiaomi 11T Pro");
        assert_eq!(escape_markup("&amp;"), "&amp;amp;");
        assert_eq!(escape_markup(""), "");
    }

    #[test]
    fn no_nul_replaces_every_nul() {
        assert_eq!(no_nul("a\0b\0"), "a\u{FFFD}b\u{FFFD}");
        assert_eq!(no_nul("\0"), "\u{FFFD}");
        assert!(matches!(no_nul("plain"), Cow::Borrowed("plain")));
    }
}
