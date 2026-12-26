//! Phone notifications through the hub: validation, the focus rule (`focus`/`blur`), the
//! session numbers, `notif_state` in `lantern status`, and clicks. Phones `A` (named "Phone A")
//! and `B` over in-memory helper queues; window clients are `UnixStream::pair()` ends added with
//! `add_client`. No daemon, no socket, no bus, no phone. Texts are synthetic.

use super::*;
use crate::daemon::control::{PhoneView, View};
use crate::notifs::{NotifClick, NotifEvent, Shown};
use lantern_proto::{NotifStatus, NotifText, PhoneState};
use tokio::net::UnixStream;

const QUIET: Duration = Duration::from_millis(200);
const STEP: Duration = Duration::from_secs(2);
const K: &str = "0123456789abcdef0123456789abcdef";
const TITLE: &str = "Synthetic title lantern-test-t6";
const TEXT: &str = "Synthetic text lantern-test-t6 <b>&";

struct Rig {
    hub: Hub,
    a: mpsc::Receiver<Frame>,
    b: mpsc::Receiver<Frame>,
    events: mpsc::Receiver<NotifEvent>,
    /// A's and B's session numbers.
    sa: u64,
    sb: u64,
}

fn view_phone(serial: &str, name: Option<&str>) -> PhoneView {
    PhoneView {
        serial: serial.into(),
        name: name.map(str::to_owned),
        state: PhoneState::Ready,
        plugged: true,
        off: false,
        locked: false,
        companion: None,
        remember_pin: false,
    }
}

/// A hub with links `A` then `B`, a view naming A, and an events channel of `cap`.
fn rig_with(cap: usize) -> Rig {
    let mut hub = Hub::new(None);
    hub.set_view(&View {
        phones: vec![view_phone("A", Some("Phone A")), view_phone("B", None)],
    });
    let (tx, events) = mpsc::channel(cap);
    hub.set_notif_events(tx);
    let (a_tx, a) = mpsc::channel(64);
    let (b_tx, b) = mpsc::channel(64);
    let sa = hub.session_up("A", a_tx, "shaA");
    let sb = hub.session_up("B", b_tx, "shaB");
    Rig {
        hub,
        a,
        b,
        events,
        sa,
        sb,
    }
}

fn rig() -> Rig {
    rig_with(64)
}

fn notif_on(stream: u32, key: &str, pkg: &str, user: u32, title: &str, text: &str) -> Frame {
    control(
        stream,
        Control::Notif {
            key: key.into(),
            pkg: pkg.into(),
            user,
            title: NotifText::new(title.into()),
            text: NotifText::new(text.into()),
            when: 1,
            silent: false,
        },
    )
}

fn notif(key: &str, pkg: &str, user: u32) -> Frame {
    notif_on(0, key, pkg, user, TITLE, TEXT)
}

fn open(pkg: &str, phone: Option<&str>) -> Frame {
    control(
        0,
        Control::Open {
            pkg: pkg.into(),
            user: 0,
            w: 800,
            h: 600,
            dpi: 160,
            activation_token: None,
            phone: phone.map(str::to_owned),
            sound: true,
            mic: true,
        },
    )
}

fn decode(frame: &Frame) -> Control {
    assert_eq!(frame.kind, Kind::Control, "{frame:?}");
    Control::decode(&frame.payload).unwrap()
}

async fn pump(hub: &mut Hub) {
    let event = timeout(STEP, hub.next_event())
        .await
        .expect("no client event");
    hub.on_client(event).await.unwrap();
}

async fn client(hub: &mut Hub, first: Frame) -> UnixStream {
    let (mut ours, theirs) = UnixStream::pair().unwrap();
    hub.add_client(theirs);
    write_frame_async(&mut ours, &first).await.unwrap();
    pump(hub).await;
    ours
}

/// The client sends `frame` and the hub handles it.
async fn say(hub: &mut Hub, client: &mut UnixStream, frame: Frame) {
    write_frame_async(client, &frame).await.unwrap();
    pump(hub).await;
}

fn focus(win: u32) -> Frame {
    control(
        win,
        Control::Focus {
            activation_token: None,
        },
    )
}

fn blur(win: u32) -> Frame {
    control(win, Control::Blur)
}

async fn recv(client: &mut UnixStream) -> Option<Frame> {
    timeout(STEP, read_frame_async(client))
        .await
        .expect("client got nothing")
        .unwrap()
}

