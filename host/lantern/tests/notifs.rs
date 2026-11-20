//! The phone-notifications task against a private `dbus-daemon` (never the real session bus)
//! and the fake `org.freedesktop.Notifications`: texts and hints, replace and close per phone,
//! the rate limit, the setting, and clicks (with activation tokens) as `NotifClick`s.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{capture, emit_action, emit_closed, emit_token, wait_for, Bus, Call};
use lantern::connect::Health;
use lantern::notifs::{self, NotifClick, NotifEvent, Shown, TOKEN_KEEP};
use lantern::settings::Settings;
use lantern_proto::NotifText;
use tokio::sync::{mpsc, watch};
use zbus::Connection;

const TITLE: &str = "Synthetic title lantern-test-title";
const TEXT: &str = "lantern-test-text <b>&";
const EVENTS: usize = 64;

struct Rig {
    bus: Bus,
    server: Connection,
    calls: Arc<Mutex<Vec<Call>>>,
    answers: Arc<AtomicBool>,
    /// While set, the server's `Notify` fails.
    fail: Arc<AtomicBool>,
    /// While set, a replacing `Notify` is answered after a `NotificationClosed(id, 2)`.
    dismiss: Arc<AtomicBool>,
    events: Option<mpsc::Sender<NotifEvent>>,
    clicks: mpsc::Receiver<NotifClick>,
    settings: watch::Sender<Settings>,
    health: Health,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Rig {
    /// The task with a healthy server.
    async fn start(any_sender: bool) -> Self {
        let rig = Self::start_with(true, any_sender).await;
        wait_for("healthy", Duration::from_secs(5), || {
            rig.health.healthy().then_some(())
        })
        .await;
        rig
    }

    async fn start_with(answers: bool, any_sender: bool) -> Self {
        let bus = Bus::start();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(AtomicBool::new(answers));
        let fail = Arc::new(AtomicBool::new(false));
        let dismiss = Arc::new(AtomicBool::new(false));
        let server = bus
            .serve_notes_dismissing(
                calls.clone(),
                answers.clone(),
                fail.clone(),
                dismiss.clone(),
            )
            .await;
        let (events, events_rx) = mpsc::channel(EVENTS);
        let (clicks_tx, clicks) = mpsc::channel(8);
        let (settings, settings_rx) = watch::channel(Settings::default());
        let health = Health::new();
        let conn = bus.connect().await;
        let task = tokio::spawn(notifs::run(
            conn,
            events_rx,
            clicks_tx,
            settings_rx,
            health.clone(),
            any_sender,
        ));
        Self {
            bus,
            server,
            calls,
            answers,
            fail,
            dismiss,
            events: Some(events),
            clicks,
            settings,
            health,
            task,
        }
    }

    async fn send(&self, event: NotifEvent) {
        self.events.as_ref().unwrap().send(event).await.unwrap();
    }

    /// Waits until the task has taken every event sent so far (it handles each up to its first
    /// D-Bus call before it takes the next, and a dropped one has none).
    async fn drained(&self) {
        let events = self.events.as_ref().unwrap();
        wait_for("events taken", Duration::from_secs(5), || {
            (events.capacity() == EVENTS).then_some(())
        })
        .await;
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn notifies(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Notify { .. }))
            .collect()
    }

