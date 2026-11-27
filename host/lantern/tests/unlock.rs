//! The unlock prompt against a private `dbus-daemon` (never the real session bus): a fake
//! `org.freedesktop.Notifications` records `Notify`/`CloseNotification` and emits
//! `ActionInvoked`; the PIN dialog is `/bin/echo 1234`; the reopen `exe` is a script that
//! records its arguments.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    attrs, emit_action, emit_token, wait_for, Bus, Call, FakeItem, FakeSecrets, SecretCall,
};
use lantern::daemon::companion;
use lantern::daemon::control::{PhoneView, View};
use lantern::secrets::Wallet;
use lantern::unlock::{self, AgentUnlock, LockEvent, Pin, PinFor, Prompt, Saved};
use lantern_proto::{unlock_detail, CompanionState, LockReason, PhoneState, UnlockOutcome};
use tokio::sync::{mpsc, watch};
use zbus::Connection;

fn locked_view() -> View {
    View {
        phones: vec![PhoneView {
            serial: "s1".into(),
            name: Some("Test Phone".into()),
            state: PhoneState::Ready,
            plugged: true,
            off: false,
            locked: true,
            companion: Some((CompanionState::Ready, None)),
            remember_pin: false,
        }],
    }
}

/// `unlock::run` on a private bus, with or without a notification server, and with or without
/// the saved-PIN side (a fake Secret Service on the same private bus and a scratch state dir).
struct Rig {
    bus: Bus,
    server: Option<Connection>,
    calls: Arc<Mutex<Vec<Call>>>,
    events: Option<mpsc::UnboundedSender<LockEvent>>,
    view: watch::Sender<View>,
    pins: mpsc::Receiver<PinFor>,
    /// The tray's handle on the prompt.
    request: unlock::Request,
    /// Where the fake `exe` appends one line per run.
    reopened: PathBuf,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
    exe: PathBuf,
    prompt: Prompt,
    saved: Option<Saved>,
    /// The fake Secret Service's state (when there is one).
    secrets: Option<Arc<Mutex<FakeSecrets>>>,
    _secrets_server: Option<Connection>,
    /// The state dir the records live in.
    state: PathBuf,
    /// The hand-off number of the last PIN handed on (design A18).
    handoff: u64,
    /// The prompt's answers to `LockEvent::AgentAsk` (Plan 8b).
    answers: mpsc::UnboundedReceiver<AgentUnlock>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A fake `lantern`: appends its arguments to `<dir>/reopened`.
fn fake_exe(dir: &Path) -> (PathBuf, PathBuf) {
    let log = dir.join("reopened");
    let exe = dir.join("fake-lantern");
    std::fs::write(
        &exe,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    (exe, log)
}

fn echo_prompt(text: &str) -> Prompt {
    Prompt {
        program: "/bin/echo".into(),
        args: vec![text.to_owned()],
    }
}

/// The saved-PIN side of a rig.
struct SavedOpts {
    /// The fake Secret Service, or none on the bus at all.
    fake: Option<FakeSecrets>,
    call: Duration,
    op: Duration,
    attempt_limit: Duration,
    /// Write a record with `remember_pin` for every view phone whose option is on.
    records: bool,
}

impl Default for SavedOpts {
    fn default() -> Self {
        Self {
            fake: Some(FakeSecrets::default()),
            call: Duration::from_millis(300),
            op: Duration::from_millis(600),
            attempt_limit: Duration::from_secs(60),
            records: true,
        }
    }
}

impl SavedOpts {
    fn with_items(items: Vec<FakeItem>) -> Self {
        Self {
            fake: Some(FakeSecrets {
                items,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

impl Rig {
    async fn start(with_server: bool, prompt: Prompt) -> Self {
        Self::start_full(with_server, locked_view(), prompt, None).await
    }

    /// With a notification server, showing `view`.
    async fn start_view(view: View, prompt: Prompt) -> Self {
        Self::start_full(true, view, prompt, None).await
    }

    /// With a notification server and the saved-PIN side.
    async fn start_saved(view: View, prompt: Prompt, opts: SavedOpts) -> Self {
        Self::start_full(true, view, prompt, Some(opts)).await
    }

    async fn start_full(
        with_server: bool,
        view: View,
        prompt: Prompt,
        opts: Option<SavedOpts>,
    ) -> Self {
        let bus = Bus::start();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let server = if with_server {
            Some(bus.serve_notes(calls.clone()).await)
        } else {
            None
        };
        let (exe, reopened) = fake_exe(&bus.dir);
        let state = bus.dir.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let (mut secrets, mut secrets_server, mut saved) = (None, None, None);
        if let Some(opts) = opts {
            if opts.records {
                for phone in view.phones.iter().filter(|p| p.remember_pin) {
                    companion::set_remember_pin(&state, &phone.serial).unwrap();
                }
            }
            if let Some(fake) = opts.fake {
                let fake = Arc::new(Mutex::new(fake));
                secrets_server = Some(bus.serve_secrets(fake.clone()).await);
                secrets = Some(fake);
            }
            saved = Some(Saved {
                wallet: Wallet::at(&bus.address).with_limits(opts.call, opts.op),
                state_dir: state.clone(),
                attempt_limit: opts.attempt_limit,
            });
        }
        let (view, _) = watch::channel(view);
        let (events, pins, request, task, answers) =
            Self::spawn_run(&bus, &view, exe.clone(), prompt.clone(), saved.clone()).await;
        Self {
            bus,
            server,
            calls,
            events: Some(events),
            view,
            pins,
            request,
            reopened,
            task,
            exe,
            prompt,
            saved,
            secrets,
            _secrets_server: secrets_server,
            state,
            handoff: 0,
            answers,
        }
    }

    #[allow(clippy::type_complexity)]
    async fn spawn_run(
        bus: &Bus,
        view: &watch::Sender<View>,
        exe: PathBuf,
        prompt: Prompt,
        saved: Option<Saved>,
    ) -> (
        mpsc::UnboundedSender<LockEvent>,
        mpsc::Receiver<PinFor>,
        unlock::Request,
        tokio::task::JoinHandle<anyhow::Result<()>>,
        mpsc::UnboundedReceiver<AgentUnlock>,
    ) {
        let (events, events_rx) = mpsc::unbounded_channel();
        let (agent, answers) = mpsc::unbounded_channel();
        let (pins_tx, pins) = mpsc::channel(1);
        let conn = bus.connect().await;
        let (request, requests) = unlock::Request::channel();
        let task = tokio::spawn(unlock::run(
            conn,
            events_rx,
            requests,
            view.subscribe(),
            pins_tx,
            exe,
            prompt,
            saved,
            Some(agent),
        ));
        (events, pins, request, task, answers)
    }

    /// lanternd stops (its events sender dropped) and `run` returns.
    async fn stop(&mut self) {
        self.events.take();
        let task = std::mem::replace(&mut self.task, tokio::spawn(async { Ok(()) }));
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("run did not end")
            .unwrap()
            .unwrap();
    }

    /// lanternd is killed: `run` is aborted where it stands.
    async fn kill(&mut self) {
        self.task.abort();
        let task = std::mem::replace(&mut self.task, tokio::spawn(async { Ok(()) }));
        let _ = task.await;
    }

    /// A new `run` over the same bus, fake, records and view (lanternd started again).
    async fn restart(&mut self) {
        let (events, pins, request, task, answers) = Self::spawn_run(
            &self.bus,
            &self.view,
            self.exe.clone(),
            self.prompt.clone(),
            self.saved.clone(),
        )
        .await;
        self.events = Some(events);
        self.pins = pins;
        self.request = request;
        self.task = task;
        self.answers = answers;
    }

    async fn send(&self, event: LockEvent) {
        self.events.as_ref().unwrap().send(event).unwrap();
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

    /// Waits for the `n`th `Notify` and returns its id.
    async fn notify_id(&self, n: usize) -> u32 {
        wait_for("Notify", Duration::from_secs(5), || {
            match self.notifies().get(n - 1) {
                Some(Call::Notify { id, .. }) => Some(*id),
                _ => None,
            }
        })
        .await
    }

    /// The server emits `ActionInvoked(id, action)`, as Plasma does on a click.
    async fn click(&self, id: u32, action: &str) {
        emit_action(self.server.as_ref().unwrap(), id, action).await;
    }

    /// The next PIN handed on, for the phone `s1` (the view's), from the dialog.
    async fn next_pin(&mut self) -> Pin {
        let (serial, pin) = self.next_tagged_pin().await;
        assert_eq!(serial, "s1");
        pin
    }

    /// The next dialog PIN handed on, with its serial.
    async fn next_tagged_pin(&mut self) -> (String, Pin) {
        let got = self.next_pin_for().await;
        assert!(!got.saved, "a saved PIN where a dialog's was expected");
        (got.serial, got.pin)
    }

    /// The next saved PIN handed on, for `s1`.
    async fn next_saved_pin(&mut self) -> Pin {
        let got = self.next_pin_for().await;
        assert!(got.saved, "a dialog's PIN where the saved one was expected");
        assert_eq!(got.serial, "s1");
        got.pin
    }

    async fn next_pin_for(&mut self) -> PinFor {
        let got = tokio::time::timeout(Duration::from_secs(5), self.pins.recv())
            .await
            .expect("no PIN within 5 s")
            .unwrap();
        self.handoff = got.handoff;
        got
    }

    /// The fake Secret Service's state.
    fn fake(&self) -> std::sync::MutexGuard<'_, FakeSecrets> {
        self.secrets.as_ref().expect("a fake").lock().unwrap()
    }

    fn secret_calls(&self) -> Vec<SecretCall> {
        self.fake().calls.clone()
    }

    fn deletes(&self) -> usize {
        self.secret_calls()
            .iter()
            .filter(|c| matches!(c, SecretCall::Delete(_)))
            .count()
    }

    fn creates(&self) -> usize {
        self.secret_calls()
            .iter()
            .filter(|c| matches!(c, SecretCall::Create { .. }))
            .count()
    }

    /// The values of the fake's items for `serial` (never printed).
    fn values(&self, serial: &str) -> Vec<Vec<u8>> {
        self.fake()
            .items
            .iter()
            .filter(|i| i.attrs == attrs(serial))
            .map(|i| i.value.clone())
            .collect()
    }

    fn record(&self, serial: &str) -> companion::Record {
        companion::read_record(&self.state, serial).expect("a record")
    }

    /// Waits until `serial`'s record satisfies `f`.
    async fn record_until(&self, what: &str, serial: &str, f: impl Fn(&companion::Record) -> bool) {
        let state = self.state.clone();
        wait_for(what, Duration::from_secs(5), || {
            companion::read_record(&state, serial)
                .filter(|r| f(r))
                .map(|_| ())
        })
        .await;
    }

    /// Waits until the fake holds `n` items for `serial`.
    async fn items_until(&self, serial: &str, n: usize) {
        let fake = self.secrets.clone().expect("a fake");
        wait_for(&format!("{n} items"), Duration::from_secs(5), || {
            let count = fake
                .lock()
                .unwrap()
                .items
                .iter()
                .filter(|i| i.attrs == attrs(serial))
                .count();
            (count == n).then_some(())
        })
        .await;
    }

    /// The `n`th `Notify`'s (summary, body, actions).
    async fn notice(&self, n: usize) -> (String, String, Vec<String>) {
        self.notify_id(n).await;
        match self.notifies()[n - 1].clone() {
            Call::Notify {
                summary,
                body,
                actions,
                ..
            } => (summary, body, actions),
            _ => unreachable!(),
        }
    }

    async fn assert_no_pin(&mut self) {
        self.assert_no_pin_within(Duration::from_millis(500)).await;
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

    async fn assert_no_pin_within(&mut self, within: Duration) {
        if let Ok(pin) = tokio::time::timeout(within, self.pins.recv()).await {
            panic!("unexpected PIN handed on: {pin:?}");
        }
    }
}

fn pin(digits: &str) -> Pin {
    Pin::parse(digits.to_owned()).unwrap()
}

// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn one_notice_per_locked_stretch() {
    let rig = Rig::start(true, echo_prompt("1234")).await;
    for n in 0..20 {
        let reason = if n % 2 == 0 {
            LockReason::Clipboard
        } else {
            LockReason::Open
        };
        rig.send(LockEvent::Locked {
            serial: "s1".into(),
            reason,
        })
        .await;
    }
    rig.notify_id(1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        rig.notifies(),
        [Call::Notify {
            id: 1,
            app_name: "Lantern".into(),
            replaces: 0,
            icon: "smartphone".into(),
            summary: "Unlock your Test Phone".into(),
            body: "Lantern can't paste or open apps while Test Phone is locked.".into(),
            actions: vec!["unlock".into(), "Enter PIN…".into()],
            urgency: Some(1),
            hints: Default::default(),
        }]
    );
    // A new stretch after the unlock gets its own notice.
    rig.send(LockEvent::Unlocked {
        serial: "s1".into(),
    })
    .await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    rig.notify_id(2).await;
    assert!(rig.calls().contains(&Call::Close(1)));
}

/// The helper's lock read at session-up (`locked{reason:"session"}`) prompts at once, with the
/// same notice as any other stretch.
#[tokio::test]
async fn session_lock_prompts_at_once() {
    let rig = Rig::start(true, echo_prompt("1234")).await;
    rig.view
        .send_modify(|view| view.phones[0].name = Some("Pixel".into()));
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Session,
    })
    .await;
    rig.notify_id(1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        rig.notifies(),
        [Call::Notify {
            id: 1,
            app_name: "Lantern".into(),
            replaces: 0,
            icon: "smartphone".into(),
            summary: "Unlock your Pixel".into(),
            body: "Lantern can't paste or open apps while Pixel is locked.".into(),
            actions: vec!["unlock".into(), "Enter PIN…".into()],
            urgency: Some(1),
            hints: Default::default(),
        }]
    );
}

#[tokio::test]
async fn action_prompts_and_sends_pin() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    // Anyone else on the bus emitting the signal is ignored.
    let other = rig.bus.connect().await;
    emit_action(&other, id, "unlock").await;
    rig.assert_no_pin().await;
    // Another action or another id is ignored too.
    rig.click(id, "default").await;
    rig.click(id + 7, "unlock").await;
    rig.assert_no_pin().await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1234"));
    rig.assert_no_pin().await;
}

#[tokio::test]
async fn invalid_pin_is_refused_and_not_sent() {
    let mut rig = Rig::start(true, echo_prompt("12a4")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Open,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    rig.notify_id(2).await;
    rig.assert_no_pin().await;
    match &rig.notifies()[1] {
        Call::Notify {
            summary,
            body,
            actions,
            ..
        } => {
            assert_eq!(summary, "Couldn't unlock Test Phone");
            assert_eq!(body, "the PIN must be 4 to 16 digits");
            assert_eq!(actions, &["unlock", "Try again"]);
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn wrong_pin_notifies_once_no_retry() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1234"));
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("wrong PIN".into()),
    })
    .await;
    rig.notify_id(2).await;
    rig.assert_no_pin().await;
    let notifies = rig.notifies();
    assert_eq!(notifies.len(), 2, "{notifies:?}");
    let wrong: Vec<_> = notifies
        .iter()
        .filter(|c| matches!(c, Call::Notify { summary, .. } if summary.starts_with("That PIN didn't unlock")))
        .collect();
    assert_eq!(wrong.len(), 1, "{notifies:?}");
    match wrong[0] {
        Call::Notify {
            summary, actions, ..
        } => {
            assert_eq!(summary, "That PIN didn't unlock Test Phone");
            assert_eq!(actions, &["unlock", "Try again"]);
        }
        _ => unreachable!(),
    }
    // "Try again" prompts once more, on the user's click only.
    let id = rig.notify_id(2).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1234"));
}

#[tokio::test]
async fn unconfirmed_unlock_does_not_blame_the_pin() {
    let rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    rig.notify_id(1).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("unlock not confirmed".into()),
    })
    .await;
    rig.notify_id(2).await;
    match &rig.notifies()[1] {
        Call::Notify { summary, body, .. } => {
            assert_eq!(summary, "Couldn't unlock Test Phone");
            assert_eq!(
                body,
                "Lantern couldn't confirm Test Phone unlocked. Check the phone before trying again."
            );
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn success_closes_notice_and_reopens_pending() {
    let rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Open,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: true,
        reason: None,
    })
    .await;
    rig.send(LockEvent::Reopen {
        serial: "dev".into(),
        apps: vec![("com.foo".into(), 0), ("com.bar".into(), 10)],
    })
    .await;
    let log = rig.reopened.clone();
    let mut lines = wait_for("both reopens", Duration::from_secs(5), || {
        let text = std::fs::read_to_string(&log).ok()?;
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        (lines.len() >= 2).then_some(lines)
    })
    .await;
    lines.sort();
    assert_eq!(
        lines,
        [
            "open --phone dev -- com.foo",
            "open --phone dev --user 10 -- com.bar"
        ]
    );
    assert!(rig.calls().contains(&Call::Close(id)), "{:?}", rig.calls());
}

#[tokio::test]
async fn no_notification_server_is_harmless() {
    let mut rig = Rig::start(false, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("wrong PIN".into()),
    })
    .await;
    rig.send(LockEvent::Unlocked {
        serial: "s1".into(),
    })
    .await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Open,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!rig.task.is_finished(), "run must keep going");
    rig.assert_no_pin().await;
    // It ends cleanly when the daemon drops its sender.
    rig.events.take();
    let task = std::mem::replace(&mut rig.task, tokio::spawn(async { Ok(()) }));
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("run did not end")
        .unwrap()
        .unwrap();
}

/// A PIN dialog that answers `text` after `secs` seconds.
fn slow_prompt(secs: &str, text: &str) -> Prompt {
    Prompt {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), format!("sleep {secs}; echo {text}")],
    }
}

