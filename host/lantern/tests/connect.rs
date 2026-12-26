//! The connect prompt against a private `dbus-daemon` (never the real session bus) and a fake
//! `org.freedesktop.Notifications`: "<phone> is plugged in", "Connect your <phone>" and "Plug in
//! your <phone>", one per phone, and the Connect click as a `Command::Connect`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{emit_action, emit_closed, emit_token, wait_for, Bus, Call};
use lantern::connect::{self, Health};
use lantern::daemon::control::{Command, ConnectEvent};
use tokio::sync::mpsc;
use zbus::Connection;

struct Rig {
    bus: Bus,
    server: Option<Connection>,
    calls: Arc<Mutex<Vec<Call>>>,
    events: Option<mpsc::Sender<ConnectEvent>>,
    commands: mpsc::Receiver<Command>,
    health: Health,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Rig {
    async fn start(with_server: bool) -> Self {
        let bus = Bus::start();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let server = if with_server {
            Some(bus.serve_notes(calls.clone()).await)
        } else {
            None
        };
        let (events, events_rx) = mpsc::channel(32);
        let (commands_tx, commands) = mpsc::channel(8);
        let health = Health::new();
        let conn = bus.connect().await;
        let task = tokio::spawn(connect::run(conn, events_rx, commands_tx, health.clone()));
        Self {
            bus,
            server,
            calls,
            events: Some(events),
            commands,
            health,
            task,
        }
    }

    async fn send(&self, event: ConnectEvent) {
        self.events.as_ref().unwrap().send(event).await.unwrap();
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn notifies(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Notify { .. }))
            .inspect(|c| {
                if let Call::Notify { app_name, .. } = c {
                    assert_eq!(app_name, "Lantern", "Lantern's own notices");
                }
            })
            .collect()
    }

    /// Waits for the `n`th `Notify` and returns it.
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

    async fn click(&self, id: u32, action: &str) {
        emit_action(self.server.as_ref().unwrap(), id, action).await;
    }

    async fn next_command(&mut self) -> Command {
        tokio::time::timeout(Duration::from_secs(5), self.commands.recv())
            .await
            .expect("no command within 5 s")
            .unwrap()
    }

    async fn assert_no_command(&mut self) {
        if let Ok(cmd) =
            tokio::time::timeout(Duration::from_millis(500), self.commands.recv()).await
        {
            panic!("unexpected command: {cmd:?}");
        }
    }

    async fn wait_closed(&self, id: u32) {
        wait_for("CloseNotification", Duration::from_secs(5), || {
            self.calls().contains(&Call::Close(id)).then_some(())
        })
        .await;
    }

    /// The notification server restarts (a new unique name, ids from 1 again); the rig reads
    /// the new server's calls from now on.
    async fn restart_server(&mut self) {
        let old = self.server.take().expect("a server");
        self.calls = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.server = Some(
            self.bus
                .restart_notes(old, self.calls.clone(), answers)
                .await,
        );
    }
}

fn plugged(serial: &str, name: &str) -> ConnectEvent {
    ConnectEvent::PluggedIn {
        serial: serial.into(),
        name: name.into(),
    }
}

fn refused(serial: &str, name: &str) -> ConnectEvent {
    ConnectEvent::OpenRefused {
        serial: serial.into(),
        name: name.into(),
        app: "Xray".into(),
        pkg: "com.x".into(),
        user: 0,
    }
}

fn gone(serial: &str) -> ConnectEvent {
    ConnectEvent::Gone {
        serial: serial.into(),
    }
}

const PLUGGED_BODY: &str = "Connect it to use its apps on this PC.";

// ---------------------------------------------------------------------------------------------

#[test]
fn notice_texts() {
    assert_eq!(
        connect::plugged_notice("Pixel"),
        ("Pixel is plugged in".to_owned(), PLUGGED_BODY.to_owned())
    );
    assert_eq!(
        connect::offered_notice("Pixel", "Xray"),
        (
            "Connect your Pixel".to_owned(),
            "Xray is on your Pixel. Connect it to open Xray here.".to_owned()
        )
    );
    assert_eq!(
        connect::plug_in_notice("Pixel", Some("Xray")),
        (
            "Plug in your Pixel".to_owned(),
            "Xray opens if you plug it in within 2 minutes.".to_owned()
        )
    );
    assert_eq!(
        connect::plug_in_notice("Pixel", None),
        (
            "Plug in your Pixel".to_owned(),
            "It connects if you plug it in within 2 minutes.".to_owned()
        )
    );
}