    fn closes(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Close(id) => Some(id),
                _ => None,
            })
            .collect();
        ids.sort();
        ids
    }

    async fn notify(&self, n: usize) -> Call {
        wait_for("Notify", Duration::from_secs(5), || {
            self.notifies().get(n - 1).cloned()
        })
        .await
    }

    async fn notify_id(&self, n: usize) -> u32 {
        match self.notify(n).await {
            Call::Notify { id, .. } => id,
            _ => unreachable!(),
        }
    }

    async fn wait_closed(&self, id: u32) {
        wait_for("CloseNotification", Duration::from_secs(5), || {
            self.calls().contains(&Call::Close(id)).then_some(())
        })
        .await;
    }

    async fn next_click(&mut self) -> NotifClick {
        tokio::time::timeout(Duration::from_secs(5), self.clicks.recv())
            .await
            .expect("no click within 5 s")
            .unwrap()
    }

    async fn assert_no_click(&mut self) {
        if let Ok(click) =
            tokio::time::timeout(Duration::from_millis(500), self.clicks.recv()).await
        {
            panic!("unexpected click for key {:?}", click.map(|c| c.key));
        }
    }

    /// The notification server restarts: the old one leaves the bus, and a new one (a new
    /// unique name, ids from 1 again) records into fresh `calls`, which the rig reads from now
    /// on.
    async fn restart_server(&mut self) {
        let old = std::mem::replace(&mut self.server, self.bus.connect().await);
        self.calls = Arc::new(Mutex::new(Vec::new()));
        self.server = self
            .bus
            .restart_notes(old, self.calls.clone(), self.answers.clone())
            .await;
    }

    /// Ends the events channel and waits (at most `within`) for `run` to return.
    async fn finish(&mut self, within: Duration) {
        self.events.take();
        let task = std::mem::replace(&mut self.task, tokio::spawn(async { Ok(()) }));
        tokio::time::timeout(within, task)
            .await
            .expect("run did not end in time")
            .unwrap()
            .unwrap();
    }
}

fn shown(serial: &str, key: &str, pkg: &str) -> Shown {
    Shown {
        serial: serial.into(),
        session: 7,
        key: key.into(),
        pkg: pkg.into(),
        user: 0,
        title: NotifText::new(TITLE.into()),
        text: NotifText::new(TEXT.into()),
        silent: false,
        phone: "Test Phone".into(),
        app: "Chat".into(),
        desktop_entry: Some("lantern.s1.com.example.chat".into()),
    }
}

fn show(serial: &str, key: &str, pkg: &str) -> NotifEvent {
    NotifEvent::Show(Box::new(shown(serial, key, pkg)))
}

fn removed(serial: &str, key: &str) -> NotifEvent {
    NotifEvent::Removed {
        serial: serial.into(),
        key: key.into(),
    }
}

fn hints(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

const PKG: &str = "com.example.chat";

// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn shows_title_and_escaped_body_with_hints() {
    let rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    assert_eq!(
        rig.notify(1).await,
        Call::Notify {
            id: 1,
            app_name: "Chat".into(),
            replaces: 0,
            icon: "".into(),
            summary: TITLE.into(),
            body: "lantern-test-text &lt;b&gt;&amp;".into(),
            actions: vec!["default".into(), "Open".into()],
            urgency: Some(1),
            hints: hints(&[
                ("desktop-entry", "lantern.s1.com.example.chat"),
                ("x-kde-origin-name", "Test Phone"),
            ]),
        }
    );
}