/// R6: the PIN carries the serial of the phone whose notification was clicked, even when the
/// session moved to another phone while the dialog was open (the run loop then wipes it).
#[tokio::test]
async fn pin_is_tagged_with_the_phone_clicked() {
    let mut rig = Rig::start(true, slow_prompt("0.5", "1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.view.send_modify(|view| {
        view.phones[0].serial = "s2".into();
        view.phones[0].name = Some("Other".into());
    });
    let (serial, got) = rig.next_tagged_pin().await;
    assert_eq!(serial, "s1");
    assert_eq!(got, pin("1234"));
}

/// R6: an answer whose locked stretch ended since the click (unlocked on the phone, or the
/// session ended) is wiped, not handed on.
#[tokio::test]
async fn answer_after_the_stretch_ended_is_dropped() {
    let mut rig = Rig::start(true, slow_prompt("0.5", "1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.send(LockEvent::Unlocked {
        serial: "s1".into(),
    })
    .await;
    // A new stretch before the answer does not revive it.
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Open,
    })
    .await;
    rig.assert_no_pin_within(Duration::from_millis(1500)).await;
}

/// The tray's request takes the notification's path: one dialog, the PIN tagged with the
/// phone shown at the click. It only works during a locked stretch.
#[tokio::test]
async fn request_prompts_only_while_locked() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    // Not locked yet (or the click raced the unlock): no dialog.
    rig.request.ask("s1".into());
    rig.assert_no_pin().await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    rig.notify_id(1).await;
    rig.request.ask("s1".into());
    assert_eq!(rig.next_pin().await, pin("1234"));
    rig.assert_no_pin().await;
    // After the stretch ends, a request does nothing again.
    rig.send(LockEvent::Unlocked {
        serial: "s1".into(),
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.request.ask("s1".into());
    rig.assert_no_pin().await;
}

/// One dialog at a time, whichever source clicked: a tray request or a notification click
/// while a dialog is open does nothing.
#[tokio::test]
async fn second_click_while_dialog_open_does_nothing() {
    let mut rig = Rig::start(true, slow_prompt("0.5", "1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.request.ask("s1".into());
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.click(id, "unlock").await;
    rig.request.ask("s1".into());
    assert_eq!(rig.next_pin().await, pin("1234"));
    rig.assert_no_pin_within(Duration::from_millis(1500)).await;
    // Once it answered and its PIN's result came (design A15), the next click opens a new one.
    rig.send(result(false, Some("wrong PIN"))).await;
    rig.request.ask("s1".into());
    assert_eq!(rig.next_pin().await, pin("1234"));
}

/// The tray's request names its phone: a request for a phone that isn't the live, locked one
/// opens no dialog (the answer would go to another phone).
#[tokio::test]
async fn tray_request_for_another_phone_opens_nothing() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    rig.notify_id(1).await;
    rig.request.ask("s2".into());
    rig.assert_no_pin().await;
    // The live phone's own request still prompts, pinned to it.
    rig.request.ask("s1".into());
    assert_eq!(rig.next_pin().await, pin("1234"));
    rig.assert_no_pin().await;
}

/// Plasma shows a summary as plain text and a body as markup: the phone's name and the
/// failure reason are escaped in bodies only.
#[tokio::test]
async fn names_are_escaped() {
    let rig = Rig::start(true, echo_prompt("12a4")).await;
    rig.view
        .send_modify(|view| view.phones[0].name = Some("A&B <1>".into()));
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("<odd> & more".into()),
    })
    .await;
    rig.notify_id(2).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("unlock not confirmed".into()),
    })
    .await;
    rig.notify_id(3).await;
    // The dialog's answer is not a PIN: its own notice.
    rig.click(id, "unlock").await;
    rig.notify_id(4).await;
    let texts: Vec<(String, String)> = rig
        .notifies()
        .into_iter()
        .map(|call| match call {
            Call::Notify { summary, body, .. } => (summary, body),
            _ => unreachable!(),
        })
        .collect();
    let pair = |s: &str, b: &str| (s.to_owned(), b.to_owned());
    assert_eq!(
        texts,
        [
            pair(
                "Unlock your A&B <1>",
                "Lantern can't paste or open apps while A&amp;B &lt;1&gt; is locked."
            ),
            pair("Couldn't unlock A&B <1>", "&lt;odd&gt; &amp; more"),
            pair(
                "Couldn't unlock A&B <1>",
                "Lantern couldn't confirm A&amp;B &lt;1&gt; unlocked. Check the phone before trying again."
            ),
            pair("Couldn't unlock A&B <1>", "the PIN must be 4 to 16 digits"),
        ]
    );
}

/// Phones `a` ("Pixel") and `b` ("Other"), both live.
fn two_view() -> View {
    let mut a = locked_view().phones.remove(0);
    a.serial = "a".into();
    a.name = Some("Pixel".into());
    let mut b = a.clone();
    b.serial = "b".into();
    b.name = Some("Other".into());
    View { phones: vec![a, b] }
}

/// A PIN dialog that appends the phone's name to `log`, then answers 1234 after `secs`.
fn naming_prompt(log: &Path, secs: &str) -> Prompt {
    Prompt {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "printf '%s\\n' \"$1\" >> '{}'; sleep {secs}; echo 1234",
                log.display()
            ),
            "sh".into(),
            "{name}".into(),
        ],
    }
}

fn locked(serial: &str) -> LockEvent {
    LockEvent::Locked {
        serial: serial.into(),
        reason: LockReason::Clipboard,
    }
}

/// The hub's "not sent" for the PIN of phone `serial` stamped `session`, hand-off `handoff`.
fn not_sent(serial: &str, session: u64, handoff: u64) -> LockEvent {
    LockEvent::NotSent {
        serial: serial.into(),
        session,
        handoff,
    }
}

fn unlocked(serial: &str) -> LockEvent {
    LockEvent::Unlocked {
        serial: serial.into(),
    }
}