async fn assert_client_quiet(client: &mut UnixStream) {
    if let Ok(read) = timeout(QUIET, read_frame_async(client)).await {
        panic!("unexpected client frame: {read:?}");
    }
}

fn assert_helper_quiet(helper: &mut mpsc::Receiver<Frame>, who: &str) {
    if let Ok(frame) = helper.try_recv() {
        panic!("{who}'s helper got {frame:?}");
    }
}

fn opened_on(helper: &mut mpsc::Receiver<Frame>) -> u32 {
    let frame = helper.try_recv().expect("no open");
    assert!(matches!(decode(&frame), Control::Open { .. }), "{frame:?}");
    frame.stream
}

fn opened(win: u32) -> Frame {
    control(
        win,
        Control::Opened {
            display: 7,
            task: 1,
            codec: "h264".into(),
            w: 800,
            h: 600,
            moved: false,
            label: None,
            work: false,
        },
    )
}

fn shown(events: &mut mpsc::Receiver<NotifEvent>) -> Shown {
    match events.try_recv() {
        Ok(NotifEvent::Show(shown)) => *shown,
        other => panic!("expected a Show, got {other:?}"),
    }
}

fn assert_no_event(events: &mut mpsc::Receiver<NotifEvent>) {
    if let Ok(event) = events.try_recv() {
        panic!("unexpected notification event {event:?}");
    }
}

// --- group 1: hub state, status, routing ----------------------------------------------------

#[tokio::test]
async fn session_numbers_count_up_and_are_never_reused() {
    let mut r = rig();
    assert_eq!((r.sa, r.sb), (1, 2));
    r.hub.session_down("A");
    let (tx, _a) = mpsc::channel(4);
    assert_eq!(r.hub.session_up("A", tx, "shaA"), 3);
    // Up again without going down: a new number too.
    let (tx, _b) = mpsc::channel(4);
    assert_eq!(r.hub.session_up("B", tx, "shaB"), 4);
}

#[tokio::test]
async fn notif_becomes_show_with_identity() {
    let mut r = rig();
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    let s = shown(&mut r.events);
    assert_eq!(
        (s.serial.as_str(), s.session, s.key.as_str()),
        ("A", r.sa, K)
    );
    assert_eq!((s.pkg.as_str(), s.user, s.silent), ("com.x", 0, false));
    assert_eq!((s.title.expose(), s.text.expose()), (TITLE, TEXT));
    assert_eq!(s.phone, "Phone A", "the view's name");
    assert_eq!(s.app, "com.x", "no catalogue: the package");
    assert_eq!(s.desktop_entry, None, "no catalogue: no entry");
    // B has no name: its serial.
    r.hub.on_helper("B", notif(K, "com.x", 10)).await.unwrap();
    let s = shown(&mut r.events);
    assert_eq!((s.serial.as_str(), s.session, s.user), ("B", r.sb, 10));
    assert_eq!(s.phone, "B");
    assert_no_event(&mut r.events);
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

#[test]
fn invalid_notif_dropped_session_lives() {
    crate::test_log::logs(|log| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut r = rig();
            let long_title = format!("{TITLE}{}", "x".repeat(MAX_NOTIF_TITLE + 1 - TITLE.len()));
            let long_text = format!("{TEXT}{}", "y".repeat(MAX_NOTIF_TEXT + 1 - TEXT.len()));
            assert_eq!(long_title.len(), 1025);
            let bad = [
                notif("not-a-key", "com.x", 0),
                notif(&K.to_uppercase(), "com.x", 0),
                notif_on(0, K, "com.x", 0, &long_title, TEXT),
                notif_on(0, K, "com.x", 0, TITLE, &long_text),
                notif(K, "com.x", 1 << 31),
                notif(K, "a b", 0),
                notif(K, "", 0),
                notif(K, &"a".repeat(256), 0),
                notif(K, "com.x/y", 0),
            ];
            for frame in bad {
                r.hub.on_helper("A", frame).await.unwrap();
            }
            assert_no_event(&mut r.events);
            assert_eq!(r.hub.live_serials(), ["A", "B"], "the session lives");
            // The limits themselves pass.
            let title = format!("{TITLE}{}", "x".repeat(MAX_NOTIF_TITLE - TITLE.len()));
            let pkg = "a".repeat(255);
            r.hub
                .on_helper("A", notif_on(0, K, &pkg, i32::MAX as u32, &title, TEXT))
                .await
                .unwrap();
            assert_eq!(shown(&mut r.events).title.len(), MAX_NOTIF_TITLE);
            assert_helper_quiet(&mut r.a, "A");
        });
        let text = log.text();
        assert!(!text.contains("lantern-test-t6"), "a text reached the log");
        assert!(!text.contains("Synthetic"), "a text reached the log");
        assert_eq!(
            log.count("DEBUG", "phone notification dropped"),
            9,
            "{text}"
        );
    });
}