#[tokio::test]
async fn no_menu_entry_shows_under_the_phone() {
    let rig = Rig::start(false).await;
    let mut note = shown("s1", "k1", PKG);
    note.desktop_entry = None;
    note.title = NotifText::new("  ".into());
    rig.send(NotifEvent::Show(Box::new(note))).await;
    match rig.notify(1).await {
        Call::Notify {
            app_name,
            icon,
            summary,
            hints: got,
            ..
        } => {
            assert_eq!(app_name, "Test Phone");
            assert_eq!(icon, "smartphone");
            assert_eq!(summary, "Chat", "a blank title shows the app label");
            assert_eq!(got, hints(&[("x-kde-origin-name", "Test Phone")]));
        }
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn update_replaces_by_id() {
    let rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let first = rig.notify_id(1).await;
    rig.send(show("s1", "k1", PKG)).await;
    match rig.notify(2).await {
        Call::Notify { id, replaces, .. } => {
            assert_eq!(replaces, first);
            assert_eq!(id, first);
        }
        _ => unreachable!(),
    }
    // The same key on another phone is another notification.
    rig.send(show("s2", "k1", PKG)).await;
    match rig.notify(3).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn removed_closes() {
    let rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    // Another phone's key of the same name is not this one.
    rig.send(removed("s2", "k1")).await;
    rig.send(removed("s1", "k1")).await;
    rig.wait_closed(id).await;
    // Forgotten: the next show of that key is new, and a second removal closes nothing.
    rig.send(removed("s1", "k1")).await;
    rig.send(show("s1", "k1", PKG)).await;
    match rig.notify(2).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
    assert_eq!(rig.closes(), [id]);
}

#[tokio::test]
async fn session_end_closes_only_that_phone() {
    let rig = Rig::start(false).await;
    rig.send(show("a", "k1", PKG)).await;
    rig.send(show("a", "k2", PKG)).await;
    rig.send(show("b", "k1", PKG)).await;
    let (a1, a2, b1) = (
        rig.notify_id(1).await,
        rig.notify_id(2).await,
        rig.notify_id(3).await,
    );
    rig.send(NotifEvent::SessionEnded {
        serial: "a".into(),
        session: 7,
    })
    .await;
    rig.wait_closed(a1).await;
    rig.wait_closed(a2).await;
    rig.drained().await;
    let mut want = vec![a1, a2];
    want.sort();
    assert_eq!(rig.closes(), want, "b's notification stays");
    // b's is still tracked: its removal closes it.
    rig.send(removed("b", "k1")).await;
    rig.wait_closed(b1).await;
    // a's were forgotten: a's removals close nothing more.
    rig.send(removed("a", "k1")).await;
    rig.send(show("a", "k3", PKG)).await;
    rig.notify(4).await;
    want.push(b1);
    want.sort();
    assert_eq!(rig.closes(), want);
}

#[tokio::test]
async fn setting_off_closes_all_and_drops_new() {
    let rig = Rig::start(false).await;
    rig.send(show("a", "k1", PKG)).await;
    rig.send(show("b", "k1", PKG)).await;
    let (a, b) = (rig.notify_id(1).await, rig.notify_id(2).await);
    rig.settings.send_modify(|s| s.notifications = false);
    rig.wait_closed(a).await;
    rig.wait_closed(b).await;
    rig.send(show("a", "dropped", PKG)).await;
    rig.drained().await;
    rig.settings.send_modify(|s| s.notifications = true);
    rig.send(show("a", "k2", PKG)).await;
    match rig.notify(3).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
    rig.drained().await;
    assert_eq!(rig.notifies().len(), 3, "the show while off was dropped");
}

/// Review focus 1: 20 new keys of one app at once show 5; after one refill (2 s, the clock
/// advanced, not slept) one more shows.
#[tokio::test]
async fn burst_of_twenty_shows_five_then_one_per_refill() {
    let rig = Rig::start(false).await;
    let start = std::time::Instant::now();
    for i in 0..20 {
        rig.send(show("s1", &format!("k{i}"), PKG)).await;
    }
    rig.notify(5).await;
    rig.drained().await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(rig.notifies().len(), 5);
    // Another app of the same phone has its own burst.
    rig.send(show("s1", "other", "com.example.other")).await;
    rig.notify(6).await;
    // One refill later (the paused clock moved 2.1 s at once).
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(2100)).await;
    tokio::time::resume();
    rig.send(show("s1", "k20", PKG)).await;
    rig.notify(7).await;
    rig.send(show("s1", "k21", PKG)).await;
    rig.drained().await;
    assert_eq!(rig.notifies().len(), 7, "one per refill");
}

#[tokio::test]
async fn silent_update_replaces_tracked_and_drops_untracked() {
    let rig = Rig::start(false).await;
    for i in 0..5 {
        rig.send(show("s1", &format!("k{i}"), PKG)).await;
    }
    let first = rig.notify_id(1).await;
    rig.notify(5).await;
    // The burst is spent, yet a silent update of a tracked key still replaces it.
    let mut update = shown("s1", "k0", PKG);
    update.silent = true;
    rig.send(NotifEvent::Show(Box::new(update))).await;
    match rig.notify(6).await {
        Call::Notify { id, replaces, .. } => {
            assert_eq!(replaces, first);
            assert_eq!(id, first);
        }
        _ => unreachable!(),
    }
    // A silent one for a key that isn't shown is dropped, even with the burst to spare.
    let mut fresh = shown("s1", "untracked", "com.example.other");
    fresh.silent = true;
    rig.send(NotifEvent::Show(Box::new(fresh))).await;
    rig.drained().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.notifies().len(), 6);
}

/// Decision 8, review focus 5: dismissed (2) forgets the key, expired (1) keeps it.
#[tokio::test]
async fn dismissed_forgets_expired_keeps() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    rig.send(show("s1", "k2", PKG)).await;
    let (dismissed, expired) = (rig.notify_id(1).await, rig.notify_id(2).await);
    emit_closed(&rig.server, dismissed, 2).await;
    emit_closed(&rig.server, expired, 1).await;
    // A click on k2 after the signals: once it is here, both signals were handled.
    emit_action(&rig.server, expired, "default").await;
    assert_eq!(
        rig.next_click().await.key,
        "k2",
        "an expired one is still clickable"
    );
    rig.send(removed("s1", "k1")).await;
    rig.send(removed("s1", "k2")).await;
    rig.wait_closed(expired).await;
    rig.drained().await;
    assert_eq!(
        rig.closes(),
        [expired],
        "the dismissed one is not closed again"
    );
    // Reason 3 forgets too; 4 keeps.
    rig.send(show("s1", "k3", PKG)).await;
    rig.send(show("s1", "k4", PKG)).await;
    let (by_call, undefined) = (rig.notify_id(3).await, rig.notify_id(4).await);
    emit_closed(&rig.server, by_call, 3).await;
    emit_closed(&rig.server, undefined, 4).await;
    emit_action(&rig.server, undefined, "default").await;
    assert_eq!(rig.next_click().await.key, "k4");
    rig.send(removed("s1", "k3")).await;
    rig.send(removed("s1", "k4")).await;
    rig.wait_closed(undefined).await;
    rig.drained().await;
    assert_eq!(rig.closes(), [expired, undefined]);
}