/// The names the dialog was run for, in order.
fn asked(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Each phone's stretch has its own notice; neither replaces the other.
#[tokio::test]
async fn two_phones_two_notices() {
    let rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    rig.notify_id(1).await;
    rig.send(locked("b")).await;
    rig.notify_id(2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let got: Vec<(u32, String)> = rig
        .notifies()
        .into_iter()
        .map(|call| match call {
            Call::Notify {
                replaces, summary, ..
            } => (replaces, summary),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        got,
        [
            (0, "Unlock your Pixel".to_owned()),
            (0, "Unlock your Other".to_owned())
        ]
    );
    assert!(!rig.calls().iter().any(|c| matches!(c, Call::Close(_))));
}

/// Review Focus 3: b locks while a's dialog is open; the answer goes to a, never to b.
#[tokio::test]
async fn answer_goes_to_the_phone_asked_for() {
    let mut rig = Rig::start_view(two_view(), slow_prompt("0.5", "1234")).await;
    rig.send(locked("a")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.send(locked("b")).await;
    let (serial, got) = rig.next_tagged_pin().await;
    assert_eq!(serial, "a");
    assert_eq!(got, pin("1234"));
    rig.assert_no_pin_within(Duration::from_millis(1000)).await;
}

/// Decision 10: b's click during a's dialog is queued and opens b's dialog after a's answer;
/// if b unlocked meanwhile, it opens nothing.
#[tokio::test]
async fn click_for_b_while_a_asks_is_queued() {
    let log = std::env::temp_dir().join(format!(
        "lantern-unlock-asked-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_file(&log);
    let mut rig = Rig::start_view(two_view(), naming_prompt(&log, "0.5")).await;
    rig.send(locked("a")).await;
    let a_id = rig.notify_id(1).await;
    rig.send(locked("b")).await;
    let b_id = rig.notify_id(2).await;
    rig.click(a_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.click(b_id, "unlock").await;
    // Twice is still one queued dialog.
    rig.request.ask("b".into());
    let (serial, _) = rig.next_tagged_pin().await;
    assert_eq!(serial, "a");
    let (serial, got) = rig.next_tagged_pin().await;
    assert_eq!(serial, "b");
    assert_eq!(got, pin("1234"));
    rig.assert_no_pin_within(Duration::from_millis(1000)).await;
    assert_eq!(asked(&log), ["Pixel", "Other"]);
    // Both PINs' results (a later click of a phone waits for its PIN's result, design A15).
    for serial in ["a", "b"] {
        rig.send(LockEvent::Result {
            serial: serial.into(),
            ok: true,
            reason: None,
        })
        .await;
    }

    // b unlocks before a's dialog answers: b's queued click opens nothing.
    let _ = std::fs::remove_file(&log);
    rig.send(unlocked("a")).await;
    rig.send(unlocked("b")).await;
    rig.send(locked("a")).await;
    let a_id = rig.notify_id(3).await;
    rig.send(locked("b")).await;
    let b_id = rig.notify_id(4).await;
    rig.click(a_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.click(b_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    rig.send(unlocked("b")).await;
    let (serial, _) = rig.next_tagged_pin().await;
    assert_eq!(serial, "a");
    rig.assert_no_pin_within(Duration::from_millis(1000)).await;
    assert_eq!(asked(&log), ["Pixel"]);
    let _ = std::fs::remove_file(&log);
}

#[tokio::test]
async fn unlock_of_one_closes_only_its_notice() {
    let mut rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    let a_id = rig.notify_id(1).await;
    rig.send(locked("b")).await;
    let b_id = rig.notify_id(2).await;
    rig.send(LockEvent::Result {
        serial: "a".into(),
        ok: true,
        reason: None,
    })
    .await;
    let calls = rig.calls.clone();
    wait_for("a's notice closed", Duration::from_secs(5), || {
        calls
            .lock()
            .unwrap()
            .contains(&Call::Close(a_id))
            .then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !rig.calls().contains(&Call::Close(b_id)),
        "{:?}",
        rig.calls()
    );
    // b's notice still prompts, for b.
    rig.click(b_id, "unlock").await;
    let (serial, _) = rig.next_tagged_pin().await;
    assert_eq!(serial, "b");
    // a's old notice id does nothing now.
    rig.click(a_id, "unlock").await;
    rig.assert_no_pin().await;
}

/// a's stretch ends during a's dialog while b stays locked: the answer is wiped, and goes to
/// nobody.
#[tokio::test]
async fn answer_after_its_stretch_ended_is_wiped() {
    let mut rig = Rig::start_view(two_view(), slow_prompt("0.5", "1234")).await;
    rig.send(locked("a")).await;
    let id = rig.notify_id(1).await;
    rig.send(locked("b")).await;
    rig.notify_id(2).await;
    rig.click(id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.send(unlocked("a")).await;
    rig.assert_no_pin_within(Duration::from_millis(1500)).await;
}

#[tokio::test]
async fn tray_request_needs_that_phones_stretch() {
    let mut rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    rig.notify_id(1).await;
    rig.request.ask("b".into());
    rig.assert_no_pin().await;
    rig.request.ask("a".into());
    assert_eq!(rig.next_tagged_pin().await.0, "a");
    rig.send(locked("b")).await;
    rig.notify_id(2).await;
    rig.request.ask("b".into());
    assert_eq!(rig.next_tagged_pin().await.0, "b");
    rig.assert_no_pin().await;
}

/// Task 4 note: b locks while a's stretch is open (the hub forwards only that first edge). b
/// gets its notice at once, and it still prompts after a's stretch ended.
#[tokio::test]
async fn second_phone_locked_during_a_stretch_still_prompts() {
    let mut rig = Rig::start_view(two_view(), slow_prompt("0.3", "1234")).await;
    rig.send(locked("a")).await;
    let a_id = rig.notify_id(1).await;
    rig.click(a_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    rig.send(locked("b")).await;
    let b_id = rig.notify_id(2).await;
    rig.send(unlocked("a")).await;
    // a's answer is wiped (its stretch ended); b's notice is still there and prompts for b.
    rig.assert_no_pin_within(Duration::from_millis(800)).await;
    assert!(
        !rig.calls().contains(&Call::Close(b_id)),
        "{:?}",
        rig.calls()
    );
    rig.click(b_id, "unlock").await;
    let (serial, got) = rig.next_tagged_pin().await;
    assert_eq!(serial, "b");
    assert_eq!(got, pin("1234"));
}

/// Decision 15: when lanternd stops (its events sender dropped), each phone's notice on screen
/// is closed before `run` returns.
#[tokio::test]
async fn notice_closes_when_events_end() {
    let mut rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    let a = rig.notify_id(1).await;
    rig.send(locked("b")).await;
    let b = rig.notify_id(2).await;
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
    let mut want = vec![a, b];
    want.sort();
    assert_eq!(closes, want, "{:?}", rig.calls());
}

/// R9 m3: a failed result arriving after that phone's stretch ended (it was unlocked by hand
/// meanwhile) is only logged: no notice inviting another PIN.
#[tokio::test]
async fn failed_result_after_the_stretch_ended_is_not_shown() {
    let rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.send(unlocked("s1")).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("unlock not confirmed".into()),
    })
    .await;
    // A result for a phone never locked is not shown either.
    rig.send(LockEvent::Result {
        serial: "zz".into(),
        ok: false,
        reason: Some("wrong PIN".into()),
    })
    .await;
    wait_for("the close", Duration::from_secs(5), || {
        rig.calls().contains(&Call::Close(id)).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.notifies().len(), 1, "{:?}", rig.calls());
    // The next stretch prompts as usual, and a failure in it is shown.
    rig.send(locked("s1")).await;
    rig.notify_id(2).await;
    rig.send(LockEvent::Result {
        serial: "s1".into(),
        ok: false,
        reason: Some("wrong PIN".into()),
    })
    .await;
    rig.notify_id(3).await;
}

/// R9 m6: b's click queued behind a's dialog is dropped when b unlocks; b's next stretch opens
/// no dialog unless clicked again.
#[tokio::test]
async fn queued_click_is_dropped_when_that_phone_unlocks() {
    let log = std::env::temp_dir().join(format!(
        "lantern-unlock-asked-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_file(&log);
    let mut rig = Rig::start_view(two_view(), naming_prompt(&log, "0.8")).await;
    rig.send(locked("a")).await;
    let a_id = rig.notify_id(1).await;
    rig.send(locked("b")).await;
    let b_id = rig.notify_id(2).await;
    rig.click(a_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.click(b_id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    // b unlocks and locks again while a's dialog is still open.
    rig.send(unlocked("b")).await;
    rig.send(locked("b")).await;
    rig.notify_id(3).await;
    let (serial, _) = rig.next_tagged_pin().await;
    assert_eq!(serial, "a");
    rig.assert_no_pin_within(Duration::from_millis(1500)).await;
    assert_eq!(asked(&log), ["Pixel"]);
    let _ = std::fs::remove_file(&log);
}

/// R10 (4): a PIN dialog still open when lanternd stops must not hold its shutdown (a blocking
/// dialog kept the runtime alive until the user answered, up to systemd's 90 s stop timeout).
/// The dialog here records its pid and sleeps 20 s; once `events` closes, `run` ends, and the
/// whole runtime is down within the 3 s shutdown notice budget, with the dialog killed.
#[test]
fn open_pin_dialog_does_not_hold_shutdown() {
    let pidfile = std::env::temp_dir().join(format!(
        "lantern-unlock-dialog-pid-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_file(&pidfile);
    let prompt = Prompt {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!("echo $$ > '{}'; exec sleep 20", pidfile.display()),
        ],
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let pid: i32 = rt.block_on(async {
        let mut rig = Rig::start(true, prompt).await;
        rig.send(locked("s1")).await;
        let id = rig.notify_id(1).await;
        rig.click(id, "unlock").await;
        let pid = wait_for("the dialog", Duration::from_secs(5), || {
            std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
        })
        .await;
        // lanternd stops: the run loop drops the prompt's events sender.
        rig.events.take();
        let task = std::mem::replace(&mut rig.task, tokio::spawn(async { Ok(()) }));
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("run did not end")
            .unwrap()
            .unwrap();
        assert!(rig.pins.try_recv().is_err(), "a PIN was handed on");
        pid
    });
    let stopping = std::time::Instant::now();
    drop(rt);
    let took = stopping.elapsed();
    let _ = std::fs::remove_file(&pidfile);
    assert!(took < Duration::from_secs(3), "shutdown held for {took:?}");
    // The dialog is gone (or a zombie awaiting its reaper), not still asking.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|s| s.split_whitespace().next());
        if stat.is_empty() || state == Some("Z") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the dialog still runs: {stat}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Review Important 1 (the same rule as the phone notifications): after a notification
/// server restart, an unlock notice id from the old server is never used with the new one.
/// The first notice after it is new, a click on it prompts for its own phone, and the other
/// phone's pre-restart notice closes nothing on the new server.
#[tokio::test]
async fn server_restart_forgets_the_old_notices() {
    let mut rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    rig.notify_id(1).await;
    rig.send(locked("b")).await;
    rig.notify_id(2).await;
    rig.restart_server().await;
    rig.send(LockEvent::Result {
        serial: "b".into(),
        ok: false,
        reason: None,
    })
    .await;
    let id = rig.notify_id(1).await;
    match &rig.notifies()[0] {
        Call::Notify { replaces, .. } => {
            assert_eq!(*replaces, 0, "a pre-restart id as replaces_id")
        }
        _ => unreachable!(),
    }
    assert_eq!(id, 1, "the new server numbers from 1 again");
    rig.send(unlocked("a")).await;
    // Sync point: events are handled in order.
    rig.send(LockEvent::Result {
        serial: "b".into(),
        ok: false,
        reason: None,
    })
    .await;
    rig.notify_id(2).await;
    assert!(
        !rig.calls().iter().any(|c| matches!(c, Call::Close(_))),
        "a pre-restart id reached the new server: {:?}",
        rig.calls()
    );
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_tagged_pin().await.0, "b");
}

/// Review minor #7: Plasma's `ActivationToken(id, token)` has `ActionInvoked`'s body shape; it
/// is never a click, even with the token text "unlock".
#[tokio::test]
async fn activation_token_is_not_an_action() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Clipboard,
    })
    .await;
    let id = rig.notify_id(1).await;
    emit_token(rig.server.as_ref().unwrap(), id, "unlock").await;
    rig.assert_no_pin().await;
    // The notice still works.
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1234"));
}

// --- the saved PIN (Plan 7) ------------------------------------------------------------------

/// `s1` ("Test Phone"), locked, with "Remember Test Phone's PIN" on.
fn remember_view() -> View {
    let mut view = locked_view();
    view.phones[0].remember_pin = true;
    view
}

/// `s1` ("Test Phone") and `s2` ("Other"), both with the option on.
fn remember_two() -> View {
    let mut view = remember_view();
    let mut other = view.phones[0].clone();
    other.serial = "s2".into();
    other.name = Some("Other".into());
    view.phones.push(other);
    view
}

fn result(ok: bool, reason: Option<&str>) -> LockEvent {
    LockEvent::Result {
        serial: "s1".into(),
        ok,
        reason: reason.map(str::to_owned),
    }
}

fn item_2468() -> Vec<FakeItem> {
    vec![FakeItem::lantern("s1", b"2468")]
}

/// The `n`th notice is today's "Unlock your Test Phone" with **Enter PIN…**.
async fn assert_locked_notice(rig: &Rig, n: usize) {
    let (summary, _, actions) = rig.notice(n).await;
    assert_eq!(summary, "Unlock your Test Phone");
    assert_eq!(actions, ["unlock", "Enter PIN…"]);
}

/// The `n`th notice is the "couldn't confirm" text with **Enter PIN…**.
async fn assert_unconfirmed_notice(rig: &Rig, n: usize) {
    let (summary, body, actions) = rig.notice(n).await;
    assert_eq!(summary, "Couldn't unlock Test Phone");
    assert_eq!(
        body,
        "Lantern couldn't confirm Test Phone unlocked. Check the phone before trying again."
    );
    assert_eq!(actions, ["unlock", "Enter PIN…"]);
}

fn no_unlock_no_prompt(rig: &Rig) {
    let calls = rig.secret_calls();
    assert!(!calls.contains(&SecretCall::Unlock), "{calls:?}");
    assert!(!calls.contains(&SecretCall::Prompt), "{calls:?}");
}

#[tokio::test]
async fn saved_pin_unlocks_without_a_notice() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    assert_eq!(rig.next_saved_pin().await, pin("2468"));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(rig.notifies().is_empty(), "{:?}", rig.calls());
    rig.send(result(true, None)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rig.notifies().is_empty(), "{:?}", rig.calls());
    no_unlock_no_prompt(&rig);
}

#[tokio::test]
async fn saved_pin_only_for_its_serial() {
    let mut rig = Rig::start_saved(
        remember_two(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s2")).await;
    let (summary, ..) = rig.notice(1).await;
    assert_eq!(summary, "Unlock your Other");
    rig.assert_no_pin().await;
    rig.send(locked("s1")).await;
    assert_eq!(rig.next_saved_pin().await, pin("2468"));
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
}

#[tokio::test]
async fn one_automatic_attempt_per_stretch() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(result(false, Some("lock screen not reached")))
        .await;
    assert_locked_notice(&rig, 1).await;
    rig.record_until("the pre-write cleared", "s1", |r| !r.pin_rejected)
        .await;
    assert!(rig.record("s1").remember_pin);
    assert_eq!(rig.values("s1").len(), 1, "the item is kept");
    // More locks in the same stretch: no second attempt.
    for _ in 0..3 {
        rig.send(locked("s1")).await;
    }
    rig.assert_no_pin().await;
    // A new stretch: a new attempt.
    rig.send(unlocked("s1")).await;
    rig.send(locked("s1")).await;
    assert_eq!(rig.next_saved_pin().await, pin("2468"));
}

#[tokio::test]
async fn wrong_saved_pin_is_forgotten_record_first() {
    let saw = Arc::new(Mutex::new(Vec::<bool>::new()));
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    {
        let (state, saw) = (rig.state.clone(), saw.clone());
        rig.fake().on_delete = Some(Box::new(move || {
            let rejected = companion::read_record(&state, "s1").is_some_and(|r| r.pin_rejected);
            saw.lock().unwrap().push(rejected);
        }));
    }
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(result(false, Some("wrong PIN"))).await;
    let (summary, body, actions) = rig.notice(1).await;
    assert_eq!(summary, "The saved PIN didn't unlock Test Phone");
    assert_eq!(body, "Lantern forgot it.");
    assert_eq!(actions, ["unlock", "Enter PIN…"]);
    rig.items_until("s1", 0).await;
    assert_eq!(
        *saw.lock().unwrap(),
        [true],
        "the record said so before the delete"
    );
    assert!(rig.record("s1").pin_rejected);
    // The next stretch hands on nothing.
    rig.send(unlocked("s1")).await;
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 2).await;
    rig.assert_no_pin().await;
}

#[tokio::test]
async fn maybe_typed_reasons_forget() {
    for reason in [
        Some("unlock not confirmed"),
        Some("unlock failed"),
        Some("something new"),
        None,
    ] {
        let mut rig = Rig::start_saved(
            remember_view(),
            echo_prompt("1234"),
            SavedOpts::with_items(item_2468()),
        )
        .await;
        rig.send(locked("s1")).await;
        rig.next_saved_pin().await;
        rig.send(result(false, reason)).await;
        assert_unconfirmed_notice(&rig, 1).await;
        rig.items_until("s1", 0).await;
        assert!(rig.record("s1").pin_rejected, "{reason:?}");
        rig.send(unlocked("s1")).await;
        rig.send(locked("s1")).await;
        assert_locked_notice(&rig, 2).await;
        rig.assert_no_pin().await;
    }
}

#[tokio::test]
async fn untyped_reasons_keep_the_item() {
    for reason in ["lock screen not reached", "lock state unknown", "busy"] {
        let mut rig = Rig::start_saved(
            remember_view(),
            echo_prompt("1234"),
            SavedOpts::with_items(item_2468()),
        )
        .await;
        rig.send(locked("s1")).await;
        rig.next_saved_pin().await;
        rig.send(result(false, Some(reason))).await;
        assert_locked_notice(&rig, 1).await;
        rig.record_until(reason, "s1", |r| !r.pin_rejected && r.remember_pin)
            .await;
        assert_eq!(rig.values("s1").len(), 1, "{reason}: the item is kept");
        assert_eq!(rig.deletes(), 0, "{reason}");
        rig.send(unlocked("s1")).await;
        rig.send(locked("s1")).await;
        assert_eq!(rig.next_saved_pin().await, pin("2468"), "{reason}");
    }
}

#[tokio::test]
async fn failed_delete_then_restart_sends_nothing() {
    let mut opts = SavedOpts::with_items(item_2468());
    opts.fake.as_mut().unwrap().prompt_on_delete = true;
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1234"), opts).await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(result(false, Some("wrong PIN"))).await;
    let fake = rig.secrets.clone().unwrap();
    let deletes = |fake: &Arc<Mutex<FakeSecrets>>| {
        fake.lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| matches!(c, SecretCall::Delete(_)))
            .count()
    };
    wait_for("the failed delete", Duration::from_secs(5), || {
        (deletes(&fake) == 1).then_some(())
    })
    .await;
    assert_eq!(rig.values("s1").len(), 1, "the delete needed a prompt");
    rig.stop().await;
    rig.restart().await;
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    let (summary, ..) = rig.notice(2).await;
    assert_eq!(summary, "Unlock your Test Phone");
    wait_for("another delete", Duration::from_secs(5), || {
        (deletes(&fake) == 2).then_some(())
    })
    .await;
    no_unlock_no_prompt(&rig);
}

#[tokio::test]
async fn wallet_unavailable_falls_back_and_runs_no_prompt() {
    let mut locked_item = FakeItem::lantern("s1", b"2468");
    locked_item.locked = true;
    let cases: Vec<(&str, Option<FakeSecrets>)> = vec![
        (
            "collection locked",
            Some(FakeSecrets {
                items: item_2468(),
                collection_locked: true,
                ..Default::default()
            }),
        ),
        (
            "item locked",
            Some(FakeSecrets {
                items: vec![locked_item],
                ..Default::default()
            }),
        ),
        (
            // Slower than the test's 5 s wait for the notice: only the operation limit (600 ms
            // here) lets the notice come at all.
            "slow",
            Some(FakeSecrets {
                items: item_2468(),
                delay: Some(Duration::from_secs(60)),
                ..Default::default()
            }),
        ),
        ("no service", None),
    ];
    for (case, fake) in cases {
        let has_fake = fake.is_some();
        let mut rig = Rig::start_saved(
            remember_view(),
            echo_prompt("1234"),
            SavedOpts {
                fake,
                ..Default::default()
            },
        )
        .await;
        rig.send(locked("s1")).await;
        // Within the rig's 5 s wait for a notice: no wall-clock bound of its own.
        assert_locked_notice(&rig, 1).await;
        rig.assert_no_pin().await;
        if has_fake {
            no_unlock_no_prompt(&rig);
        }
        assert!(!rig.record("s1").pin_rejected, "{case}");
    }
}

#[tokio::test]
async fn two_items_for_one_serial_use_none() {
    let mut second = FakeItem::lantern("s1", b"1357");
    second.label = "another tool's copy".into();
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(vec![FakeItem::lantern("s1", b"2468"), second]),
    )
    .await;
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 1).await;
    rig.assert_no_pin().await;
    assert!(
        !rig.secret_calls()
            .iter()
            .any(|c| matches!(c, SecretCall::GetSecret(_))),
        "no secret read"
    );
}

/// The dialog's PIN typed for `serial` (record on, no item; `pre_rejected` sets the record's
/// `pin_rejected` first), then the helper's `answer`.
async fn typed_then(view: View, answer: LockEvent, serial: &str, pre_rejected: bool) -> Rig {
    let mut rig = Rig::start_saved(view, echo_prompt("1357"), SavedOpts::default()).await;
    // The record says on (the view may not).
    companion::set_remember_pin(&rig.state, serial).unwrap();
    if pre_rejected {
        companion::set_pin_rejected(&rig.state, serial).unwrap();
    }
    rig.send(locked(serial)).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let got = rig.next_pin_for().await;
    assert_eq!((got.serial.as_str(), got.saved), (serial, false));
    assert_eq!(got.pin, pin("1357"));
    rig.send(answer).await;
    rig
}

#[tokio::test]
async fn typed_pin_saved_only_after_clean_ok() {
    let rig = typed_then(remember_view(), result(true, None), "s1", true).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()], "the typed digits");
    assert_eq!(rig.fake().items[0].label, "Lantern PIN for Test Phone");
    rig.record_until("pin_rejected removed", "s1", |r| {
        !r.pin_rejected && r.remember_pin
    })
    .await;

    // No save: "already unlocked", a failure, the option off in the view, a wireless serial.
    let mut off = remember_view();
    off.phones[0].remember_pin = false;
    let mut wireless = remember_view();
    wireless.phones[0].serial = "192.168.1.5:5555".into();
    let wireless_result = LockEvent::Result {
        serial: "192.168.1.5:5555".into(),
        ok: true,
        reason: None,
    };
    let cases = [
        (
            remember_view(),
            result(true, Some("already unlocked")),
            "s1",
        ),
        (remember_view(), result(false, Some("wrong PIN")), "s1"),
        (off, result(true, None), "s1"),
        (wireless, wireless_result, "192.168.1.5:5555"),
    ];
    for (view, answer, serial) in cases {
        let rig = typed_then(view, answer, serial, false).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(rig.creates(), 0, "{serial}");
    }
}

/// A `/bin/sh` dialog that writes its arguments to `log` and answers 1234.
fn recording_prompt(log: &Path) -> Prompt {
    let mut args = vec![
        "-c".to_owned(),
        format!("printf '%s\\n' \"$@\" > '{}'; echo 1234", log.display()),
        "sh".to_owned(),
    ];
    args.extend(Prompt::kdialog().args);
    Prompt {
        program: "/bin/sh".into(),
        args,
    }
}

#[tokio::test]
async fn dialog_says_it_will_remember() {
    for (on, want) in [
        (
            true,
            "<qt>Enter the PIN for Test Phone. Lantern will remember it.</qt>",
        ),
        (false, "<qt>Enter the PIN for Test Phone</qt>"),
    ] {
        let mut view = remember_view();
        view.phones[0].remember_pin = on;
        let log = std::env::temp_dir().join(format!(
            "lantern-unlock-remember-{}-{on}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&log);
        let mut rig = Rig::start_saved(view, recording_prompt(&log), SavedOpts::default()).await;
        rig.send(locked("s1")).await;
        let id = rig.notify_id(1).await;
        rig.click(id, "unlock").await;
        rig.next_pin().await;
        let args = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        assert_eq!(args.lines().last(), Some(want), "option {on}");
    }
}

#[tokio::test]
async fn click_during_automatic_attempt_waits() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.request.ask("s1".into());
    rig.assert_no_pin().await;
    rig.send(result(false, Some("lock screen not reached")))
        .await;
    assert_eq!(rig.next_pin().await, pin("1234"), "the dialog ran after it");

    // During the lookup.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts {
            fake: Some(FakeSecrets {
                delay: Some(Duration::from_millis(300)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(4),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.request.ask("s1".into());
    rig.assert_no_pin().await;
    assert_eq!(rig.next_pin().await, pin("1234"));
    assert!(
        rig.secret_calls()
            .contains(&SecretCall::Search(attrs("s1"))),
        "the lookup ended first"
    );
}

/// A rig with item `s1` = 2468, the fake's replies delayed by 300 ms and limits 2 s / 10 s.
async fn slow_rig() -> Rig {
    Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts {
            fake: Some(FakeSecrets {
                items: item_2468(),
                delay: Some(Duration::from_millis(300)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(10),
            ..Default::default()
        },
    )
    .await
}

#[tokio::test]
async fn rejection_is_recorded_before_shutdown() {
    let mut rig = slow_rig().await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(result(false, Some("wrong PIN"))).await;
    rig.stop().await;
    assert!(
        rig.record("s1").pin_rejected,
        "the loop wrote it before the chore"
    );

    // Handed on, then lanternd stops with no result: the pre-write stays, the item too.
    let mut rig = slow_rig().await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.stop().await;
    let record = rig.record("s1");
    assert!(record.pin_rejected && record.remember_pin, "{record:?}");
    assert_eq!(
        rig.values("s1").len(),
        1,
        "the delete is owed to the next start"
    );
}

#[tokio::test]
async fn not_sent_keeps_the_item() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    // Its stamp: the stretch began with no `Connected` seen (0); its hand-off: the last.
    rig.send(not_sent("s1", 0, rig.handoff)).await;
    assert_locked_notice(&rig, 1).await;
    rig.record_until("the pre-write cleared", "s1", |r| {
        !r.pin_rejected && r.remember_pin
    })
    .await;
    assert_eq!(rig.values("s1").len(), 1);
    assert_eq!(rig.deletes(), 0);
}

/// Decision 16 / A12 test 1.
#[tokio::test]
async fn rejected_is_written_before_the_hand_off() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    let record = rig.record("s1");
    assert!(record.pin_rejected && record.remember_pin, "{record:?}");
    // The reject set is not involved: the dialog is not refused afterwards.
    rig.send(result(false, Some("lock screen not reached")))
        .await;
    rig.notify_id(1).await;
    rig.request.ask("s1".into());
    assert_eq!(rig.next_pin().await, pin("1234"));
}

/// A12 test 2.
#[tokio::test]
async fn ok_clears_rejected_and_keeps_the_item() {
    for reason in [None, Some("already unlocked")] {
        let mut rig = Rig::start_saved(
            remember_view(),
            echo_prompt("1234"),
            SavedOpts::with_items(item_2468()),
        )
        .await;
        rig.send(locked("s1")).await;
        rig.next_saved_pin().await;
        rig.send(result(true, reason)).await;
        rig.record_until("cleared", "s1", |r| !r.pin_rejected && r.remember_pin)
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(rig.values("s1").len(), 1, "{reason:?}");
        assert_eq!(rig.deletes(), 0, "{reason:?}");
    }

    // The option switched off during the attempt, as the run loop does it.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.view.send_modify(|v| v.phones[0].remember_pin = false);
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.deletes(), 0, "the delete waits for the attempt");
    rig.send(result(true, None)).await;
    rig.items_until("s1", 0).await;
    rig.record_until("neither key", "s1", |r| !r.pin_rejected && !r.remember_pin)
        .await;

    // The same with a delete that fails: the inline clear after the unlock left the flag (the
    // option was off), so the delete stays owed.
    let mut opts = SavedOpts::with_items(item_2468());
    opts.fake.as_mut().unwrap().prompt_on_delete = true;
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1234"), opts).await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.view.send_modify(|v| v.phones[0].remember_pin = false);
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    rig.send(result(true, None)).await;
    let fake = rig.secrets.clone().unwrap();
    wait_for("the failed delete", Duration::from_secs(5), || {
        fake.lock()
            .unwrap()
            .calls
            .iter()
            .any(|c| matches!(c, SecretCall::Delete(_)))
            .then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let record = rig.record("s1");
    assert!(record.pin_rejected && !record.remember_pin, "{record:?}");
}

/// A12 test 3.
#[tokio::test]
async fn untyped_clears_rejected_and_keeps_the_item() {
    // The saved attempt's stamp: no `Connected` seen (0); its hand-off: the rig's first (1).
    let not_sent = not_sent("s1", 0, 1);
    for end in [
        result(false, Some("lock screen not reached")),
        result(false, Some("lock state unknown")),
        result(false, Some("busy")),
        not_sent,
    ] {
        let mut rig = Rig::start_saved(
            remember_view(),
            echo_prompt("1234"),
            SavedOpts::with_items(item_2468()),
        )
        .await;
        rig.send(locked("s1")).await;
        rig.next_saved_pin().await;
        rig.send(end.clone()).await;
        assert_locked_notice(&rig, 1).await;
        rig.record_until("cleared", "s1", |r| !r.pin_rejected && r.remember_pin)
            .await;
        assert_eq!(rig.values("s1").len(), 1, "{end:?}");
        assert_eq!(rig.deletes(), 0, "{end:?}");
        rig.send(unlocked("s1")).await;
        rig.send(locked("s1")).await;
        assert_eq!(rig.next_saved_pin().await, pin("2468"), "{end:?}");
    }
}

/// A12 test 4: lanternd killed mid-attempt.
#[tokio::test]
async fn killed_mid_attempt_sends_nothing_and_forgets() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.kill().await;
    let record = rig.record("s1");
    assert!(record.pin_rejected, "{record:?}");
    assert_eq!(rig.values("s1").len(), 1);
    rig.restart().await;
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    assert_locked_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    assert!(rig.deletes() >= 1);
    let record = rig.record("s1");
    assert!(record.pin_rejected && record.remember_pin, "{record:?}");

    // The same from a record written by hand.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    companion::set_pin_rejected(&rig.state, "s1").unwrap();
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    assert_locked_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    let record = rig.record("s1");
    assert!(record.pin_rejected && record.remember_pin, "{record:?}");
}

/// A12 test 5.
#[tokio::test]
async fn an_owed_delete_waits_for_the_attempt_in_flight() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.deletes(), 0, "the delete waits for the attempt");
    rig.send(result(true, None)).await;
    rig.items_until("s1", 0).await;

    // Design A15: a `Connected` (a new session) ends the old session's attempt at once as
    // maybe typed: forgotten without waiting for the attempt limit (60 s here).
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(connected("s1")).await;
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
    assert_unconfirmed_notice(&rig, 1).await;
}

/// The devices directory read-only for the test's lifetime (restored on drop).
struct ReadOnly(PathBuf);

impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

/// A12 test 6.
#[tokio::test]
async fn record_write_failure_sends_no_pin() {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root ignores the directory mode");
        return;
    }
    let capture = common::capture::start();
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    let devices = rig.state.join("devices");
    assert!(devices.join(".lock").exists());
    std::fs::set_permissions(&devices, std::fs::Permissions::from_mode(0o500)).unwrap();
    let _restore = ReadOnly(devices);
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    assert_locked_notice(&rig, 1).await;
    assert_eq!(rig.values("s1").len(), 1);
    assert_eq!(rig.deletes(), 0);
    let text = capture.log.text();
    assert!(
        text.lines()
            .any(|l| l.contains("saved PIN: not used") && l.contains("record not written")),
        "{text}"
    );
}

/// Decision 15 / A11 test 1.
#[tokio::test]
async fn late_result_is_not_credited_to_a_typed_pin() {
    let limited = || SavedOpts {
        attempt_limit: Duration::from_millis(500),
        ..SavedOpts::with_items(item_2468())
    };
    // The saved attempt expires; the dialog's PIN is handed on; the first attempt's late ok.
    let capture = common::capture::start();
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1357"), limited()).await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    assert_unconfirmed_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(true, None)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.creates(), 0);
    assert!(rig.record("s1").pin_rejected);
    let text = capture.log.text();
    let line = text
        .lines()
        .find(|l| l.contains("unlock result for no attempt"))
        .unwrap_or_else(|| panic!("{text}"));
    // Fix round 1, item 9: the phone's serial and the reason, nothing else.
    let fields = line
        .split("unlock result for no attempt")
        .nth(1)
        .unwrap_or("");
    let mut names: Vec<&str> = regex::Regex::new(r"(\w+)=")
        .unwrap()
        .captures_iter(fields)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["reason", "serial"], "{line}");
    assert!(
        fields.contains("serial=s1") || fields.contains("serial=\"s1\""),
        "{line}"
    );
    drop(capture);

    // The helper still busy with the first attempt: "busy" answers the typed PIN, the late ok
    // is the orphan's.
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1357"), limited()).await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(false, Some("busy"))).await;
    rig.send(result(true, None)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.creates(), 0);

    // The typed attempt expired; a later saved attempt is not blamed for its late result.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            attempt_limit: Duration::from_millis(500),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    tokio::time::sleep(Duration::from_millis(800)).await;
    rig.fake().items = item_2468();
    rig.send(unlocked("s1")).await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    let shown = rig.notifies().len();
    rig.send(result(false, Some("wrong PIN"))).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rig.values("s1").len(), 1, "the late result forgot nothing");
    assert_eq!(rig.notifies().len(), shown, "no notice for it");
    rig.send(result(true, None)).await;
    rig.record_until("the pre-write cleared", "s1", |r| !r.pin_rejected)
        .await;
    assert_eq!(rig.values("s1").len(), 1);
}

/// A11 test 2.
#[tokio::test]
async fn orphan_marker_ends_with_the_session() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            attempt_limit: Duration::from_millis(500),
            ..SavedOpts::with_items(item_2468())
        },
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    assert_unconfirmed_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    rig.send(unlocked("s1")).await;
    rig.send(connected("s1")).await;
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 2).await;
    let id = rig.notify_id(2).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()]);
    rig.record_until("cleared by the save", "s1", |r| !r.pin_rejected)
        .await;
}

/// Decision 14 / A10.
#[tokio::test]
async fn remove_after_a_queued_save_leaves_no_item() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            fake: Some(FakeSecrets {
                delay: Some(Duration::from_millis(300)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(4),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    let alias = |calls: &[SecretCall]| {
        calls
            .iter()
            .filter(|c| matches!(c, SecretCall::ReadAlias(_)))
            .count()
    };
    let before = alias(&rig.secret_calls());
    rig.send(result(true, None)).await;
    let fake = rig.secrets.clone().unwrap();
    wait_for("the save's ReadAlias", Duration::from_secs(5), || {
        (alias(&fake.lock().unwrap().calls) > before).then_some(())
    })
    .await;
    // What Remove does: the record, the undo's own delete, then the run loop's Forget.
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.fake().items.clear();
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    wait_for("the save, then the delete", Duration::from_secs(10), || {
        let state = fake.lock().unwrap();
        let create = state
            .calls
            .iter()
            .position(|c| matches!(c, SecretCall::Create { .. }))?;
        let delete = state
            .calls
            .iter()
            .rposition(|c| matches!(c, SecretCall::Delete(_)))?;
        (create < delete && state.items.is_empty()).then_some(())
    })
    .await;
    assert!(!rig.record("s1").remember_pin);
}

#[tokio::test]
async fn no_result_within_attempt_limit_counts_as_unconfirmed() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts {
            attempt_limit: Duration::from_millis(500),
            ..SavedOpts::with_items(item_2468())
        },
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    assert_unconfirmed_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
}

#[tokio::test]
async fn forget_event_deletes_and_clears_rejected_when_off() {
    let rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    rig.items_until("s1", 0).await;
    rig.record_until("neither key", "s1", |r| !r.pin_rejected && !r.remember_pin)
        .await;
}

#[tokio::test]
async fn connected_tidies_a_rejected_item() {
    let rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    // Nothing owed: a connection touches no wallet.
    rig.send(connected("s1")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.secret_calls().is_empty(), "{:?}", rig.secret_calls());
    companion::set_pin_rejected(&rig.state, "s1").unwrap();
    rig.send(connected("s1")).await;
    rig.items_until("s1", 0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let record = rig.record("s1");
    assert!(record.pin_rejected && record.remember_pin, "{record:?}");
}

#[tokio::test]
async fn off_during_lookup_sends_nothing() {
    let mut rig = slow_rig().await;
    rig.send(locked("s1")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.view.send_modify(|v| v.phones[0].remember_pin = false);
    assert_locked_notice(&rig, 1).await;
    rig.assert_no_pin().await;
    assert!(!rig.record("s1").pin_rejected, "nothing was written");
}

#[tokio::test]
async fn stretch_ended_during_lookup_wipes_the_pin() {
    let mut rig = slow_rig().await;
    rig.send(locked("s1")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.send(unlocked("s1")).await;
    let fake = rig.secrets.clone().unwrap();
    wait_for("the lookup's end", Duration::from_secs(5), || {
        fake.lock()
            .unwrap()
            .calls
            .contains(&SecretCall::CloseSession)
            .then_some(())
    })
    .await;
    rig.assert_no_pin().await;
    assert!(rig.notifies().is_empty(), "{:?}", rig.calls());
    assert!(!rig.record("s1").pin_rejected);
}

/// The saved-PIN paths with a recognisable PIN: no log line, `Debug` of an event or a
/// `PinFor` carries it.
#[tokio::test]
async fn pin_never_logged_on_wallet_paths() {
    const PIN: &str = "86420975";
    let capture = common::capture::start();
    let mut seen = Vec::new();
    let item = || vec![FakeItem::lantern("s1", PIN.as_bytes())];
    let send = |seen: &mut Vec<String>, event: LockEvent| {
        seen.push(format!("{event:?}"));
        event
    };
    // Found, then the phone refuses it (forgotten).
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt(PIN),
        SavedOpts::with_items(item()),
    )
    .await;
    rig.send(send(&mut seen, locked("s1"))).await;
    let got = rig.next_pin_for().await;
    seen.push(format!("{got:?}"));
    assert!(got.pin == pin(PIN));
    drop(got);
    rig.send(send(&mut seen, result(false, Some("wrong PIN"))))
        .await;
    rig.items_until("s1", 0).await;
    // Typed and saved.
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let got = rig.next_pin_for().await;
    seen.push(format!("{got:?}"));
    drop(got);
    rig.send(send(&mut seen, result(true, None))).await;
    rig.items_until("s1", 1).await;
    // Forgotten on request.
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.send(send(
        &mut seen,
        LockEvent::Forget {
            serial: "s1".into(),
        },
    ))
    .await;
    rig.items_until("s1", 0).await;
    // A timeout.
    let rig = Rig::start_saved(
        remember_view(),
        echo_prompt(PIN),
        SavedOpts {
            fake: Some(FakeSecrets {
                items: item(),
                delay: Some(Duration::from_secs(2)),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    rig.send(send(&mut seen, locked("s1"))).await;
    rig.notify_id(1).await;
    // Expired after the hand-off.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt(PIN),
        SavedOpts {
            attempt_limit: Duration::from_millis(300),
            ..SavedOpts::with_items(item())
        },
    )
    .await;
    rig.send(send(&mut seen, locked("s1"))).await;
    let got = rig.next_pin_for().await;
    seen.push(format!("{got:?}"));
    drop(got);
    rig.items_until("s1", 0).await;
    let text = capture.log.without_timestamps();
    assert!(
        text.contains("saved PIN: handed to the session"),
        "captured"
    );
    assert!(text.contains("saved PIN: stored"), "captured");
    assert!(!text.contains(PIN), "the log carries the PIN");
    let seen = seen.join("\n");
    assert!(seen.contains("Pin(<redacted>)"), "{seen}");
    assert!(!seen.contains(PIN), "a Debug carries the PIN");
}

#[tokio::test]
async fn shutdown_with_a_hung_wallet_ends_promptly() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts {
            fake: Some(FakeSecrets {
                items: item_2468(),
                delay: Some(Duration::from_secs(30)),
                ..Default::default()
            }),
            call: Duration::from_secs(20),
            op: Duration::from_secs(25),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = std::time::Instant::now();
    rig.events.take();
    let task = std::mem::replace(&mut rig.task, tokio::spawn(async { Ok(()) }));
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .expect("run held by the wallet")
        .unwrap()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
}

// --- Amendment 1 (design A14): a save never drops an owed delete ------------------------------

/// A rig with the option on, no item, and the fake's replies delayed by 300 ms (limits 2 s /
/// 4 s): the typed PIN 1357 is handed on and the rig returns before its result.
async fn typed_slow_rig() -> Rig {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            fake: Some(FakeSecrets {
                delay: Some(Duration::from_millis(300)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(4),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig
}

/// What the run loop does when he unticks the row (or clicks Remove).
async fn untick(rig: &Rig) {
    rig.view.send_modify(|v| v.phones[0].remember_pin = false);
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
}

/// (a): the save already read the option as on when he unticks; the save stores the item, the
/// following delete fails. The record keeps `pin_rejected`, so a later connection deletes it.
#[tokio::test]
async fn save_after_untick_keeps_the_delete_owed() {
    let rig = typed_slow_rig().await;
    rig.fake().prompt_on_delete = true;
    let searches = |calls: &[SecretCall]| {
        calls
            .iter()
            .filter(|c| matches!(c, SecretCall::Search(_)))
            .count()
    };
    let before = searches(&rig.secret_calls());
    rig.send(result(true, None)).await;
    // The save's own search: it read the record (option on) and holds the queue.
    let fake = rig.secrets.clone().unwrap();
    wait_for("the save's search", Duration::from_secs(5), || {
        (searches(&fake.lock().unwrap().calls) > before).then_some(())
    })
    .await;
    untick(&rig).await;
    // The save creates the item, then the Forget's delete fails (a prompt).
    wait_for(
        "the failed delete after the save",
        Duration::from_secs(10),
        || {
            let state = fake.lock().unwrap();
            let create = state
                .calls
                .iter()
                .position(|c| matches!(c, SecretCall::Create { .. }))?;
            let delete = state
                .calls
                .iter()
                .rposition(|c| matches!(c, SecretCall::Delete(_)))?;
            (create < delete).then_some(())
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(
        rig.values("s1").len(),
        1,
        "the delete failed: the item is there"
    );
    let record = rig.record("s1");
    assert!(
        record.pin_rejected && !record.remember_pin,
        "the delete is still owed: {record:?}"
    );
    // The wallet works again; the next connection pays the owed delete.
    rig.fake().prompt_on_delete = false;
    rig.send(connected("s1")).await;
    wait_for("the item deleted", Duration::from_secs(10), || {
        fake.lock().unwrap().items.is_empty().then_some(())
    })
    .await;
}

/// (b): the save waits on the phone's wallet queue (a Forget runs there) while he unticks:
/// it reads the record again once it holds the queue and stores nothing.
#[tokio::test]
async fn save_queued_before_untick_stores_nothing() {
    let capture = common::capture::start();
    let rig = typed_slow_rig().await;
    // Something ahead of the save on the queue (a forget takes ~1.2 s with the fake's delay).
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    rig.send(result(true, None)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    untick(&rig).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(rig.creates(), 0, "{:?}", rig.secret_calls());
    assert!(rig.values("s1").is_empty());
    let text = capture.log.text();
    assert!(
        text.lines()
            .any(|l| l.contains("saved PIN: not stored (option off)")),
        "{text}"
    );
}

// --- Fix round 1 (design A15): a result is only credited to the attempt it answers ------------

/// A PIN dialog that answers 1357 the first time and 2468 every time after.
fn sequence_prompt() -> Prompt {
    let count = common::scratch("sequence").join("count");
    Prompt {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "n=$(cat '{0}' 2>/dev/null || echo 0); n=$((n+1)); echo $n > '{0}'; \
                 if [ $n = 1 ]; then echo 1357; else echo 2468; fi",
                count.display()
            ),
        ],
    }
}

/// A new session of `serial`, numbered as the hub numbers them (from 1, never reused).
fn connected(serial: &str) -> LockEvent {
    static SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LockEvent::Connected {
        serial: serial.into(),
        session: SESSIONS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1,
    }
}

/// (c): a cable blip mid-attempt. The new session ends the old session's attempts at once.
#[tokio::test]
async fn connected_ends_the_old_sessions_attempt() {
    // A saved-PIN attempt in flight at `Connected`.
    let capture = common::capture::start();
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    rig.send(unlocked("s1")).await;
    rig.send(connected("s1")).await;
    // Forgotten as maybe typed: on record, then deleted.
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 1).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    // The dialog opens without waiting for the old attempt's 60 s limit.
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()]);
    rig.record_until("cleared by the save", "s1", |r| !r.pin_rejected)
        .await;
    let text = capture.log.text();
    assert!(!text.contains("unlock result for no attempt"), "{text}");
    drop(capture);

    // A typed PIN awaiting its result at `Connected`: dropped unsaved; a later result is the
    // new session's and saves nothing of the old one.
    let mut rig =
        Rig::start_saved(remember_view(), echo_prompt("1357"), SavedOpts::default()).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(unlocked("s1")).await;
    rig.send(connected("s1")).await;
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 2).await;
    rig.send(result(true, None)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.creates(), 0, "{:?}", rig.secret_calls());
    assert!(rig.values("s1").is_empty());
}

/// (d): the marker swallows a result while a typed PIN is pending: that PIN is dropped, so its
/// expiry can't arm the marker again.
#[tokio::test]
async fn swallowed_result_drops_the_pending_typed_pin() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            attempt_limit: Duration::from_millis(500),
            ..SavedOpts::with_items(item_2468())
        },
    )
    .await;
    rig.send(locked("s1")).await;
    rig.next_saved_pin().await;
    // The saved attempt expires: the marker is set.
    assert_unconfirmed_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    // The old attempt's late result: swallowed.
    rig.send(result(false, Some("wrong PIN"))).await;
    // Past the typed PIN's own limit.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let shown = rig.notifies().len();
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(false, Some("wrong PIN"))).await;
    let (summary, _, _) = rig.notice(shown + 1).await;
    assert_eq!(summary, "That PIN didn't unlock Test Phone");
    let id = rig.notify_id(shown + 1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()]);
}

/// (e): one attempt in flight per phone, typed ones included.
#[tokio::test]
async fn click_during_a_typed_attempt_waits() {
    // A's clean ok saves A's digits; the clicks during it open nothing.
    let mut rig = Rig::start_saved(remember_view(), sequence_prompt(), SavedOpts::default()).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.click(id, "unlock").await;
    rig.request.ask("s1".into());
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()], "A's digits");
    rig.assert_no_pin().await;

    // The waiting dialog opens once A's result is handled; B's ok saves B's digits.
    let mut rig = Rig::start_saved(remember_view(), sequence_prompt(), SavedOpts::default()).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.request.ask("s1".into());
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    assert_eq!(rig.next_pin().await, pin("2468"), "the waiting dialog");
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"2468".to_vec()], "B's digits");

    // NotSent for A leaves nothing a later PIN inherits.
    let mut rig = Rig::start_saved(remember_view(), sequence_prompt(), SavedOpts::default()).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    // A's stamp: no `Connected` seen (0); its hand-off: the last.
    rig.send(not_sent("s1", 0, rig.handoff)).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("2468"));
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"2468".to_vec()]);
    assert_eq!(rig.creates(), 1);
}