#[tokio::test]
async fn notif_removed_becomes_removed() {
    let mut r = rig();
    r.hub
        .on_helper("B", control(0, Control::NotifRemoved { key: K.into() }))
        .await
        .unwrap();
    match r.events.try_recv() {
        Ok(NotifEvent::Removed { serial, key }) => {
            assert_eq!((serial.as_str(), key.as_str()), ("B", K))
        }
        other => panic!("expected Removed, got {other:?}"),
    }
    r.hub
        .on_helper("B", control(0, Control::NotifRemoved { key: "x".into() }))
        .await
        .unwrap();
    assert_no_event(&mut r.events);
}

#[tokio::test]
async fn session_down_sends_session_ended() {
    let mut r = rig();
    r.hub.session_down("A");
    match r.events.try_recv() {
        Ok(NotifEvent::SessionEnded { serial, session }) => {
            assert_eq!((serial.as_str(), session), ("A", r.sa))
        }
        other => panic!("expected SessionEnded, got {other:?}"),
    }
    // A phone with no link: nothing.
    r.hub.session_down("A");
    r.hub.session_down("Z");
    assert_no_event(&mut r.events);
    // A notif from the gone phone is dropped.
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    assert_no_event(&mut r.events);
}

/// The view's phone plus the helper's last `notif_state` (and the access note) in status.
#[tokio::test]
async fn notif_state_and_note_in_status() {
    let mut r = rig();
    let of = |hub: &Hub, serial: &str| {
        hub.status()
            .phones
            .into_iter()
            .find(|p| p.serial == serial)
            .unwrap()
            .notifications
    };
    assert_eq!(of(&r.hub, "A"), None, "no notif_state yet");
    assert_eq!(r.hub.notifications("A"), None);
    let state = |state, msg: Option<&str>| {
        control(
            0,
            Control::NotifState {
                state,
                msg: msg.map(str::to_owned),
            },
        )
    };
    let not_granted = "notification access not granted";
    r.hub
        .on_helper("A", state(CompanionState::Unavailable, Some(not_granted)))
        .await
        .unwrap();
    assert_eq!(
        of(&r.hub, "A"),
        Some(NotifStatus {
            state: CompanionState::Unavailable,
            msg: Some(not_granted.into())
        })
    );
    // lanternd's own note says why: it replaces the helper's msg while unavailable.
    let note = "notification access not granted: cmd failed";
    r.hub.set_access_note("A", Some(note.into()));
    assert_eq!(
        r.hub.notifications("A"),
        Some((CompanionState::Unavailable, Some(note.into())))
    );
    assert_eq!(of(&r.hub, "A").unwrap().msg.as_deref(), Some(note));
    // Ready ignores the note.
    r.hub
        .on_helper("A", state(CompanionState::Ready, None))
        .await
        .unwrap();
    assert_eq!(
        of(&r.hub, "A"),
        Some(NotifStatus {
            state: CompanionState::Ready,
            msg: None
        })
    );
    assert_eq!(of(&r.hub, "B"), None, "per phone");
    // An unavailable without a note keeps the helper's msg.
    r.hub
        .on_helper(
            "B",
            state(CompanionState::Unavailable, Some("companion unavailable")),
        )
        .await
        .unwrap();
    assert_eq!(
        r.hub.notifications("B"),
        Some((
            CompanionState::Unavailable,
            Some("companion unavailable".into())
        ))
    );
    r.hub.session_down("A");
    assert_eq!(of(&r.hub, "A"), None, "gone with the session");
    assert_helper_quiet(&mut r.a, "A");
}