#[tokio::test]
async fn plugged_in_notice_and_connect_click_sends_command() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    assert_eq!(
        rig.notify(1).await,
        Call::Notify {
            id: 1,
            app_name: "Lantern".into(),
            replaces: 0,
            icon: "smartphone".into(),
            summary: "Pixel is plugged in".into(),
            body: PLUGGED_BODY.into(),
            actions: vec!["connect".into(), "Connect".into()],
            urgency: Some(1),
            hints: Default::default(),
        }
    );
    // Another action or another id does nothing.
    rig.click(1, "default").await;
    rig.click(8, "connect").await;
    rig.assert_no_command().await;
    rig.click(1, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: None
        }
    );
    rig.wait_closed(1).await;
    // The notice is done: a second click sends nothing.
    rig.click(1, "connect").await;
    rig.assert_no_command().await;
}

#[tokio::test]
async fn plugged_in_replaces_previous_notice() {
    let rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    let first = rig.notify_id(1).await;
    rig.send(plugged("dev", "Pixel")).await;
    match rig.notify(2).await {
        Call::Notify { id, replaces, .. } => {
            assert_eq!(replaces, first);
            assert_eq!(id, first);
        }
        _ => unreachable!(),
    }
    // Another phone gets its own notice.
    rig.send(plugged("b", "Moto")).await;
    match rig.notify(3).await {
        Call::Notify {
            replaces, summary, ..
        } => {
            assert_eq!(replaces, 0);
            assert_eq!(summary, "Moto is plugged in");
        }
        _ => unreachable!(),
    }
    // A refused open for dev replaces dev's notice too: one per phone.
    rig.send(refused("dev", "Pixel")).await;
    match rig.notify(4).await {
        Call::Notify {
            replaces, summary, ..
        } => {
            assert_eq!(replaces, first);
            assert_eq!(summary, "Connect your Pixel");
        }
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn refused_open_connect_carries_the_app() {
    let mut rig = Rig::start(true).await;
    rig.send(refused("dev", "Pixel")).await;
    let id = match rig.notify(1).await {
        Call::Notify {
            id,
            summary,
            body,
            actions,
            ..
        } => {
            assert_eq!(summary, "Connect your Pixel");
            assert_eq!(body, "Xray is on your Pixel. Connect it to open Xray here.");
            assert_eq!(actions, ["connect", "Connect"]);
            id
        }
        _ => unreachable!(),
    };
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: Some(("com.x".into(), 0))
        }
    );
    rig.wait_closed(id).await;
}

#[tokio::test]
async fn plug_in_has_no_action() {
    let mut rig = Rig::start(true).await;
    rig.send(ConnectEvent::PlugIn {
        serial: "dev".into(),
        name: "Pixel".into(),
        app: Some("Xray".into()),
    })
    .await;
    let id = match rig.notify(1).await {
        Call::Notify {
            id,
            summary,
            body,
            actions,
            ..
        } => {
            assert_eq!(summary, "Plug in your Pixel");
            assert_eq!(body, "Xray opens if you plug it in within 2 minutes.");
            assert!(actions.is_empty(), "{actions:?}");
            id
        }
        _ => unreachable!(),
    };
    // Even a forged "connect" on it sends nothing.
    rig.click(id, "connect").await;
    rig.assert_no_command().await;
    rig.send(ConnectEvent::PlugIn {
        serial: "b".into(),
        name: "Moto".into(),
        app: None,
    })
    .await;
    match rig.notify(2).await {
        Call::Notify { body, actions, .. } => {
            assert_eq!(body, "It connects if you plug it in within 2 minutes.");
            assert!(actions.is_empty());
        }
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn gone_closes_the_notice() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = rig.notify_id(1).await;
    // Gone for a phone without a notice closes nothing.
    rig.send(gone("b")).await;
    rig.send(gone("dev")).await;
    rig.wait_closed(id).await;
    let closes = rig
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::Close(_)))
        .count();
    assert_eq!(closes, 1, "{:?}", rig.calls());
    // A click on the closed notice does nothing.
    rig.click(id, "connect").await;
    rig.assert_no_command().await;
    // The next plug-in is a new notice.
    rig.send(plugged("dev", "Pixel")).await;
    match rig.notify(2).await {
        Call::Notify { replaces, .. } => assert_eq!(replaces, 0),
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn action_from_another_sender_is_ignored() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = rig.notify_id(1).await;
    let other = rig.bus.connect().await;
    emit_action(&other, id, "connect").await;
    rig.assert_no_command().await;
    assert!(!rig.calls().contains(&Call::Close(id)));
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: None
        }
    );
}