/// Fix round 1, item 11 (design A3): an owed delete is retried at a stretch start too, with
/// the option off; a record with neither key never touches the wallet.
#[tokio::test]
async fn owed_delete_is_retried_at_a_stretch_start_with_the_option_off() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    rig.fake().prompt_on_delete = true;
    untick(&rig).await;
    let fake = rig.secrets.clone().unwrap();
    wait_for("the failed delete", Duration::from_secs(5), || {
        fake.lock()
            .unwrap()
            .calls
            .iter()
            .any(|c| matches!(c, SecretCall::Delete(_)))
            .then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rig.values("s1").len(), 1);
    let record = rig.record("s1");
    assert!(record.pin_rejected && !record.remember_pin, "{record:?}");
    // The wallet works again; a lock, with no `Connected` in between.
    rig.fake().prompt_on_delete = false;
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 1).await;
    rig.items_until("s1", 0).await;
    rig.record_until("nothing owed", "s1", |r| !r.pin_rejected)
        .await;
    rig.assert_no_pin().await;
    // Neither key now: the next stretch touches no wallet.
    rig.send(unlocked("s1")).await;
    let calls = rig.secret_calls().len();
    rig.send(locked("s1")).await;
    assert_locked_notice(&rig, 2).await;
    rig.assert_no_pin().await;
    assert_eq!(rig.secret_calls().len(), calls, "{:?}", rig.secret_calls());
}