/// M1: he dismisses a popup while an update of it is on its way. The server's
/// `NotificationClosed` was sent before its reply to the re-show, so it must not make the task
/// forget the re-shown notification: it stays clickable and closable.
#[tokio::test]
async fn dismiss_racing_an_update_keeps_the_reshown_one() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    rig.dismiss.store(true, Ordering::SeqCst);
    rig.send(show("s1", "k1", PKG)).await;
    match rig.notify(2).await {
        Call::Notify {
            id: shown,
            replaces,
            ..
        } => assert_eq!((shown, replaces), (id, id), "re-shown under the same id"),
        _ => unreachable!(),
    }
    rig.dismiss.store(false, Ordering::SeqCst);
    // The click comes after the close in the server's order: once it is here, the close was
    // handled.
    emit_action(&rig.server, id, "default").await;
    assert_eq!(
        rig.next_click().await.key,
        "k1",
        "the re-shown one is clickable"
    );
    rig.send(removed("s1", "k1")).await;
    rig.wait_closed(id).await;
    // A dismissal after the re-show still forgets it.
    rig.send(show("s1", "k2", PKG)).await;
    let later = rig.notify_id(3).await;
    emit_closed(&rig.server, later, 2).await;
    emit_action(&rig.server, later, "default").await;
    rig.assert_no_click().await;
    rig.send(removed("s1", "k2")).await;
    rig.drained().await;
    assert_eq!(rig.closes(), [id], "the dismissed one is not closed again");
}

#[tokio::test]
async fn click_carries_serial_session_and_token() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    emit_token(&rig.server, id, "tok").await;
    emit_action(&rig.server, id, "default").await;
    assert_eq!(
        rig.next_click().await,
        NotifClick {
            serial: "s1".into(),
            session: 7,
            key: "k1".into(),
            pkg: PKG.into(),
            user: 0,
            token: Some("tok".into()),
        }
    );
    // The entry stays tracked: a second click works, and the token was used up.
    emit_action(&rig.server, id, "default").await;
    let again = rig.next_click().await;
    assert_eq!((again.key.as_str(), again.token), ("k1", None));
}

#[tokio::test]
async fn click_without_token() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    emit_action(&rig.server, id, "default").await;
    let click = rig.next_click().await;
    assert_eq!(click.token, None);
    assert_eq!(click.serial, "s1");
}

#[tokio::test]
async fn click_on_an_unknown_id_does_nothing() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    emit_action(&rig.server, id + 100, "default").await;
    emit_action(&rig.server, id, "other").await;
    emit_action(&rig.server, 0, "default").await;
    rig.assert_no_click().await;
    // Removed: its id is gone.
    rig.send(removed("s1", "k1")).await;
    rig.wait_closed(id).await;
    emit_action(&rig.server, id, "default").await;
    rig.assert_no_click().await;
}

