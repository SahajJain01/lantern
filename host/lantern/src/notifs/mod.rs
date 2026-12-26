//! A connected phone's notifications as KDE notifications: one task with its own session-bus
//! connection that shows, replaces and closes them per phone ([`table::Table`]), holds an app
//! back past its burst ([`table::Limiter`]), and turns a click into a [`NotifClick`] for
//! lanternd's run loop, with the activation token Plasma sent for it.
//!
//! The hub hands events over a bounded channel and never waits on this task; this task waits
//! on the notification server (5 s per call at most). Titles and texts are never logged: lines
//! carry serial, key, package, user, ids and counts.

pub mod table;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use futures_util::StreamExt;
use lantern_proto::NotifText;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use zbus::Connection;

use crate::connect::Health;
use crate::notices::{server_answers, Note, Notices, Signal, CLOSED_BY_CALL, CLOSED_DISMISSED};
use crate::settings::Settings;
use table::{texts, Limiter, Table, Tracked, BURST, REFILL};

/// The one action of a phone notification: a click on it (or its body).
pub const ACTION: &str = "default";
pub const ACTION_LABEL: &str = "Open";
/// How long an `ActivationToken` waits for its click.
pub const TOKEN_KEEP: Duration = Duration::from_secs(30);
/// Test seam: `1` in lanternd's environment accepts clicks from any sender (`busctl emit`).
pub const ANY_SENDER_ENV: &str = "LANTERN_TEST_NOTIF_ANY_SENDER";
/// How often an unhealthy task asks the server whether it is back (as the connect prompt).
const PROBE_EVERY: Duration = Duration::from_secs(3);

/// A phone notification to show (new, or an update of `key`). `Debug` shows the texts' sizes
/// only ([`NotifText`]).
#[derive(Debug, Clone)]
pub struct Shown {
    pub serial: String,
    /// The hub's number for the phone's session that sent it.
    pub session: u64,
    /// The companion's opaque key.
    pub key: String,
    pub pkg: String,
    pub user: u32,
    pub title: NotifText,
    pub text: NotifText,
    /// An alert-once update: only replaces a shown one, never counts against the limit.
    pub silent: bool,
    /// The phone's name.
    pub phone: String,
    /// The app's label.
    pub app: String,
    /// The app's Lantern menu entry (without `.desktop`), if it has one.
    pub desktop_entry: Option<String>,
}

#[derive(Debug)]
pub enum NotifEvent {
    Show(Box<Shown>),
    Removed {
        serial: String,
        key: String,
    },
    /// That phone's session number `session` ended: its notifications of that session and of
    /// any earlier one close; a later session's stay. (The hub may hand one over late, after
    /// the phone's next session already showed some.)
    SessionEnded {
        serial: String,
        session: u64,
    },
}

/// A click on a shown phone notification, for lanternd's run loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifClick {
    pub serial: String,
    pub session: u64,
    pub key: String,
    pub pkg: String,
    pub user: u32,
    /// The XDG activation token Plasma sent for this click (within [`TOKEN_KEEP`]).
    pub token: Option<String>,
}

/// The task's state between events and signals.
struct State {
    notices: Notices,
    table: Table,
    limiter: Limiter,
    /// Tokens of tracked ids only (so at most the table's size), with their arrival.
    tokens: HashMap<u32, (String, Instant)>,
    /// The [`Notices::server_generation`] the table's ids belong to.
    generation: u64,
}

impl State {
    async fn on_show(
        &mut self,
        shown: Shown,
        settings: &watch::Receiver<Settings>,
        health: &Health,
    ) {
        let Shown {
            serial,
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
        } = shown;
        if !settings.borrow().notifications {
            tracing::debug!(
                serial,
                key,
                pkg,
                user,
                "phone notification dropped: notifications are off"
            );
            return;
        }
        if !health.healthy() {
            tracing::debug!(
                serial,
                key,
                pkg,
                user,
                "phone notification dropped: no working notification server"
            );
            return;
        }
        let replaces = self.table.get(&serial, &key).map_or(0, |t| t.id);
        if silent {
            if replaces == 0 {
                tracing::debug!(
                    serial,
                    key,
                    pkg,
                    user,
                    "silent update of a notification not shown: dropped"
                );
                return;
            }
        } else {
            if !self
                .limiter
                .admit(&serial, &pkg, user, Instant::now().into_std())
            {
                // Counted; logged once when the stretch ends (`log_dropped`).
                return;
            }
            let dropped = self.limiter.take_dropped(&serial, &pkg, user);
            log_dropped(&serial, &pkg, user, dropped);
        }
        let (summary, body) = texts(title.expose(), text.expose(), &app);
        let (app_name, icon) = match desktop_entry {
            Some(_) => (app.as_str(), ""),
            None => (phone.as_str(), "smartphone"),
        };
        let id = self
            .notices
            .show(&Note {
                app_name,
                replaces,
                icon,
                summary: &summary,
                body: &body,
                actions: &[(ACTION, ACTION_LABEL)],
                desktop_entry: desktop_entry.as_deref(),
                origin: Some(&phone),
            })
            .await;
        self.follow_server();
        if id == 0 {
            health.set(false);
            // A failed replace keeps the entry: the old notification may still be on screen,
            // and its id is still the one to close.
            tracing::debug!(
                serial,
                key,
                pkg,
                user,
                replaces,
                "phone notification not shown"
            );
            return;
        }
        if replaces != 0 && id != replaces {
            self.tokens.remove(&replaces);
        }
        let tracked = Tracked {
            id,
            pkg: pkg.clone(),
            user,
            session,
            shown_at: self.notices.last_reply_serial(),
        };
        let evicted = self.table.insert(&serial, &key, tracked);
        tracing::info!(serial, pkg, user, id, replaces, "phone notification shown");
        if let Some(evicted) = evicted {
            // Nothing of a phone may outlive its session, and nobody tracks it any more.
            self.tokens.remove(&evicted.id);
            tracing::debug!(
                serial,
                id = evicted.id,
                "too many phone notifications: the oldest is closed"
            );
            self.notices.close(evicted.id).await;
        }
    }