// --- Fix round 2 (design A16): a PIN reaches only the session it was asked for ----------------

/// Item 2: the lookup's result is handled before a blip's `Unlocked` and `Connected` (still
/// queued): the saved PIN goes on stamped with the old session; then the queue drains, rule (c)
/// ends the attempt as maybe typed, and the hub's `NotSent` for that PIN changes nothing.
#[tokio::test]
async fn a_lookup_finished_across_a_blip_types_nothing() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    let first = connected("s1");
    let LockEvent::Connected { session: old, .. } = first else {
        unreachable!()
    };
    rig.send(first).await;
    rig.send(locked("s1")).await;
    let handed = rig.next_pin_for().await;
    assert!(handed.saved);
    assert_eq!(
        handed.session, old,
        "stamped with the session its stretch began in"
    );
    // The blip, queued behind the lookup: the old session ends, a new one comes up.
    rig.send(unlocked("s1")).await;
    rig.send(connected("s1")).await;
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected, "forgotten as maybe typed");
    // `Connected` also runs the owed delete (a second forget). Its last recorded call is its
    // search (nothing is left to delete): wait for that third search (the lookup's, the
    // maybe-typed forget's, the owed delete's), not for a quiet gap that load can stretch.
    let searches = |rig: &Rig| {
        rig.secret_calls()
            .iter()
            .filter(|c| matches!(c, SecretCall::Search(_)))
            .count()
    };
    let fake = rig.secrets.clone().unwrap();
    wait_for("the owed delete's search", Duration::from_secs(10), || {
        let n = fake
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| matches!(c, SecretCall::Search(_)))
            .count();
        (n >= 3).then_some(())
    })
    .await;
    assert_eq!(searches(&rig), 3, "{:?}", rig.secret_calls());
    let calls = rig.secret_calls().len();
    // The hub didn't send it (the live session is the new one): its stamp is the old one.
    rig.send(not_sent("s1", old, handed.handoff)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rig.record("s1").pin_rejected, "NotSent clears nothing");
    assert_eq!(rig.secret_calls().len(), calls, "{:?}", rig.secret_calls());
}