#[tokio::test]
async fn click_from_another_sender_ignored() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    let other = rig.bus.connect().await;
    emit_token(&other, id, "forged").await;
    emit_action(&other, id, "default").await;
    emit_action(&rig.server, id, "default").await;
    let click = rig.next_click().await;
    assert_eq!(click.token, None, "the other sender's token is ignored too");
    rig.assert_no_click().await;
}

#[tokio::test]
async fn any_sender_seam_accepts_it() {
    let mut rig = Rig::start(true).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    let other = rig.bus.connect().await;
    emit_token(&other, id, "tok").await;
    emit_action(&other, id, "default").await;
    let click = rig.next_click().await;
    assert_eq!(
        (click.key.as_str(), click.token),
        ("k1", Some("tok".into()))
    );
}

#[tokio::test]
async fn unhealthy_server_drops() {
    let rig = Rig::start_with(false, false).await;
    rig.send(show("s1", "k1", PKG)).await;
    rig.drained().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.notifies().is_empty());
    assert!(!rig.health.healthy());
    // Healthy again (e.g. the connect prompt's Notify went through): shows resume.
    rig.answers.store(true, Ordering::SeqCst);
    rig.health.set(true);
    rig.send(show("s1", "k2", PKG)).await;
    rig.notify(1).await;
    rig.drained().await;
    assert_eq!(rig.notifies().len(), 1);
}

/// lanternd stopping: every shown notification closes, concurrently, within the 3 s bound.
#[tokio::test]
async fn closes_everything_when_events_end() {
    let mut rig = Rig::start(false).await;
    for i in 0..50 {
        let serial = if i % 2 == 0 { "a" } else { "b" };
        rig.send(show(
            serial,
            &format!("k{i}"),
            &format!("com.example.app{i}"),
        ))
        .await;
    }
    rig.notify(50).await;
    let ids: Vec<u32> = (1..=50).collect();
    rig.finish(Duration::from_secs(3)).await;
    assert_eq!(rig.closes(), ids);
}

/// Privacy: titles and texts reach no log line (every level, every target), while the
/// key/pkg lines are there; nor `Debug` of the events.
#[tokio::test]
async fn titles_never_logged() {
    let capture = capture::start();
    let mut rig = Rig::start(false).await;
    let event = show("s1", "k1", PKG);
    let debug = format!("{event:?}");
    assert!(!debug.contains("lantern-test"), "Debug shows a text");
    rig.send(event).await;
    let id = rig.notify_id(1).await;
    rig.send(show("s1", "k1", PKG)).await;
    rig.notify(2).await;
    emit_token(&rig.server, id, "tok").await;
    emit_action(&rig.server, id, "default").await;
    rig.next_click().await;
    rig.send(removed("s1", "k1")).await;
    rig.wait_closed(id).await;
    rig.send(show("s1", "k2", PKG)).await;
    rig.notify(3).await;
    rig.send(NotifEvent::SessionEnded {
        serial: "s1".into(),
        session: 7,
    })
    .await;
    rig.send(show("s2", "k1", PKG)).await;
    rig.notify(4).await;
    rig.finish(Duration::from_secs(3)).await;
    let log = capture.log.text();
    assert_eq!(capture.log.count("INFO", "phone notification shown"), 4);
    assert_eq!(capture.log.count("INFO", "phone notification clicked"), 1);
    // Not printing `log` on failure: it would carry the text this test says is absent.
    assert!(!log.contains("lantern-test"), "a title or text was logged");
    assert!(!log.contains("Synthetic title"), "a title was logged");
}

// --- The notification server restarting (review Important 1) ---------------------------------
// A new server numbers its ids from 1 again: an id is only ever used with the server that
// issued it.

/// The reviewer's probe: a click on b's notification on the new server never comes out as
/// a's pre-restart key, and a's later removal closes nothing on the new server.
#[tokio::test]
async fn server_restart_click_never_reaches_a_pre_restart_key() {
    let mut rig = Rig::start(false).await;
    rig.send(show("a", "old", PKG)).await;
    assert_eq!(rig.notify_id(1).await, 1);
    rig.restart_server().await;
    rig.send(show("b", "new", PKG)).await;
    let id = rig.notify_id(1).await;
    assert_eq!(id, 1, "the new server numbers from 1 again");
    emit_action(&rig.server, id, "default").await;
    let click = rig.next_click().await;
    assert_eq!(
        (click.serial.as_str(), click.key.as_str()),
        ("b", "new"),
        "a click on b's notification"
    );
    rig.send(removed("a", "old")).await;
    // Sync point: events are handled in order.
    rig.send(show("b", "sync", PKG)).await;
    rig.notify(2).await;
    rig.drained().await;
    assert!(
        rig.closes().is_empty(),
        "a pre-restart id reached the new server: {:?}",
        rig.closes()
    );
}