#[tokio::test]
async fn no_notification_server_is_harmless() {
    let mut rig = Rig::start(false).await;
    for _ in 0..3 {
        rig.send(plugged("dev", "Pixel")).await;
        rig.send(refused("dev", "Pixel")).await;
        rig.send(gone("dev")).await;
    }
    // Every event is taken: the channel (32) never fills and sends never block.
    for _ in 0..40 {
        tokio::time::timeout(Duration::from_secs(2), rig.send(plugged("b", "Moto")))
            .await
            .expect("the prompt stopped taking events");
    }
    assert!(!rig.task.is_finished(), "run must keep going");
    assert!(!rig.health.healthy());
    rig.assert_no_command().await;
    // It ends cleanly when the daemon drops its sender.
    rig.events.take();
    let task = std::mem::replace(&mut rig.task, tokio::spawn(async { Ok(()) }));
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("run did not end")
        .unwrap()
        .unwrap();
}

/// Plasma shows a summary as plain text and a body as markup: names are escaped in bodies only.
#[tokio::test]
async fn names_are_escaped() {
    let rig = Rig::start(true).await;
    rig.send(plugged("dev", "A&B <1>")).await;
    match rig.notify(1).await {
        Call::Notify { summary, .. } => assert_eq!(summary, "A&B <1> is plugged in"),
        _ => unreachable!(),
    }
    rig.send(ConnectEvent::OpenRefused {
        serial: "b".into(),
        name: "A&B <1>".into(),
        app: "<X&Y>".into(),
        pkg: "com.x".into(),
        user: 0,
    })
    .await;
    match rig.notify(2).await {
        Call::Notify { summary, body, .. } => {
            assert_eq!(summary, "Connect your A&B <1>");
            assert_eq!(
                body,
                "&lt;X&amp;Y&gt; is on your A&amp;B &lt;1&gt;. Connect it to open &lt;X&amp;Y&gt; here."
            );
        }
        _ => unreachable!(),
    }
    rig.send(ConnectEvent::PlugIn {
        serial: "c".into(),
        name: "A&B <1>".into(),
        app: Some("<X&Y>".into()),
    })
    .await;
    match rig.notify(3).await {
        Call::Notify { summary, body, .. } => {
            assert_eq!(summary, "Plug in your A&B <1>");
            assert_eq!(
                body,
                "&lt;X&amp;Y&gt; opens if you plug it in within 2 minutes."
            );
        }
        _ => unreachable!(),
    }
}

/// The ledger's Task 5 note: lanternd offers Connect (and the window stays silent) only while
/// the prompt's notifications get through. A server that answers makes it healthy; a failed
/// `Notify` makes it unhealthy until the server answers again.
#[tokio::test]
async fn health_follows_the_notification_server() {
    let mut rig = Rig::start(true).await;
    wait_for("healthy", Duration::from_secs(5), || {
        rig.health.healthy().then_some(())
    })
    .await;
    // The server goes away: the next offer can't be shown, and the prompt says so.
    drop(rig.server.take());
    tokio::time::sleep(Duration::from_millis(200)).await;
    rig.send(refused("dev", "Pixel")).await;
    wait_for("unhealthy", Duration::from_secs(7), || {
        (!rig.health.healthy()).then_some(())
    })
    .await;
    // It comes back: healthy again without any event.
    rig.server = Some(rig.bus.serve_notes(rig.calls.clone()).await);
    wait_for("healthy again", Duration::from_secs(10), || {
        rig.health.healthy().then_some(())
    })
    .await;
    rig.assert_no_command().await;
}