/// Item 3: a `NotSent` and a `Result` for a phone with no attempt in flight leave the record
/// and the wallet as they were.
#[tokio::test]
async fn not_sent_for_no_attempt_changes_nothing() {
    let rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    companion::set_pin_rejected(&rig.state, "s1").unwrap();
    let before = rig.record("s1");
    for event in [
        not_sent("s1", 0, 1),
        result(true, None),
        result(false, Some("wrong PIN")),
        result(false, Some("lock screen not reached")),
        not_sent("s1", 0, 0),
    ] {
        rig.send(event).await;
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(rig.record("s1"), before);
    assert!(rig.secret_calls().is_empty(), "{:?}", rig.secret_calls());
    assert_eq!(rig.values("s1").len(), 1);
}

// --- Fix round 3 (design A17): a "not sent" names the PIN it refused ---------------------------

/// The stamp of a `connected` event.
fn stamp(event: &LockEvent) -> u64 {
    match event {
        LockEvent::Connected { session, .. } => *session,
        _ => unreachable!("a Connected"),
    }
}

/// Item 1 (B-R2-1): the hub refuses an old session's PIN (stamp N) while the new session's
/// saved attempt (N+1) is being typed. That `NotSent` leaves the attempt alone: its "wrong PIN"
/// then forgets the saved PIN, and the next stretch sends nothing.
#[tokio::test]
async fn a_refusal_of_an_old_sessions_pin_leaves_the_new_attempt_alone() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts::with_items(item_2468()),
    )
    .await;
    let (first, second) = (connected("s1"), connected("s1"));
    let (old, new) = (stamp(&first), stamp(&second));
    rig.send(first).await;
    rig.send(second).await;
    rig.send(locked("s1")).await;
    let handed = rig.next_pin_for().await;
    assert!(handed.saved);
    assert_eq!(handed.session, new);
    rig.send(not_sent("s1", old, 0)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.record("s1").pin_rejected,
        "the stale NotSent cleared the pre-write"
    );
    rig.send(result(false, Some("wrong PIN"))).await;
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
    rig.send(unlocked("s1")).await;
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
}

/// Item 2 (B-R2-1): a typed PIN stamped N+1 awaits its result when a `NotSent` stamped N
/// arrives: it stays tracked (a click still waits, rule (e)) and its good result saves it.
#[tokio::test]
async fn a_refusal_of_an_old_sessions_pin_keeps_the_typed_pin_tracked() {
    let mut rig = Rig::start_saved(remember_view(), sequence_prompt(), SavedOpts::default()).await;
    let (first, second) = (connected("s1"), connected("s1"));
    let (old, new) = (stamp(&first), stamp(&second));
    rig.send(first).await;
    rig.send(second).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let handed = rig.next_pin_for().await;
    assert!(!handed.saved);
    assert_eq!(handed.session, new);
    assert_eq!(handed.pin, pin("1357"));
    rig.send(not_sent("s1", old, 0)).await;
    rig.click(id, "unlock").await;
    rig.request.ask("s1".into());
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"1357".to_vec()]);
    rig.assert_no_pin().await;
}

// --- Final review (design A18): every hand-off has its own number --------------------------

/// Item 1 (SEAMS-1): a typed PIN T of session s expires; in the next stretch of the same
/// session the saved PIN P is handed on (same stamp s). T's late "not sent" (hand-off of T)
/// leaves P's attempt in flight: `pin_rejected` stays set, P's "wrong PIN" deletes the item,
/// and the next stretch hands on nothing.
#[tokio::test]
async fn a_late_not_sent_of_an_earlier_typed_pin_leaves_the_saved_attempt_alone() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            attempt_limit: Duration::from_millis(500),
            ..Default::default()
        },
    )
    .await;
    let c = connected("s1");
    let s = stamp(&c);
    rig.send(c).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let typed = rig.next_pin_for().await; // the run loop took T ...
    assert!(!typed.saved);
    assert_eq!(typed.session, s);
    tokio::time::sleep(Duration::from_millis(800)).await; // ... T expires
    rig.send(result(true, None)).await; // a late result: swallowed, the stretch ends
    rig.fake().items = item_2468();
    rig.send(locked("s1")).await;
    let p = rig.next_pin_for().await;
    assert!(p.saved);
    assert_eq!(p.session, s, "same stamp as T");
    assert_ne!(p.handoff, typed.handoff, "a hand-off number of its own");
    rig.record_until("pre-write", "s1", |r| r.pin_rejected)
        .await;
    rig.send(not_sent("s1", s, typed.handoff)).await; // T's refusal arrives now
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        rig.record("s1").pin_rejected,
        "T's NotSent cleared P's pre-write"
    );
    rig.send(result(false, Some("wrong PIN"))).await; // P was typed: wrong
    rig.items_until("s1", 0).await;
    assert!(rig.record("s1").pin_rejected);
    rig.send(unlocked("s1")).await;
    rig.send(locked("s1")).await;
    rig.assert_no_pin_within(Duration::from_secs(1)).await;
}