/// A removal or a session end for pre-restart keys, before anything else is shown, closes
/// nothing on the new server.
#[tokio::test]
async fn removed_after_restart_closes_nothing() {
    let mut rig = Rig::start(false).await;
    rig.send(show("a", "k1", PKG)).await;
    rig.send(show("a", "k2", PKG)).await;
    rig.notify(2).await;
    rig.restart_server().await;
    rig.send(removed("a", "k1")).await;
    rig.send(NotifEvent::SessionEnded {
        serial: "a".into(),
        session: 7,
    })
    .await;
    rig.send(show("b", "k1", PKG)).await;
    match rig.notify(1).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
    rig.drained().await;
    assert!(
        rig.closes().is_empty(),
        "a pre-restart id reached the new server: {:?}",
        rig.closes()
    );
}

/// The first notification after the restart goes out new (`replaces_id` 0), even as an
/// update of a key shown before; every other pre-restart key and token is forgotten.
#[tokio::test]
async fn first_notification_after_restart_is_new() {
    let mut rig = Rig::start(false).await;
    rig.send(show("a", "k1", PKG)).await;
    rig.send(show("a", "k2", PKG)).await;
    let (k1, k2) = (rig.notify_id(1).await, rig.notify_id(2).await);
    // A token kept for k1 (synced by a click on k2, which takes no token).
    emit_token(&rig.server, k1, "old-tok").await;
    emit_action(&rig.server, k2, "default").await;
    assert_eq!(rig.next_click().await.key, "k2");
    rig.restart_server().await;
    // An update of k2: the new server gets it as a new notification.
    rig.send(show("a", "k2", PKG)).await;
    let id = match rig.notify(1).await {
        Call::Notify { id, replaces, .. } => {
            assert_eq!(replaces, 0, "a pre-restart id as replaces_id");
            id
        }
        _ => unreachable!(),
    };
    assert_eq!(id, k1, "the new server reuses the number");
    emit_action(&rig.server, id, "default").await;
    let click = rig.next_click().await;
    assert_eq!(
        (click.key.as_str(), click.token),
        ("k2", None),
        "k2's click, without k1's pre-restart token"
    );
    // k1 was forgotten: its update is new too.
    rig.send(show("a", "k1", PKG)).await;
    match rig.notify(2).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
    rig.drained().await;
    assert!(rig.closes().is_empty(), "{:?}", rig.closes());
}

/// Review Important 2 (the reviewer's probe): a NUL in a title, text, app label or phone name
/// (D-Bus forbids it in a string; the bus would drop the connection) shows as U+FFFD, the
/// connection stays up and the next notification arrives.
#[tokio::test]
async fn nul_shows_as_replacement_and_the_next_arrives() {
    let rig = Rig::start(false).await;
    let mut note = shown("s1", "k1", PKG);
    note.title = NotifText::new("Synthetic\0title".into());
    note.text = NotifText::new("synthetic\0text".into());
    note.app = "Ch\0at".into();
    note.phone = "Test\0Phone".into();
    rig.send(NotifEvent::Show(Box::new(note))).await;
    match rig.notify(1).await {
        Call::Notify {
            app_name,
            summary,
            body,
            hints: got,
            ..
        } => {
            assert_eq!(summary, "Synthetic\u{FFFD}title");
            assert_eq!(body, "synthetic\u{FFFD}text");
            assert_eq!(app_name, "Ch\u{FFFD}at");
            assert_eq!(
                got.get("x-kde-origin-name").map(String::as_str),
                Some("Test\u{FFFD}Phone")
            );
        }
        _ => unreachable!(),
    }
    // A blank-but-NUL title falls back to the label, which is cleaned too.
    let mut note = shown("s1", "k2", PKG);
    note.title = NotifText::new(" ".into());
    note.app = "\0".into();
    note.desktop_entry = None;
    rig.send(NotifEvent::Show(Box::new(note))).await;
    match rig.notify(2).await {
        Call::Notify {
            app_name, summary, ..
        } => {
            assert_eq!(summary, "\u{FFFD}");
            assert_eq!(app_name, "Test Phone");
        }
        _ => unreachable!(),
    }
    assert!(rig.health.healthy(), "the connection is still up");
    rig.send(show("s1", "k3", PKG)).await;
    match rig.notify(3).await {
        Call::Notify { summary, .. } => assert_eq!(summary, TITLE),
        _ => unreachable!(),
    }
}