    /// After a `Notify`: if another server instance answered (a restart), every tracked id and
    /// kept token belongs to the server that is gone. They are forgotten, not closed.
    fn follow_server(&mut self) {
        let generation = self.notices.server_generation();
        if generation == self.generation {
            return;
        }
        self.generation = generation;
        let forgotten = self.table.take_all().len();
        self.tokens.clear();
        tracing::info!(
            forgotten,
            "the notification server restarted: earlier phone notifications forgotten"
        );
    }

    async fn on_removed(&mut self, serial: &str, key: &str) {
        if let Some(t) = self.table.remove(serial, key) {
            self.tokens.remove(&t.id);
            tracing::debug!(serial, key, id = t.id, "phone notification removed");
            self.notices.close(t.id).await;
        }
    }

    /// Logs the over-limit counts of `serial`'s apps (every phone's with `None`): their
    /// stretches end with the session or the task.
    fn flush_dropped(&mut self, serial: Option<&str>) {
        for (serial, pkg, user, dropped) in self.limiter.take_all_dropped(serial) {
            log_dropped(&serial, &pkg, user, dropped);
        }
    }

    /// Closes `gone` concurrently (each bounded at 5 s).
    async fn close_all(&mut self, gone: Vec<Tracked>) -> usize {
        for t in &gone {
            self.tokens.remove(&t.id);
        }
        let notices = &self.notices;
        futures_util::future::join_all(gone.iter().map(|t| notices.close(t.id))).await;
        gone.len()
    }

    /// `serial`: the signal's serial number when the server that answered our last `Notify`
    /// sent it ([`Notices::server_serial`]), else `None`.
    fn on_signal(
        &mut self,
        signal: Signal,
        serial: Option<u32>,
        clicks: &mpsc::Sender<NotifClick>,
    ) {
        let now = Instant::now();
        match signal {
            Signal::Token { id, token } => {
                if self.table.by_id(id).is_none() {
                    return;
                }
                self.tokens
                    .retain(|_, (_, at)| now.duration_since(*at) < TOKEN_KEEP);
                self.tokens.insert(id, (token, now));
            }
            Signal::Action { id, key } => {
                if id == 0 || key != ACTION {
                    return;
                }
                let Some((serial, key, t)) = self.table.by_id(id) else {
                    return;
                };
                let token = self
                    .tokens
                    .remove(&id)
                    .filter(|(_, at)| now.duration_since(*at) < TOKEN_KEEP)
                    .map(|(token, _)| token);
                tracing::info!(
                    serial,
                    pkg = t.pkg,
                    user = t.user,
                    token = token.is_some(),
                    "phone notification clicked"
                );
                let click = NotifClick {
                    serial,
                    session: t.session,
                    key,
                    pkg: t.pkg,
                    user: t.user,
                    token,
                };
                if clicks.try_send(click).is_err() {
                    tracing::warn!(id, "phone notification click dropped: lanternd is busy");
                }
            }
            Signal::Closed { id, reason } => {
                // Decision 8: dismissed or closed by a call forgets it; expired or undefined
                // keeps it (still in Plasma's history, still clickable and closable).
                if reason != CLOSED_DISMISSED && reason != CLOSED_BY_CALL {
                    return;
                }
                // M1: the server sent this close before its reply to the id's latest showing
                // (an update re-showed it after a dismissal): it closed the old popup, not the
                // one now shown, which stays tracked.
                let older = self
                    .table
                    .by_id(id)
                    .is_some_and(|(_, _, t)| serial.is_some_and(|serial| serial < t.shown_at));
                if older {
                    tracing::debug!(
                        id,
                        reason,
                        "phone notification closed before its re-show: kept"
                    );
                    return;
                }
                if self.table.forget_id(id) {
                    self.tokens.remove(&id);
                    tracing::debug!(
                        id,
                        reason,
                        "phone notification closed on the desktop: forgotten"
                    );
                }
            }
        }
    }
}