#[tokio::test]
async fn without_a_server_it_never_reports_healthy() {
    let rig = Rig::start(false).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!rig.health.healthy());
}

/// Decision 18: a replug while "Connect your Pixel" is shown keeps the offered app. The new
/// notice replaces the offer, names the app, and its Connect opens it.
#[tokio::test]
async fn plugged_in_keeps_the_offered_app() {
    let mut rig = Rig::start(true).await;
    rig.send(ConnectEvent::OpenRefused {
        serial: "dev".into(),
        name: "Pixel".into(),
        app: "Files".into(),
        pkg: "com.x".into(),
        user: 0,
    })
    .await;
    let first = rig.notify_id(1).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = match rig.notify(2).await {
        Call::Notify {
            id,
            replaces,
            summary,
            body,
            actions,
            ..
        } => {
            assert_eq!(replaces, first);
            assert_eq!(summary, "Pixel is plugged in");
            assert_eq!(body, "Connect it to open Files here.");
            assert_eq!(actions, ["connect", "Connect"]);
            id
        }
        _ => unreachable!(),
    };
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: Some(("com.x".into(), 0))
        }
    );
    rig.wait_closed(id).await;
}

#[test]
fn plugged_with_app_notice_escapes_the_body_only() {
    assert_eq!(
        connect::plugged_with_app_notice("A&B", "<X>"),
        (
            "A&B is plugged in".to_owned(),
            "Connect it to open &lt;X&gt; here.".to_owned()
        )
    );
}

/// A plug-in with no offer on screen (or after one was answered) is the plain notice.
#[tokio::test]
async fn plugged_in_without_an_offer_is_unchanged() {
    let mut rig = Rig::start(true).await;
    // Another phone's offer doesn't count.
    rig.send(refused("b", "Moto")).await;
    rig.notify_id(1).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = match rig.notify(2).await {
        Call::Notify {
            id, replaces, body, ..
        } => {
            assert_eq!(replaces, 0);
            assert_eq!(body, PLUGGED_BODY);
            id
        }
        _ => unreachable!(),
    };
    // A plug-in replacing a plain plug-in stays plain.
    rig.send(plugged("dev", "Pixel")).await;
    match rig.notify(3).await {
        Call::Notify { replaces, body, .. } => {
            assert_eq!(replaces, id);
            assert_eq!(body, PLUGGED_BODY);
        }
        _ => unreachable!(),
    }
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: None
        }
    );
    // An offer closed by Gone is forgotten: the next plug-in is plain.
    rig.send(refused("dev", "Pixel")).await;
    rig.notify_id(4).await;
    rig.send(gone("dev")).await;
    rig.send(plugged("dev", "Pixel")).await;
    match rig.notify(5).await {
        Call::Notify { replaces, body, .. } => {
            assert_eq!(replaces, 0);
            assert_eq!(body, PLUGGED_BODY);
        }
        _ => unreachable!(),
    }
}

/// Decision 15: when lanternd stops (its events sender dropped), every notice on screen is
/// closed before `run` returns.
#[tokio::test]
async fn notices_close_when_events_end() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    let a = rig.notify_id(1).await;
    rig.send(refused("b", "Moto")).await;
    let b = rig.notify_id(2).await;
    // A closed notice isn't closed twice.
    rig.send(ConnectEvent::PlugIn {
        serial: "c".into(),
        name: "Edge".into(),
        app: None,
    })
    .await;
    let c = rig.notify_id(3).await;
    rig.send(gone("c")).await;
    rig.wait_closed(c).await;
    rig.events.take();
    let task = std::mem::replace(&mut rig.task, tokio::spawn(async { Ok(()) }));
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("run did not end")
        .unwrap()
        .unwrap();
    let mut closes: Vec<u32> = rig
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Close(id) => Some(id),
            _ => None,
        })
        .collect();
    closes.sort();
    let mut want = vec![a, b, c];
    want.sort();
    assert_eq!(closes, want, "{:?}", rig.calls());
}