// --- Review minors #3, #4, #5, #7, #8 ---------------------------------------------------------

/// #4 (design N2): a notification evicted past the 256 tracked per phone is closed, so it can't
/// outlive its session untracked.
#[tokio::test]
async fn evicted_past_256_is_closed() {
    let rig = Rig::start(false).await;
    // One app each, so the rate limit holds none back.
    for i in 0..=256 {
        rig.send(show("s1", &format!("k{i}"), &format!("com.example.app{i}")))
            .await;
    }
    rig.notify(257).await;
    let first = rig.notify_id(1).await;
    rig.wait_closed(first).await;
    rig.drained().await;
    assert_eq!(rig.closes(), [first], "only the oldest");
    // It is forgotten: its removal closes nothing more; the 2nd oldest is still tracked.
    rig.send(removed("s1", "k0")).await;
    rig.send(removed("s1", "k1")).await;
    let second = rig.notify_id(2).await;
    rig.wait_closed(second).await;
    rig.drained().await;
    assert_eq!(rig.closes(), [first, second]);
}

/// #5: a `Notify` that fails on a replace keeps the entry and its id (the old notification may
/// still be on screen and must stay closable); a failed new one tracks nothing.
#[tokio::test]
async fn failed_replace_keeps_the_entry() {
    let rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    rig.fail.store(true, Ordering::SeqCst);
    rig.send(show("s1", "k1", PKG)).await;
    wait_for("unhealthy", Duration::from_secs(5), || {
        (!rig.health.healthy()).then_some(())
    })
    .await;
    // A new key failing too.
    rig.health.set(true);
    rig.send(show("s1", "k2", PKG)).await;
    wait_for("unhealthy", Duration::from_secs(5), || {
        (!rig.health.healthy()).then_some(())
    })
    .await;
    rig.fail.store(false, Ordering::SeqCst);
    rig.health.set(true);
    rig.send(removed("s1", "k2")).await;
    rig.send(removed("s1", "k1")).await;
    rig.wait_closed(id).await;
    rig.drained().await;
    assert_eq!(rig.closes(), [id], "k1 closed, k2 never tracked");
    assert_eq!(rig.notifies().len(), 1);
}

/// #3: the dropped count is logged once per over-limit stretch, when it ends: the app is let
/// through again, that phone's session ends, or the task stops. A single drop logs nothing.
#[tokio::test]
async fn over_limit_count_is_logged_when_the_stretch_ends() {
    let capture = capture::start();
    let mut rig = Rig::start(false).await;
    // Phone a: 7 at once, 2 dropped; its session ends.
    for i in 0..7 {
        rig.send(show("a", &format!("k{i}"), PKG)).await;
    }
    rig.notify(5).await;
    rig.drained().await;
    assert_eq!(
        capture.log.count("", "rate limit"),
        0,
        "individual drops log nothing"
    );
    rig.send(NotifEvent::SessionEnded {
        serial: "a".into(),
        session: 7,
    })
    .await;
    // Phone b: 6 at once, 1 dropped; it is let through again after a refill.
    for i in 0..6 {
        rig.send(show("b", &format!("k{i}"), PKG)).await;
    }
    rig.notify(10).await;
    rig.drained().await;
    assert_eq!(
        capture.log.count(
            "INFO",
            "phone notifications from com.example.chat over the rate limit: 2 dropped"
        ),
        1,
        "a's stretch, at its session end"
    );
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(2100)).await;
    tokio::time::resume();
    rig.send(show("b", "k6", PKG)).await;
    rig.notify(11).await;
    rig.drained().await;
    assert_eq!(
        capture.log.count(
            "INFO",
            "phone notifications from com.example.chat over the rate limit: 1 dropped"
        ),
        1,
        "b's stretch, when let through"
    );
    // Phone c: 6 at once, 1 dropped; the task stops.
    for i in 0..6 {
        rig.send(show("c", &format!("k{i}"), "com.example.other"))
            .await;
    }
    rig.notify(16).await;
    rig.finish(Duration::from_secs(3)).await;
    assert_eq!(
        capture.log.count(
            "INFO",
            "phone notifications from com.example.other over the rate limit: 1 dropped"
        ),
        1,
        "c's stretch, at exit"
    );
    assert_eq!(
        capture.log.count("", "rate limit"),
        3,
        "one line per stretch"
    );
}