/// The one line of an over-limit stretch of (serial, pkg, user) that ended: how many were
/// dropped (nothing if none).
fn log_dropped(serial: &str, pkg: &str, user: u32, dropped: u32) {
    if dropped > 0 {
        tracing::info!(
            serial,
            user,
            "phone notifications from {pkg} over the rate limit: {dropped} dropped"
        );
    }
}

/// Shows `events` until the channel closes, then closes every shown notification
/// concurrently and returns. Clicks go to `clicks` (`try_send`). Shows are dropped while
/// `settings` has notifications off (switching it off closes all) or while `health` is
/// unhealthy (asked every 3 s meanwhile). `any_sender` is the test seam
/// ([`ANY_SENDER_ENV`]): accept clicks and signals from any sender.
pub async fn run(
    conn: Connection,
    mut events: mpsc::Receiver<NotifEvent>,
    clicks: mpsc::Sender<NotifClick>,
    mut settings: watch::Receiver<Settings>,
    health: Health,
    any_sender: bool,
) -> Result<()> {
    let (mut notices, mut signals) = Notices::new(conn).await?;
    if any_sender {
        tracing::warn!(
            "test seam {ANY_SENDER_ENV}=1: phone notification clicks are accepted from any sender"
        );
    }
    notices.set_any_sender(any_sender);
    let probe = {
        let conn = notices.connection().clone();
        let health = health.clone();
        AbortOnDrop(tokio::spawn(async move {
            loop {
                if !health.healthy() && server_answers(&conn).await {
                    health.set(true);
                }
                tokio::time::sleep(PROBE_EVERY).await;
            }
        }))
    };
    let generation = notices.server_generation();
    let mut state = State {
        notices,
        generation,
        table: Table::new(),
        limiter: Limiter::new(BURST, REFILL),
        tokens: HashMap::new(),
    };
    // Whether the settings sender (and the signal stream) can still deliver.
    let (mut watching, mut listening) = (true, true);
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { break };
                match event {
                    NotifEvent::Show(shown) => state.on_show(*shown, &settings, &health).await,
                    NotifEvent::Removed { serial, key } => state.on_removed(&serial, &key).await,
                    NotifEvent::SessionEnded { serial, session } => {
                        state.flush_dropped(Some(&serial));
                        let gone = state.table.take_phone(&serial, session);
                        let count = state.close_all(gone).await;
                        if count > 0 {
                            tracing::info!(serial, session, count, "session ended: its phone notifications closed");
                        }
                    }
                }
            }
            changed = settings.changed(), if watching => {
                if changed.is_err() {
                    watching = false;
                    continue;
                }
                if !settings.borrow_and_update().notifications {
                    let gone = state.table.take_all();
                    let count = state.close_all(gone).await;
                    tracing::info!(count, "phone notifications switched off: closed");
                }
            }
            message = signals.next(), if listening => {
                match message {
                    Some(Ok(message)) => {
                        if let Some(signal) = state.notices.signal(&message) {
                            let serial = state.notices.server_serial(&message);
                            state.on_signal(signal, serial, &clicks);
                        }
                    }
                    Some(Err(_)) => {}
                    None => listening = false,
                }
            }
        }
    }
    drop(probe);
    // lanternd is stopping: nothing it shows may outlive it.
    state.flush_dropped(None);
    let gone = state.table.take_all();
    let count = state.close_all(gone).await;
    if count > 0 {
        tracing::debug!(count, "phone notifications closed at exit");
    }
    Ok(())
}

/// Aborts the task when dropped.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts [`run`] on its own session-bus connection (5 s to connect). Without a bus there are
/// no phone notifications: one warning, and `None`. Reads [`ANY_SENDER_ENV`] once, here.
pub async fn spawn(
    events: mpsc::Receiver<NotifEvent>,
    clicks: mpsc::Sender<NotifClick>,
    settings: watch::Receiver<Settings>,
    health: Health,
) -> Option<JoinHandle<()>> {
    const TIMEOUT: Duration = Duration::from_secs(5);
    let any_sender = std::env::var(ANY_SENDER_ENV).is_ok_and(|v| v == "1");
    let conn = match tokio::time::timeout(TIMEOUT, Connection::session()).await {
        Ok(Ok(conn)) => conn,
        Ok(Err(error)) => {
            tracing::warn!("no phone notifications: {error}");
            return None;
        }
        Err(_) => {
            tracing::warn!(
                "no phone notifications: the session bus did not answer within {TIMEOUT:?}"
            );
            return None;
        }
    };
    Some(tokio::spawn(async move {
        if let Err(error) = run(conn, events, clicks, settings, health, any_sender).await {
            tracing::warn!(error = format!("{error:#}"), "phone notifications stopped");
        }
    }))
}