/// Item 2 (B-R3-1, typed variant): a typed PIN T1 of session s expires; in the next stretch
/// of the same session a typed T2 (same stamp) awaits its result when T1's late "not sent"
/// arrives: T2 stays tracked (a click meanwhile still waits, rule (e)) and its good result
/// saves it.
#[tokio::test]
async fn a_late_not_sent_of_an_earlier_hand_off_keeps_the_typed_pin_tracked() {
    let mut rig = Rig::start_saved(
        remember_view(),
        sequence_prompt(),
        SavedOpts {
            // Long enough that T2 is still in flight through the checks below.
            attempt_limit: Duration::from_millis(2000),
            ..Default::default()
        },
    )
    .await;
    let c = connected("s1");
    let s = stamp(&c);
    rig.send(c).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let first = rig.next_pin_for().await;
    assert_eq!(first.pin, pin("1357"));
    tokio::time::sleep(Duration::from_millis(2300)).await; // T1 expires
    rig.send(result(true, None)).await; // its late result: swallowed, the stretch ends
    rig.send(locked("s1")).await;
    let id = rig.notify_id(2).await;
    rig.click(id, "unlock").await;
    let second = rig.next_pin_for().await;
    assert!(!second.saved);
    assert_eq!(second.session, s, "same stamp as T1");
    assert_eq!(second.pin, pin("2468"));
    rig.send(not_sent("s1", s, first.handoff)).await; // T1's refusal arrives now
    rig.click(id, "unlock").await;
    rig.request.ask("s1".into());
    rig.assert_no_pin_within(Duration::from_millis(600)).await;
    rig.send(result(true, None)).await;
    rig.items_until("s1", 1).await;
    assert!(rig.values("s1") == [b"2468".to_vec()]);
    rig.assert_no_pin().await;
}

// --- Final review (n): a PIN waits briefly for the run loop's one slot ---------------------

fn items_two() -> Vec<FakeItem> {
    vec![
        FakeItem::lantern("s1", b"2468"),
        FakeItem::lantern("s2", b"1357"),
    ]
}

/// Item 4 (SEAMS-2): two phones with items lock together; the run loop takes nothing for
/// 500 ms: both saved PINs are handed on and neither phone shows the notice.
#[tokio::test]
async fn two_phones_locking_together_both_get_their_saved_pin() {
    let mut rig = Rig::start_saved(
        remember_two(),
        echo_prompt("1234"),
        SavedOpts::with_items(items_two()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.send(locked("s2")).await;
    tokio::time::sleep(Duration::from_millis(500)).await; // the run loop is busy
    let first = rig.next_pin_for().await;
    let second = rig.next_pin_for().await;
    assert!(first.saved && second.saved);
    let mut serials = [first.serial.clone(), second.serial.clone()];
    serials.sort();
    assert_eq!(serials, ["s1".to_owned(), "s2".to_owned()]);
    assert_eq!(
        if first.serial == "s1" {
            &second.pin
        } else {
            &first.pin
        },
        &pin("1357")
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.notifies().is_empty(), "{:?}", rig.notifies());
    assert!(rig.record("s1").pin_rejected && rig.record("s2").pin_rejected);
}

/// Item 4, twin: the run loop takes nothing for longer than the wait: the second phone takes
/// the busy path (its pre-write lifted, the notice shown); the first keeps its attempt.
#[tokio::test]
async fn a_second_saved_pin_past_the_wait_takes_the_busy_path() {
    let mut rig = Rig::start_saved(
        remember_two(),
        echo_prompt("1234"),
        SavedOpts::with_items(items_two()),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.send(locked("s2")).await;
    // Both lookups end and the second waits past HANDOFF_WAIT with the slot still full: its
    // notice (the busy path; a saved PIN shows none) is the sign, waited for rather than a
    // fixed time.
    wait_for(
        "the busy phone's notice",
        unlock::HANDOFF_WAIT + Duration::from_secs(10),
        || (!rig.notifies().is_empty()).then_some(()),
    )
    .await;
    let first = rig.next_pin_for().await;
    assert!(first.saved);
    rig.assert_no_pin_within(Duration::from_millis(500)).await;
    let (other, name) = if first.serial == "s1" {
        ("s2", "Other")
    } else {
        ("s1", "Test Phone")
    };
    let (summary, ..) = rig.notice(1).await;
    assert_eq!(summary, format!("Unlock your {name}"));
    rig.record_until("the busy phone's pre-write lifted", other, |r| {
        !r.pin_rejected && r.remember_pin
    })
    .await;
    assert!(rig.record(&first.serial).pin_rejected, "the first's stays");
}

/// Item 4, typed: a dialog's PIN that finds the slot full (another phone's saved PIN not yet
/// taken) for 500 ms is handed on, not dropped.
#[tokio::test]
async fn a_typed_pin_waits_for_the_slot() {
    let mut rig = Rig::start_saved(
        remember_two(),
        echo_prompt("2580"),
        SavedOpts::with_items(vec![FakeItem::lantern("s1", b"2468")]),
    )
    .await;
    rig.send(locked("s1")).await;
    rig.record_until("s1's pre-write", "s1", |r| r.pin_rejected)
        .await;
    rig.send(locked("s2")).await; // no item: the notice
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    tokio::time::sleep(Duration::from_millis(500)).await; // the slot holds s1's PIN
    let first = rig.next_pin_for().await;
    assert!(first.saved);
    assert_eq!(first.serial, "s1");
    let typed = rig.next_pin_for().await;
    assert!(!typed.saved);
    assert_eq!(typed.serial, "s2");
    assert_eq!(typed.pin, pin("2580"));
}

// --- Final review (o) / A19: a forget that was asked for is owed until confirmed ------------

/// Item 5 (SEAMS-3): Remove (lanternd's undo) deletes and clears `pin_rejected` while a typed
/// save is queued; the save stores after it; the follow-up Forget meets a closed wallet: the
/// forget is still owed (`pin_rejected` set), and the next `Connected` with the wallet open
/// deletes the item and, the option being off, clears the key.
#[tokio::test]
async fn a_forget_that_meets_a_closed_wallet_stays_owed() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            fake: Some(FakeSecrets {
                delay: Some(Duration::from_millis(300)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(4),
            ..Default::default()
        },
    )
    .await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    let alias = |calls: &[SecretCall]| {
        calls
            .iter()
            .filter(|c| matches!(c, SecretCall::ReadAlias(_)))
            .count()
    };
    let before = alias(&rig.secret_calls());
    rig.send(result(true, None)).await;
    let fake = rig.secrets.clone().unwrap();
    wait_for("the save's ReadAlias", Duration::from_secs(5), || {
        (alias(&fake.lock().unwrap().calls) > before).then_some(())
    })
    .await;
    // undo.rs forget_saved_pin, as lanternd runs it for the tray's Remove:
    companion::forget_pin_record(&rig.state, "s1").unwrap();
    rig.fake().items.clear();
    companion::clear_pin_rejected(&rig.state, "s1", true).unwrap();
    rig.items_until("s1", 1).await; // the queued save lands after the undo's delete
    rig.fake().collection_locked = true; // the wallet closes
    rig.send(LockEvent::Forget {
        serial: "s1".into(),
    })
    .await;
    rig.record_until("the forget owed", "s1", |r| {
        r.pin_rejected && !r.remember_pin
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await; // the forget meets the closed wallet
    assert_eq!(rig.values("s1").len(), 1, "the item is still there");
    assert!(rig.record("s1").pin_rejected, "and still owed");
    rig.fake().collection_locked = false; // the wallet opens
    rig.send(connected("s1")).await;
    rig.items_until("s1", 0).await;
    rig.record_until("cleared once confirmed", "s1", |r| {
        !r.pin_rejected && !r.remember_pin
    })
    .await;
}

// --- Plan 8b, Task 3: `unlock_phone` asks the prompt, which answers how its attempt ended ------

impl Rig {
    /// The hub's `AgentAsk` for phone `serial`, request `n`.
    async fn ask(&self, serial: &str, n: u64) {
        self.send(LockEvent::AgentAsk {
            serial: serial.into(),
            ask: n,
        })
        .await;
    }

    /// The prompt's next answer to an ask (within 5 s).
    async fn next_answer(&mut self) -> AgentUnlock {
        tokio::time::timeout(Duration::from_secs(5), self.answers.recv())
            .await
            .expect("no answer to the ask within 5 s")
            .expect("the answers channel closed")
    }

    /// No answer to any ask within `within`.
    async fn assert_no_answer_within(&mut self, within: Duration) {
        if let Ok(answer) = tokio::time::timeout(within, self.answers.recv()).await {
            panic!("unexpected answer: {answer:?}");
        }
    }
}

fn answer(ask: u64, outcome: UnlockOutcome, detail: Option<&'static str>) -> AgentUnlock {
    AgentUnlock {
        ask,
        outcome,
        detail,
    }
}

fn waiting(ask: u64, detail: &'static str) -> AgentUnlock {
    answer(ask, UnlockOutcome::Waiting, Some(detail))
}

fn unlocked_answer(ask: u64) -> AgentUnlock {
    answer(ask, UnlockOutcome::Unlocked, None)
}

/// The helper's `locked{reason:"agent"}` for `s1` (the fresh read opened the stretch).
fn agent_locked() -> LockEvent {
    LockEvent::Locked {
        serial: "s1".into(),
        reason: LockReason::Agent,
    }
}

/// A saved-PIN rig (`s1` = 2468) whose attempt is in flight: the PIN was handed on.
async fn saved_attempt_rig(opts: SavedOpts) -> Rig {
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1357"), opts).await;
    rig.send(agent_locked()).await;
    assert_eq!(rig.next_saved_pin().await, pin("2468"));
    rig
}

/// A rig whose typed PIN (1357) for `s1` is in flight: he clicked the notice and the dialog's
/// PIN was handed on.
async fn typed_attempt_rig(opts: SavedOpts) -> Rig {
    let mut rig = Rig::start_saved(remember_view(), echo_prompt("1357"), opts).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig
}

/// Each `Notify` as (id, replaces).
fn notify_ids(rig: &Rig) -> Vec<(u32, u32)> {
    rig.notifies()
        .into_iter()
        .map(|c| match c {
            Call::Notify { id, replaces, .. } => (id, replaces),
            _ => unreachable!(),
        })
        .collect()
}

#[tokio::test]
async fn ask_without_a_stretch_is_unlocked() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.ask("s1", 1).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(1));
    // After a stretch that ended, too.
    rig.send(locked("s1")).await;
    rig.notify_id(1).await;
    rig.send(unlocked("s1")).await;
    rig.ask("s1", 2).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(2));
    rig.assert_no_pin().await;
}

#[tokio::test]
async fn ask_with_no_saved_pin_shows_the_notice_and_waits_for_him() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(agent_locked()).await;
    assert_locked_notice(&rig, 1).await;
    let first = rig.notify_id(1).await;
    rig.ask("s1", 4).await;
    assert_eq!(
        rig.next_answer().await,
        waiting(4, unlock_detail::NO_SAVED_PIN)
    );
    // Its notice is on screen: left as it is (G4, fix round 1).
    assert_eq!(notify_ids(&rig), [(first, 0)]);
    rig.assert_no_pin().await;
    // No notice of it on screen (no notification server): the ask tries to show it and is
    // answered all the same.
    let mut rig = Rig::start(false, echo_prompt("1234")).await;
    rig.send(agent_locked()).await;
    rig.ask("s1", 5).await;
    assert_eq!(
        rig.next_answer().await,
        waiting(5, unlock_detail::NO_SAVED_PIN)
    );
    rig.assert_no_pin().await;
}

#[tokio::test]
async fn ask_during_the_saved_attempt_gets_its_result() {
    let cases = [
        (result(true, None), unlocked_answer(5)),
        (result(false, Some("wrong PIN")), waiting(5, "wrong PIN")),
        (
            result(false, Some("zq7-agent-secret-5813")),
            waiting(5, "unlock failed"),
        ),
    ];
    for (event, want) in cases {
        let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
        rig.ask("s1", 5).await;
        rig.assert_no_answer_within(Duration::from_millis(300))
            .await;
        rig.send(event).await;
        assert_eq!(rig.next_answer().await, want);
    }
}

#[tokio::test]
async fn saved_pin_already_tried() {
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 5).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    assert_eq!(rig.next_answer().await, waiting(5, "wrong PIN"));
    // The stretch's one automatic attempt is used: a second ask is answered at once.
    rig.ask("s1", 6).await;
    let got = tokio::time::timeout(Duration::from_secs(1), rig.answers.recv())
        .await
        .expect("not answered at once")
        .unwrap();
    assert_eq!(got, waiting(6, unlock_detail::SAVED_PIN_TRIED));
    rig.assert_no_pin_within(Duration::from_millis(500)).await;
}