/// The token keep itself is pinned: an activation token is used for 30 s after it arrives.
#[test]
fn token_keep_is_thirty_seconds() {
    assert_eq!(TOKEN_KEEP, Duration::from_secs(30));
}

/// #7: a token older than `TOKEN_KEEP` is not used (the paused clock moved, not slept).
#[tokio::test]
async fn token_older_than_keep_is_not_used() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    rig.send(show("s1", "k2", PKG)).await;
    let (k1, k2) = (rig.notify_id(1).await, rig.notify_id(2).await);
    // Just inside: used.
    emit_token(&rig.server, k1, "tok").await;
    emit_action(&rig.server, k2, "default").await;
    assert_eq!(
        rig.next_click().await.key,
        "k2",
        "sync: the token was taken"
    );
    tokio::time::pause();
    tokio::time::advance(TOKEN_KEEP - Duration::from_secs(1)).await;
    tokio::time::resume();
    emit_action(&rig.server, k1, "default").await;
    assert_eq!(rig.next_click().await.token.as_deref(), Some("tok"));
    // Past it: not used.
    emit_token(&rig.server, k1, "late").await;
    emit_action(&rig.server, k2, "default").await;
    assert_eq!(
        rig.next_click().await.key,
        "k2",
        "sync: the token was taken"
    );
    tokio::time::pause();
    tokio::time::advance(TOKEN_KEEP + Duration::from_secs(1)).await;
    tokio::time::resume();
    emit_action(&rig.server, k1, "default").await;
    let click = rig.next_click().await;
    assert_eq!((click.key.as_str(), click.token), ("k1", None));
}

/// #7: a click on a notification of a session that ended does nothing.
#[tokio::test]
async fn click_after_the_session_ended_does_nothing() {
    let mut rig = Rig::start(false).await;
    rig.send(show("s1", "k1", PKG)).await;
    let id = rig.notify_id(1).await;
    rig.send(NotifEvent::SessionEnded {
        serial: "s1".into(),
        session: 7,
    })
    .await;
    rig.wait_closed(id).await;
    emit_action(&rig.server, id, "default").await;
    rig.assert_no_click().await;
}

/// #8: `Health` names the notification server, not one prompt (the phone notifications use it
/// too).
#[test]
fn health_log_names_the_server() {
    let capture = capture::start();
    let health = Health::new();
    health.set(true);
    health.set(false);
    assert_eq!(capture.log.count("INFO", "notification server"), 2);
    assert_eq!(capture.log.count("", "connect prompt"), 0);
}

/// A1: a session end closes the notifications of that phone's sessions up to its number (one
/// handed over late, after the next session already showed one, included) and never one of a
/// later session of that phone.
#[tokio::test]
async fn session_end_closes_only_its_sessions() {
    let rig = Rig::start(false).await;
    let mut later = shown("a", "k2", PKG);
    later.session = 8;
    rig.send(show("a", "k1", PKG)).await; // session 7
    rig.send(NotifEvent::Show(Box::new(later))).await;
    let (old, new) = (rig.notify_id(1).await, rig.notify_id(2).await);
    rig.send(NotifEvent::SessionEnded {
        serial: "a".into(),
        session: 7,
    })
    .await;
    rig.wait_closed(old).await;
    rig.drained().await;
    assert_eq!(rig.closes(), vec![old], "session 8's notification stays");
    // Still tracked: its own removal closes it.
    rig.send(removed("a", "k2")).await;
    rig.wait_closed(new).await;
}