/// Sends a click for a second phone "sync" and waits for its command: signals arrive in order on
/// one stream, so every signal emitted before it has been handled once its command is here.
async fn sync_signals(rig: &mut Rig, n: usize) {
    rig.send(plugged("sync", "Sync")).await;
    let id = rig.notify_id(n).await;
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "sync".into(),
            open: None
        }
    );
}

/// R10(2): a "Connect your …" offer he dismissed (`NotificationClosed` reason 2) is gone, with
/// its app: the next plug-in shows the plain notice, and its Connect opens nothing.
#[tokio::test]
async fn dismissed_offer_drops_its_app() {
    let mut rig = Rig::start(true).await;
    rig.send(refused("dev", "Pixel")).await;
    let offer = rig.notify_id(1).await;
    emit_closed(rig.server.as_ref().unwrap(), offer, 2).await;
    sync_signals(&mut rig, 2).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = match rig.notify(3).await {
        Call::Notify {
            id,
            replaces,
            summary,
            body,
            ..
        } => {
            assert_eq!(replaces, 0, "the dismissed offer is not replaced");
            assert_eq!((summary, body), connect::plugged_notice("Pixel"));
            id
        }
        _ => unreachable!(),
    };
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: None
        }
    );
}

/// An offer Plasma moved to its history (reason 1, expired) is still his: a replug keeps its app.
#[tokio::test]
async fn expired_offer_keeps_its_app() {
    let mut rig = Rig::start(true).await;
    rig.send(refused("dev", "Pixel")).await;
    let offer = rig.notify_id(1).await;
    emit_closed(rig.server.as_ref().unwrap(), offer, 1).await;
    sync_signals(&mut rig, 2).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = match rig.notify(3).await {
        Call::Notify {
            id,
            replaces,
            summary,
            body,
            ..
        } => {
            assert_eq!(replaces, offer);
            assert_eq!(
                (summary, body),
                connect::plugged_with_app_notice("Pixel", "Xray")
            );
            id
        }
        _ => unreachable!(),
    };
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: Some(("com.x".into(), 0))
        }
    );
}

/// `ActivationToken(id, "connect")` has the same body shape as `ActionInvoked`, but is no click.
#[tokio::test]
async fn activation_token_is_not_an_action() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("dev", "Pixel")).await;
    let id = rig.notify_id(1).await;
    emit_token(rig.server.as_ref().unwrap(), id, "connect").await;
    rig.assert_no_command().await;
    // The notice still has its Connect.
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "dev".into(),
            open: None
        }
    );
}

/// Review Important 1 (the same rule as the phone notifications): after a notification
/// server restart, a notice id from the old server is never used with the new one. The
/// first notice after it is new, a click on it is that phone's, and the other phone's
/// pre-restart notice closes nothing on the new server.
#[tokio::test]
async fn server_restart_forgets_the_old_notices() {
    let mut rig = Rig::start(true).await;
    rig.send(plugged("a", "Pixel")).await;
    rig.notify(1).await;
    rig.send(plugged("b", "Other")).await;
    rig.notify(2).await;
    rig.restart_server().await;
    rig.send(plugged("b", "Other")).await;
    let id = match rig.notify(1).await {
        Call::Notify { id, replaces, .. } => {
            assert_eq!(replaces, 0, "a pre-restart id as replaces_id");
            id
        }
        _ => unreachable!(),
    };
    assert_eq!(id, 1, "the new server numbers from 1 again");
    rig.send(gone("a")).await;
    // Sync point: events are handled in order.
    rig.send(plugged("c", "Third")).await;
    rig.notify(2).await;
    assert!(
        !rig.calls().iter().any(|c| matches!(c, Call::Close(_))),
        "a pre-restart id reached the new server: {:?}",
        rig.calls()
    );
    rig.click(id, "connect").await;
    assert_eq!(
        rig.next_command().await,
        Command::Connect {
            serial: "b".into(),
            open: None
        }
    );
}