#[tokio::test]
async fn agent_ask_never_starts_a_lookup() {
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1234"),
        SavedOpts {
            fake: Some(FakeSecrets {
                items: item_2468(),
                collection_locked: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    rig.send(agent_locked()).await;
    // The lookup ended "not used" (the wallet is locked): the notice.
    assert_locked_notice(&rig, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let calls = rig.secret_calls();
    assert!(!calls.is_empty(), "the stretch's own lookup ran");
    for n in 1..=3 {
        rig.ask("s1", n).await;
        assert_eq!(
            rig.next_answer().await,
            waiting(n, unlock_detail::NO_SAVED_PIN)
        );
    }
    rig.assert_no_pin().await;
    assert_eq!(rig.secret_calls(), calls, "an ask reached the wallet");
    no_unlock_no_prompt(&rig);
}

#[tokio::test]
async fn waiting_ask_is_answered_when_he_unlocks() {
    // He typed the PIN in the dialog; the helper's poll then reads the phone unlocked.
    let mut rig = typed_attempt_rig(SavedOpts::default()).await;
    rig.ask("s1", 3).await;
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
    rig.send(unlocked("s1")).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(3));
    // A saved attempt in flight, and he unlocks the phone by hand.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 8).await;
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
    rig.send(unlocked("s1")).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(8));
}

#[tokio::test]
async fn asks_are_answered_on_every_attempt_end() {
    // Not sent: the saved PIN, then a typed one.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 1).await;
    rig.send(not_sent("s1", 0, rig.handoff)).await;
    assert_eq!(rig.next_answer().await, waiting(1, "unlock failed"));
    let mut rig = typed_attempt_rig(SavedOpts::default()).await;
    rig.ask("s1", 2).await;
    rig.send(not_sent("s1", 0, rig.handoff)).await;
    assert_eq!(rig.next_answer().await, waiting(2, "unlock failed"));

    // Expiry (a small attempt limit): the saved PIN, then a typed one.
    let short = || SavedOpts {
        attempt_limit: Duration::from_millis(300),
        ..SavedOpts::with_items(item_2468())
    };
    let mut rig = saved_attempt_rig(short()).await;
    rig.ask("s1", 3).await;
    assert_eq!(rig.next_answer().await, waiting(3, "unlock not confirmed"));
    let mut rig = typed_attempt_rig(SavedOpts {
        attempt_limit: Duration::from_millis(300),
        ..Default::default()
    })
    .await;
    rig.ask("s1", 4).await;
    assert_eq!(rig.next_answer().await, waiting(4, "unlock not confirmed"));

    // A new session: the saved PIN, then a typed one.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 5).await;
    rig.send(connected("s1")).await;
    assert_eq!(rig.next_answer().await, waiting(5, "unlock not confirmed"));
    let mut rig = typed_attempt_rig(SavedOpts::default()).await;
    rig.ask("s1", 6).await;
    rig.send(connected("s1")).await;
    assert_eq!(rig.next_answer().await, waiting(6, "unlock not confirmed"));

    // The lookup "not used" (the wallet locked), asked while it runs.
    let mut rig = Rig::start_saved(
        remember_view(),
        echo_prompt("1357"),
        SavedOpts {
            fake: Some(FakeSecrets {
                items: item_2468(),
                collection_locked: true,
                delay: Some(Duration::from_millis(600)),
                ..Default::default()
            }),
            call: Duration::from_secs(2),
            op: Duration::from_secs(4),
            ..Default::default()
        },
    )
    .await;
    rig.send(agent_locked()).await;
    rig.ask("s1", 7).await;
    // Held for the lookup (each wallet call takes 600 ms here), not answered at once.
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
    assert_eq!(
        rig.next_answer().await,
        waiting(7, unlock_detail::NO_SAVED_PIN)
    );
    assert_locked_notice(&rig, 1).await;

    // A typed PIN's own result.
    let mut rig = typed_attempt_rig(SavedOpts::default()).await;
    rig.ask("s1", 8).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    assert_eq!(rig.next_answer().await, waiting(8, "wrong PIN"));

    // A late result swallowed by the marker drops the typed PIN in flight: its asks are
    // answered "unlock not confirmed", never the expired attempt's own reason.
    let mut rig = saved_attempt_rig(SavedOpts {
        attempt_limit: Duration::from_millis(500),
        ..SavedOpts::with_items(item_2468())
    })
    .await;
    assert_unconfirmed_notice(&rig, 1).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    assert_eq!(rig.next_pin().await, pin("1357"));
    rig.ask("s1", 9).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    assert_eq!(rig.next_answer().await, waiting(9, "unlock not confirmed"));
}

#[tokio::test]
async fn two_asks_get_their_own_numbers() {
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 7).await;
    rig.ask("s1", 9).await;
    rig.send(result(false, Some("lock screen not reached")))
        .await;
    let mut got = vec![rig.next_answer().await, rig.next_answer().await];
    got.sort_by_key(|a| a.ask);
    assert_eq!(
        got,
        [
            waiting(7, "lock screen not reached"),
            waiting(9, "lock screen not reached")
        ]
    );
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
}

#[tokio::test]
async fn ask_for_another_phone_is_independent() {
    let mut rig = Rig::start_view(two_view(), echo_prompt("1234")).await;
    rig.send(locked("a")).await;
    let id = rig.notify_id(1).await;
    rig.click(id, "unlock").await;
    let (serial, _) = rig.next_tagged_pin().await;
    assert_eq!(serial, "a");
    rig.ask("a", 1).await;
    rig.ask("b", 2).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(2));
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
    rig.send(LockEvent::Result {
        serial: "a".into(),
        ok: true,
        reason: None,
    })
    .await;
    assert_eq!(rig.next_answer().await, unlocked_answer(1));
}

#[tokio::test]
async fn repeated_asks_send_no_unlock() {
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(agent_locked()).await;
    let first = rig.notify_id(1).await;
    for n in 1..=20 {
        rig.ask("s1", n).await;
    }
    for n in 1..=20 {
        assert_eq!(
            rig.next_answer().await,
            waiting(n, unlock_detail::NO_SAVED_PIN)
        );
    }
    rig.assert_no_pin().await;
    // One notice, never stacked or re-raised by the asks (G4, fix round 1).
    let ids = notify_ids(&rig);
    assert_eq!(ids, [(first, 0)], "{ids:?}");
    assert!(!rig.calls().contains(&Call::Close(first)));
}

/// A saved-PIN attempt with asks waiting, answered and repeated: no captured line and no
/// `Debug` of an `AgentUnlock` or an `AgentAsk` carries the PIN (2468).
#[tokio::test]
async fn agent_unlock_paths_log_no_pin() {
    let capture = common::capture::start();
    let mut seen = Vec::new();
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    for n in [1, 2] {
        let ask = LockEvent::AgentAsk {
            serial: "s1".into(),
            ask: n,
        };
        seen.push(format!("{ask:?}"));
        rig.send(ask).await;
    }
    rig.send(result(false, Some("wrong PIN"))).await;
    for _ in 0..2 {
        let got = rig.next_answer().await;
        seen.push(format!("{got:?}"));
    }
    rig.ask("s1", 3).await;
    let got = rig.next_answer().await;
    assert_eq!(got, waiting(3, unlock_detail::SAVED_PIN_TRIED));
    seen.push(format!("{got:?}"));
    rig.items_until("s1", 0).await;
    let text = capture.log.without_timestamps();
    assert!(
        text.contains("saved PIN: handed to the session"),
        "captured"
    );
    assert!(!text.contains("2468"), "the log carries the PIN");
    let seen = seen.join("\n");
    assert!(
        seen.contains("AgentAsk") && seen.contains("Waiting"),
        "{seen}"
    );
    assert!(!seen.contains("2468"), "a Debug carries the PIN");
}

/// Task 2's review: a stale `locked` read racing the helper's poll reaches the prompt as an ask
/// just after the `Unlocked`; when the helper reopened its stretch for it (`locked{agent}`),
/// that stretch ends at its next poll. The ask never hangs: answered `unlocked` when no
/// stretch is open; with the reopened stretch, answered at once from it (no saved PIN: the
/// notice, `waiting`, closed at the next `Unlocked`), or, while its saved attempt is in flight,
/// `unlocked` at that `Unlocked`.
#[tokio::test]
async fn stale_locked_read_after_the_unlock() {
    // Not reopened: no stretch, `unlocked` at once.
    let mut rig = Rig::start(true, echo_prompt("1234")).await;
    rig.send(locked("s1")).await;
    let id = rig.notify_id(1).await;
    rig.send(unlocked("s1")).await;
    rig.ask("s1", 1).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(1));
    assert!(rig.calls().contains(&Call::Close(id)));

    // Reopened, no saved PIN: answered at once; the next poll closes the notice; a retry
    // reads the stretch ended.
    rig.send(agent_locked()).await;
    rig.ask("s1", 2).await;
    assert_eq!(
        rig.next_answer().await,
        waiting(2, unlock_detail::NO_SAVED_PIN)
    );
    let id = rig.notify_id(2).await;
    rig.send(unlocked("s1")).await;
    wait_for("the notice closed", Duration::from_secs(5), || {
        rig.calls().contains(&Call::Close(id)).then_some(())
    })
    .await;
    rig.ask("s1", 3).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(3));

    // Reopened with a saved PIN: the ask waits for the attempt and is answered `unlocked` at
    // the next poll's `Unlocked`, not at the limit.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 4).await;
    rig.send(unlocked("s1")).await;
    let got = tokio::time::timeout(Duration::from_secs(1), rig.answers.recv())
        .await
        .expect("the ask waited past the stretch's end")
        .unwrap();
    assert_eq!(got, unlocked_answer(4));
}

/// G3 (fix round 1): an attempt still in flight from an earlier stretch is not this stretch's:
/// its result never answers an ask made in the newer stretch. That stretch made no automatic
/// attempt of its own because the old one was still running (its saved PIN could not be
/// tried): its asks get the fixed detail `busy`, never the old attempt's reason and never `no
/// saved PIN`; the old attempt's `ok` still ends the stretch (`unlocked`).
#[tokio::test]
async fn late_result_of_an_old_stretch_is_not_given_to_a_new_stretch_ask() {
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.ask("s1", 1).await;
    rig.send(unlocked("s1")).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(1));
    // A new stretch while the old saved attempt is still in flight.
    rig.send(agent_locked()).await;
    rig.ask("s1", 2).await;
    rig.assert_no_answer_within(Duration::from_millis(300))
        .await;
    rig.send(result(false, Some("wrong PIN"))).await;
    assert_eq!(rig.next_answer().await, waiting(2, "busy"));
    rig.ask("s1", 3).await;
    assert_eq!(rig.next_answer().await, waiting(3, "busy"));
    rig.assert_no_pin().await;

    // The old attempt's `ok` unlocks the phone: the new stretch's ask is answered `unlocked`.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.send(unlocked("s1")).await;
    rig.send(agent_locked()).await;
    rig.ask("s1", 4).await;
    rig.send(result(true, None)).await;
    assert_eq!(rig.next_answer().await, unlocked_answer(4));
}

/// G4 (fix round 1): an agent's ask shows "Unlock your <phone>" only when no Lantern notice of
/// that phone is on screen; it never replaces Plan 7's failure notices.
#[tokio::test]
async fn agent_ask_keeps_a_failure_notice() {
    // The saved PIN was refused: "Lantern forgot it." stays.
    let mut rig = saved_attempt_rig(SavedOpts::with_items(item_2468())).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    let (summary, ..) = rig.notice(1).await;
    assert_eq!(summary, "The saved PIN didn't unlock Test Phone");
    for n in 1..=3 {
        rig.ask("s1", n).await;
        assert_eq!(
            rig.next_answer().await,
            waiting(n, unlock_detail::SAVED_PIN_TRIED)
        );
    }
    assert_eq!(rig.notifies().len(), 1, "{:?}", rig.notifies());

    // Unconfirmed: "Check the phone before trying again." stays.
    let mut rig = saved_attempt_rig(SavedOpts {
        attempt_limit: Duration::from_millis(300),
        ..SavedOpts::with_items(item_2468())
    })
    .await;
    assert_unconfirmed_notice(&rig, 1).await;
    rig.ask("s1", 4).await;
    assert_eq!(
        rig.next_answer().await,
        waiting(4, unlock_detail::SAVED_PIN_TRIED)
    );
    assert_eq!(rig.notifies().len(), 1, "{:?}", rig.notifies());

    // A typed PIN refused: "That PIN didn't unlock" with Try again stays.
    let mut rig = typed_attempt_rig(SavedOpts::default()).await;
    rig.send(result(false, Some("wrong PIN"))).await;
    let (summary, ..) = rig.notice(2).await;
    assert_eq!(summary, "That PIN didn't unlock Test Phone");
    rig.ask("s1", 5).await;
    assert_eq!(
        rig.next_answer().await,
        waiting(5, unlock_detail::NO_SAVED_PIN)
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.notifies().len(), 2, "{:?}", rig.notifies());
}