/// M3: status tells each phone's current notification state. (a) Switched off mid-session,
/// both phones say off at once, and say ready again when switched back on. (b) The access note
/// stands only until the session's first `ready`: a later "companion unavailable" is shown as
/// such, while a phone that never got ready keeps its note.
#[tokio::test]
async fn status_follows_the_setting_and_the_latest_state() {
    let mut r = rig();
    let (settings, rx) = watch::channel(Settings::default());
    r.hub.set_settings(rx);
    let of = |hub: &Hub, serial: &str| hub.notifications(serial);
    let unavailable = |msg: &str| Some((CompanionState::Unavailable, Some(msg.to_owned())));
    let not_confirmed = "notification access not confirmed";
    r.hub.set_access_note("A", Some(not_confirmed.into()));
    r.hub.set_access_note("B", Some(not_confirmed.into()));
    r.hub
        .on_helper("A", notif_state(CompanionState::Ready, None))
        .await
        .unwrap();
    r.hub
        .on_helper("B", notif_state(CompanionState::Unavailable, None))
        .await
        .unwrap();
    assert_eq!(of(&r.hub, "A"), Some((CompanionState::Ready, None)));
    assert_eq!(
        of(&r.hub, "B"),
        unavailable(not_confirmed),
        "B never got ready"
    );
    // (a) Off in Lantern's settings: both phones say so, whatever the helper said last.
    settings.send_modify(|s| s.notifications = false);
    assert_eq!(of(&r.hub, "A"), unavailable(NOTIFS_OFF));
    assert_eq!(of(&r.hub, "B"), unavailable(NOTIFS_OFF));
    assert_eq!(
        r.hub
            .status()
            .phones
            .into_iter()
            .find(|p| p.serial == "A")
            .unwrap()
            .notifications,
        Some(NotifStatus {
            state: CompanionState::Unavailable,
            msg: Some(NOTIFS_OFF.into())
        }),
        "in lantern status"
    );
    settings.send_modify(|s| s.notifications = true);
    assert_eq!(of(&r.hub, "A"), Some((CompanionState::Ready, None)));
    // (b) A's companion goes away after its ready: the old access note doesn't hide it.
    r.hub
        .on_helper(
            "A",
            notif_state(CompanionState::Unavailable, Some("companion unavailable")),
        )
        .await
        .unwrap();
    assert_eq!(of(&r.hub, "A"), unavailable("companion unavailable"));
    assert_eq!(of(&r.hub, "B"), unavailable(not_confirmed), "per phone");
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

fn notif_state(state: CompanionState, msg: Option<&str>) -> Frame {
    control(
        0,
        Control::NotifState {
            state,
            msg: msg.map(str::to_owned),
        },
    )
}

/// F1/M2: a phone whose notifications go from ready to unavailable within its session gets
/// that session's notifications closed (the session-end path), and only that phone's; the
/// session lives on, a later ready shows new ones, and a second unavailable is a no-op.
#[tokio::test]
async fn ready_to_unavailable_closes_that_phones_notifications() {
    let mut r = rig();
    for serial in ["A", "B"] {
        r.hub
            .on_helper(serial, notif_state(CompanionState::Ready, None))
            .await
            .unwrap();
    }
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    r.hub.on_helper("B", notif(K, "com.x", 0)).await.unwrap();
    assert_eq!(shown(&mut r.events).serial, "A");
    assert_eq!(shown(&mut r.events).serial, "B");
    r.hub
        .on_helper(
            "A",
            notif_state(CompanionState::Unavailable, Some("companion unavailable")),
        )
        .await
        .unwrap();
    assert_eq!(session_ended(&mut r.events), ("A".to_owned(), r.sa));
    assert_no_event(&mut r.events);
    assert_eq!(r.hub.live_serials(), ["A", "B"], "no session ended");
    // A second unavailable: nothing more.
    r.hub
        .on_helper(
            "A",
            notif_state(CompanionState::Unavailable, Some("companion unavailable")),
        )
        .await
        .unwrap();
    assert_no_event(&mut r.events);
    // Ready again: new notifications show (the end was handed over before them).
    r.hub
        .on_helper("A", notif_state(CompanionState::Ready, None))
        .await
        .unwrap();
    assert_no_event(&mut r.events);
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    let s = shown(&mut r.events);
    assert_eq!((s.serial.as_str(), s.session), ("A", r.sa));
    // An unavailable as the first state (nothing was ready): nothing to close.
    let (tx, _c) = mpsc::channel(4);
    r.hub.session_up("C", tx, "shaC");
    r.hub
        .on_helper(
            "C",
            notif_state(CompanionState::Unavailable, Some("companion unavailable")),
        )
        .await
        .unwrap();
    assert_no_event(&mut r.events);
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

/// Binding (4): the hub never waits on the notifications task.
#[tokio::test]
async fn full_notif_channel_never_blocks_the_hub() {
    let mut r = rig_with(1);
    let handled = timeout(Duration::from_secs(1), async {
        for _ in 0..100 {
            r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
        }
    })
    .await;
    assert!(handled.is_ok(), "the hub waited on a full channel");
    assert_eq!(r.hub.live_serials(), ["A", "B"], "no session ended");
    assert!(matches!(r.events.try_recv(), Ok(NotifEvent::Show(_))));
    assert_no_event(&mut r.events);
    // Room again: the next one goes through.
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    assert!(matches!(r.events.try_recv(), Ok(NotifEvent::Show(_))));
}

/// Binding (2): notification frames on a window stream never reach the window.
#[tokio::test]
async fn notification_frames_on_a_window_stream_are_dropped() {
    let mut r = rig();
    let mut on_a = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    let frames = [
        notif_on(win, K, "com.x", 0, TITLE, TEXT),
        control(win, Control::NotifRemoved { key: K.into() }),
        control(
            win,
            Control::NotifState {
                state: CompanionState::Ready,
                msg: None,
            },
        ),
        control(win, Control::NotifOpen { key: K.into(), win }),
    ];
    for frame in frames {
        r.hub.on_helper("A", frame).await.unwrap();
    }
    assert_client_quiet(&mut on_a).await;
    assert_no_event(&mut r.events);
    assert_eq!(r.hub.notifications("A"), None, "not a stream-0 notif_state");
    // The window still works.
    r.hub.on_helper("A", opened(win)).await.unwrap();
    assert!(matches!(
        decode(&recv(&mut on_a).await.unwrap()),
        Control::Opened { .. }
    ));
}

// --- group 2: the focus rule, `focus` and `blur` ---------------------------------------------

/// Whether a notif for `pkg` from `serial` is shown now.
async fn is_shown(r: &mut Rig, serial: &str, pkg: &str) -> bool {
    r.hub.on_helper(serial, notif(K, pkg, 0)).await.unwrap();
    let shown = matches!(r.events.try_recv(), Ok(NotifEvent::Show(_)));
    assert_no_event(&mut r.events);
    shown
}

#[tokio::test]
async fn focused_app_is_not_shown() {
    let mut r = rig();
    let mut on_a = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    let mut other = client(&mut r.hub, open("com.y", Some("A"))).await;
    let other_win = opened_on(&mut r.a);
    assert!(is_shown(&mut r, "A", "com.x").await, "not focused yet");
    say(&mut r.hub, &mut on_a, focus(win)).await;
    assert!(
        !is_shown(&mut r, "A", "com.x").await,
        "its window has the focus"
    );
    assert!(
        is_shown(&mut r, "B", "com.x").await,
        "B's app is another window"
    );
    assert!(is_shown(&mut r, "A", "com.y").await, "another app");
    // A blur from another window keeps it dropped.
    say(&mut r.hub, &mut other, blur(other_win)).await;
    assert!(
        !is_shown(&mut r, "A", "com.x").await,
        "another window's blur"
    );
    // Its own blur: shown again.
    say(&mut r.hub, &mut on_a, blur(win)).await;
    assert!(is_shown(&mut r, "A", "com.x").await, "after its own blur");
}

/// Binding (1): window B's `focus` can reach the hub before window A's `blur`; A's late blur
/// must not clear B's focus.
#[tokio::test]
async fn late_blur_from_another_window_keeps_the_focus() {
    let mut r = rig();
    let mut on_x = client(&mut r.hub, open("com.x", Some("A"))).await;
    let x = opened_on(&mut r.a);
    let mut on_y = client(&mut r.hub, open("com.y", Some("A"))).await;
    let y = opened_on(&mut r.a);
    say(&mut r.hub, &mut on_x, focus(x)).await;
    say(&mut r.hub, &mut on_y, focus(y)).await;
    say(&mut r.hub, &mut on_x, blur(x)).await;
    assert!(!is_shown(&mut r, "A", "com.y").await, "y keeps the focus");
    assert!(is_shown(&mut r, "A", "com.x").await, "x lost it");
}

/// The focused window's release (its client gone) clears the focus.
#[tokio::test]
async fn release_clears_the_focus() {
    let mut r = rig();
    let mut on_a = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    say(&mut r.hub, &mut on_a, focus(win)).await;
    assert!(matches!(
        decode(&r.a.try_recv().unwrap()),
        Control::Focus { .. }
    ));
    assert!(!is_shown(&mut r, "A", "com.x").await);
    drop(on_a);
    pump(&mut r.hub).await;
    assert!(matches!(decode(&r.a.try_recv().unwrap()), Control::Close));
    assert!(is_shown(&mut r, "A", "com.x").await, "released: no focus");
    // A new window for the same app is not focused until it says so.
    let _again = client(&mut r.hub, open("com.x", Some("A"))).await;
    opened_on(&mut r.a);
    assert!(is_shown(&mut r, "A", "com.x").await);
}

/// Binding (1): `blur` is consumed by lanternd: never forwarded (the helper's Router would end
/// the session on it), never a protocol error.
#[tokio::test]
async fn blur_never_reaches_the_helper() {
    let mut r = rig();
    let mut on_a = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    say(&mut r.hub, &mut on_a, focus(win)).await;
    let frame = r.a.try_recv().expect("focus is forwarded");
    assert_eq!(frame.stream, win);
    assert!(matches!(decode(&frame), Control::Focus { .. }));
    for _ in 0..3 {
        say(&mut r.hub, &mut on_a, blur(win)).await;
    }
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
    // The client is still connected and routed.
    r.hub.on_helper("A", opened(win)).await.unwrap();
    assert!(matches!(
        decode(&recv(&mut on_a).await.unwrap()),
        Control::Opened { .. }
    ));
    say(&mut r.hub, &mut on_a, focus(win)).await;
    assert!(matches!(
        decode(&r.a.try_recv().unwrap()),
        Control::Focus { .. }
    ));
    // A blur on another stream is still a protocol error (it names a window not its own).
    say(&mut r.hub, &mut on_a, blur(win + 1)).await;
    assert!(matches!(decode(&r.a.try_recv().unwrap()), Control::Close));
}

// --- group 3: clicks -------------------------------------------------------------------------

const K2: &str = "fedcba9876543210fedcba9876543210";

fn click(serial: &str, session: u64, key: &str, pkg: &str) -> NotifClick {
    NotifClick {
        serial: serial.into(),
        session,
        key: key.into(),
        pkg: pkg.into(),
        user: 0,
        token: Some("tok".into()),
    }
}

/// The helper's next frame is `notif_open{key, win}` on stream 0.
fn expect_notif_open(helper: &mut mpsc::Receiver<Frame>, key: &str, win: u32) {
    let frame = helper.try_recv().expect("no notif_open");
    assert_eq!(frame.stream, 0, "{frame:?}");
    assert_eq!(
        decode(&frame),
        Control::NotifOpen {
            key: key.into(),
            win
        }
    );
}

/// A window for `pkg` on `serial`, opened on the phone; returns the client and its id.
async fn open_window(r: &mut Rig, serial: &str, pkg: &str) -> (UnixStream, u32) {
    let mut c = client(&mut r.hub, open(pkg, Some(serial))).await;
    let helper = if serial == "A" { &mut r.a } else { &mut r.b };
    let win = opened_on(helper);
    r.hub.on_helper(serial, opened(win)).await.unwrap();
    assert!(matches!(
        decode(&recv(&mut c).await.unwrap()),
        Control::Opened { .. }
    ));
    (c, win)
}

#[tokio::test]
async fn click_with_open_window_focuses_and_sends_notif_open() {
    let mut r = rig();
    let (mut c, win) = open_window(&mut r, "A", "com.x").await;
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Sent { win });
    let focus = recv(&mut c).await.unwrap();
    assert_eq!(focus.stream, win);
    assert_eq!(
        decode(&focus),
        Control::Focus {
            activation_token: Some("tok".into())
        }
    );
    expect_notif_open(&mut r.a, K, win);
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

#[tokio::test]
async fn click_without_window_opens_then_fires_after_opened() {
    let mut r = rig();
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Open);
    assert_helper_quiet(&mut r.a, "A");
    // The opener's `lantern open --phone A -- com.x` arrives.
    let mut c = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    assert_helper_quiet(&mut r.a, "A");
    r.hub.on_helper("A", opened(win)).await.unwrap();
    assert!(matches!(
        decode(&recv(&mut c).await.unwrap()),
        Control::Opened { .. }
    ));
    expect_notif_open(&mut r.a, K, win);
    // Once only.
    r.hub.on_helper("A", opened(win)).await.unwrap();
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

#[tokio::test]
async fn click_while_window_opens_waits_for_opened() {
    let mut r = rig();
    let _c = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Waiting);
    assert_helper_quiet(&mut r.a, "A");
    r.hub.on_helper("A", opened(win)).await.unwrap();
    expect_notif_open(&mut r.a, K, win);
}

#[tokio::test]
async fn click_after_session_ended_does_nothing() {
    let mut r = rig();
    let (mut c, _win) = open_window(&mut r, "A", "com.x").await;
    let session = r.sa;
    r.hub.session_down("A");
    assert_eq!(recv(&mut c).await, None, "the window was closed");
    let out = r
        .hub
        .notif_click(click("A", session, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Dropped("session ended or replaced"));
    // A phone lanternd never served: the same.
    let out = r.hub.notif_click(click("Z", 1, K, "com.x")).await.unwrap();
    assert!(matches!(out, ClickOutcome::Dropped(_)));
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
}

#[tokio::test]
async fn click_for_a_replaced_session_does_nothing() {
    let mut r = rig();
    let old = r.sa;
    r.hub.session_down("A");
    let (tx, mut a2) = mpsc::channel(16);
    let new = r.hub.session_up("A", tx, "shaA");
    assert_ne!(old, new);
    let (_c, _win) = {
        let mut c = client(&mut r.hub, open("com.x", Some("A"))).await;
        let win = opened_on(&mut a2);
        r.hub.on_helper("A", opened(win)).await.unwrap();
        assert!(matches!(
            decode(&recv(&mut c).await.unwrap()),
            Control::Opened { .. }
        ));
        (c, win)
    };
    let out = r
        .hub
        .notif_click(click("A", old, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Dropped("session ended or replaced"));
    assert_helper_quiet(&mut a2, "the new A");
    assert_helper_quiet(&mut r.b, "B");
}

/// Review focus 3: the phone goes away while a click waits for its window.
#[tokio::test]
async fn click_waiting_for_window_dropped_when_session_replaced() {
    let mut r = rig();
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Open);
    r.hub.session_down("A");
    let (tx, mut a2) = mpsc::channel(16);
    r.hub.session_up("A", tx, "shaA");
    // The opener's window arrives on the new session.
    let mut c = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut a2);
    r.hub.on_helper("A", opened(win)).await.unwrap();
    assert!(matches!(
        decode(&recv(&mut c).await.unwrap()),
        Control::Opened { .. }
    ));
    assert_helper_quiet(&mut a2, "the new A");
    assert_helper_quiet(&mut r.b, "B");
}

/// Review focus 4: both phones have the app; the click acts on its own phone's window.
#[tokio::test]
async fn two_phones_same_app_click_goes_to_its_phone() {
    let mut r = rig();
    // B's window first, then A's: whichever way a broken phone filter picks by hash order,
    // one of the two clicks below lands on the wrong window.
    let (mut on_b, win_b) = open_window(&mut r, "B", "com.x").await;
    let (mut on_a, win_a) = open_window(&mut r, "A", "com.x").await;
    let out = r
        .hub
        .notif_click(click("B", r.sb, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Sent { win: win_b });
    expect_notif_open(&mut r.b, K, win_b);
    assert!(matches!(
        decode(&recv(&mut on_b).await.unwrap()),
        Control::Focus { .. }
    ));
    assert_helper_quiet(&mut r.a, "A");
    assert_client_quiet(&mut on_a).await;
    // A click of B's with A's session number (keys can even collide) is dropped.
    let out = r
        .hub
        .notif_click(click("B", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert!(matches!(out, ClickOutcome::Dropped(_)));
    assert_helper_quiet(&mut r.a, "A");
    assert_helper_quiet(&mut r.b, "B");
    // And A's click goes to A's window on A's helper only.
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Sent { win: win_a });
    expect_notif_open(&mut r.a, K, win_a);
    assert!(matches!(
        decode(&recv(&mut on_a).await.unwrap()),
        Control::Focus { .. }
    ));
    assert_helper_quiet(&mut r.b, "B");
    assert_client_quiet(&mut on_b).await;
}

#[tokio::test]
async fn failed_open_drops_the_click() {
    let mut r = rig();
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Open);
    let mut c = client(&mut r.hub, open("com.x", Some("A"))).await;
    let win = opened_on(&mut r.a);
    r.hub
        .on_helper("A", control(win, Control::error("launch failed")))
        .await
        .unwrap();
    assert!(matches!(
        decode(&recv(&mut c).await.unwrap()),
        Control::Error { .. }
    ));
    // A later window for the app gets nothing.
    let (_c2, _win2) = {
        r.hub
            .on_helper(
                "A",
                control(
                    win,
                    Control::Closed {
                        reason: lantern_proto::CloseReason::Error,
                    },
                ),
            )
            .await
            .unwrap();
        open_window(&mut r, "A", "com.x").await
    };
    assert_helper_quiet(&mut r.a, "A");
}

#[tokio::test]
async fn click_expires_after_ten_seconds() {
    let mut r = rig();
    tokio::time::pause();
    let out = r
        .hub
        .notif_click(click("A", r.sa, K, "com.x"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Open);
    let out = r
        .hub
        .notif_click(click("A", r.sa, K2, "com.y"))
        .await
        .unwrap();
    assert_eq!(out, ClickOutcome::Open);
    tokio::time::advance(CLICK_WAIT - Duration::from_millis(500)).await;
    // com.y's window opens in time.
    tokio::time::resume();
    let (_cy, win_y) = open_window(&mut r, "A", "com.y").await;
    expect_notif_open(&mut r.a, K2, win_y);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::time::resume();
    // com.x's window is too late.
    let (_cx, _win_x) = open_window(&mut r, "A", "com.x").await;
    assert_helper_quiet(&mut r.a, "A");
}

// --- A1: a session end on a full events channel ------------------------------------------

fn session_ended(events: &mut mpsc::Receiver<NotifEvent>) -> (String, u64) {
    match events.try_recv() {
        Ok(NotifEvent::SessionEnded { serial, session }) => (serial, session),
        other => panic!("expected SessionEnded, got {other:?}"),
    }
}

fn show_session(events: &mut mpsc::Receiver<NotifEvent>) -> (String, u64) {
    match events.try_recv() {
        Ok(NotifEvent::Show(shown)) => (shown.serial, shown.session),
        other => panic!("expected Show, got {other:?}"),
    }
}

/// The channel is full when A's session ends: the end is kept and handed over once there is
/// room (the run loop's `ended_room` arm), with A's old session number; A's next session's
/// notifications carry the new number.
#[tokio::test]
async fn session_end_on_a_full_channel_is_handed_over_later() {
    let mut r = rig_with(1);
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap(); // the channel is full now
    assert!(r.hub.ended_room().is_none(), "nothing pending yet");
    r.hub.session_down("A");
    let (a_tx, _a2) = mpsc::channel(64);
    let sa2 = r.hub.session_up("A", a_tx, "shaA");
    assert!(sa2 > r.sa);
    assert_eq!(show_session(&mut r.events), ("A".into(), r.sa));
    assert_no_event(&mut r.events);
    // Room now: the run loop reserves it and the hub hands the end over.
    let room = r.hub.ended_room().expect("a session end is pending");
    let permit = timeout(STEP, room.reserve()).await.unwrap().unwrap();
    r.hub.deliver_ended(permit);
    assert_eq!(session_ended(&mut r.events), ("A".into(), r.sa));
    assert!(r.hub.ended_room().is_none(), "delivered once");
    assert_no_event(&mut r.events);
    // The next session's notifications carry its own number.
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    assert_eq!(show_session(&mut r.events), ("A".into(), sa2));
}

/// Pending ends also go out ahead of the next event; per phone only the newest is kept (an end
/// closes every session of that phone up to its number), other phones keep theirs.
#[tokio::test]
async fn pending_session_ends_newest_per_phone_flushed_before_the_next_event() {
    let mut r = rig_with(1);
    r.hub.on_helper("B", notif(K, "com.x", 0)).await.unwrap(); // full
    r.hub.session_down("A");
    let (a_tx, _a2) = mpsc::channel(64);
    let sa2 = r.hub.session_up("A", a_tx, "shaA");
    r.hub.session_down("A");
    r.hub.session_down("B");
    assert_eq!(show_session(&mut r.events), ("B".into(), r.sb));
    // The next hand-over (a notif of A's third session) sends a pending end first; with room
    // for one, the notif itself finds the channel full.
    let (a_tx, _a3) = mpsc::channel(64);
    r.hub.session_up("A", a_tx, "shaA");
    r.hub.on_helper("A", notif(K, "com.x", 0)).await.unwrap();
    let first = session_ended(&mut r.events);
    assert_no_event(&mut r.events);
    let room = r.hub.ended_room().expect("one more pending");
    let permit = timeout(STEP, room.reserve()).await.unwrap().unwrap();
    r.hub.deliver_ended(permit);
    let second = session_ended(&mut r.events);
    let mut got = vec![first, second];
    got.sort();
    assert_eq!(got, vec![("A".into(), sa2), ("B".into(), r.sb)]);
    assert!(r.hub.ended_room().is_none());
}
