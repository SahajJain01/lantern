//! Agent connections (`lantern mcp` <-> lanternd), against an in-process daemon (`serve_with`)
//! whose phone sessions are fake helpers on local TCP sockets. No phone, no adb, no desktop:
//! the opener is a recording fake and every runtime dir is a scratch one.

#[path = "common/agent_fixture.rs"]
mod agent_fixture;
mod common;

use std::time::Duration;

use agent_fixture::*;
use common::capture;
use lantern::daemon::ipc::{self, AgentLimits};
use lantern::daemon::Parts;
use lantern_proto::{
    code, read_frame_async, write_frame_async, AgentCall, AgentError, AgentPhone, AgentResult,
    AgentWindow, CloseReason, CompanionState, Control, DaemonCmd, Frame, ImeOp, InputEvent,
    KeyAction, Kind, LockReason, PhoneState, PointerAction, ShotPng, UiText, UiTreeJson,
    MAX_IME_TEXT,
};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::{timeout, Instant};

// ---------------------------------------------------------------------------------------------

#[test]
fn limits_are_decision_17s() {
    let l = AgentLimits::default();
    assert_eq!(l.tree, Duration::from_secs(10));
    assert_eq!(l.shot, Duration::from_secs(5));
    assert_eq!(l.open, Duration::from_secs(20));
    assert_eq!(l.close, Duration::from_secs(5));
    assert_eq!(l.user_pause, Duration::from_secs(3));
    assert_eq!((l.max_agents, l.max_inflight), (16, 8));
    assert_eq!(ipc::OPEN_LIMIT, l.open);
    assert_eq!(ipc::MAX_AGENTS, 16);
}

#[tokio::test]
async fn agent_first_frame_opens_a_long_lived_connection() {
    let daemon = start_daemon_parts(None, Parts::default());
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let first = agent.ask(list_windows()).await;
    assert_eq!(first, Ok(AgentResult::Windows { windows: vec![] }));
    // Past OPEN_TIMEOUT: an agent connection is not closed for being quiet.
    tokio::time::sleep(ipc::OPEN_TIMEOUT + Duration::from_secs(1)).await;
    let second = agent.ask(AgentCall::ListPhones).await;
    assert_eq!(second, Ok(AgentResult::Phones { phones: vec![] }));
    daemon.shutdown().await;
}

#[tokio::test]
async fn list_phones_and_windows() {
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(
        agent.ask(AgentCall::ListPhones).await,
        Ok(AgentResult::Phones {
            phones: vec![AgentPhone {
                serial: "dev".into(),
                name: None,
                state: PhoneState::Ready,
                locked: false,
                windows: vec![w],
            }]
        })
    );
    assert_eq!(
        agent.ask(list_windows()).await,
        Ok(AgentResult::Windows {
            windows: vec![AgentWindow {
                win: w,
                serial: "dev".into(),
                pkg: SETTINGS.into(),
                user: 0,
                label: None,
                w: 1280,
                h: 800,
                opened: true,
            }]
        })
    );
    daemon.shutdown().await;
}

/// `list_windows{serial}` lists only that phone's windows; `list_phones` names each phone's own.
#[tokio::test]
async fn windows_are_listed_per_phone() {
    let (mut dev, dev_port) = FakeHelper::spawn().await;
    let (mut b, b_port) = FakeHelper::spawn().await;
    let daemon = start_phones(&[("dev", dev_port), ("b", b_port)], Parts::default());
    dev.next_session().await;
    b.next_session().await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // Both links up: each phone reports ready.
    let deadline = Instant::now() + STEP;
    loop {
        if let Ok(AgentResult::Phones { phones }) = agent.ask(AgentCall::ListPhones).await {
            if phones.len() == 2 && phones.iter().all(|p| p.state == PhoneState::Ready) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "phones never ready");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_on_dev, w_dev) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_on_b, w_b) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    let Ok(AgentResult::Windows { windows }) = agent
        .ask(AgentCall::ListWindows {
            serial: Some("b".into()),
        })
        .await
    else {
        panic!("no windows");
    };
    assert_eq!(
        windows
            .iter()
            .map(|w| (w.win, w.serial.as_str()))
            .collect::<Vec<_>>(),
        [(w_b, "b")]
    );
    let Ok(AgentResult::Phones { phones }) = agent.ask(AgentCall::ListPhones).await else {
        panic!("no phones");
    };
    let mut got: Vec<(String, Vec<u32>)> =
        phones.into_iter().map(|p| (p.serial, p.windows)).collect();
    got.sort();
    assert_eq!(got, [("b".into(), vec![w_b]), ("dev".into(), vec![w_dev])]);
    daemon.shutdown().await;
}

#[tokio::test]
async fn connect_and_disconnect_go_through_daemon_command() {
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // The msg `daemon{cmd}` gives for the same serial.
    let mut cli = UnixStream::connect(&daemon.sock).await.unwrap();
    send(
        &mut cli,
        &control(
            0,
            Control::Daemon {
                cmd: DaemonCmd::Connect,
                serial: Some("nope".into()),
            },
        ),
    )
    .await;
    let Some(Control::Error { msg: cli_msg, .. }) = recv(&mut cli).await.map(|f| decode(&f)) else {
        panic!("daemon{{cmd}} for an unknown serial was not refused");
    };
    let (code, msg) = err_code(
        agent
            .ask(AgentCall::Connect {
                serial: "nope".into(),
            })
            .await,
    );
    assert_eq!((code.as_str(), msg), (code::NO_PHONE, cli_msg));
    assert_eq!(
        agent
            .ask(AgentCall::Connect {
                serial: "dev".into()
            })
            .await,
        Ok(AgentResult::Queued)
    );
    assert_eq!(
        agent
            .ask(AgentCall::Disconnect {
                serial: "dev".into()
            })
            .await,
        Ok(AgentResult::Queued)
    );
    assert_eq!(decode(&helper.next().await), Control::Bye);
    helper.die();
    let deadline = Instant::now() + STEP;
    loop {
        let report = status(&daemon.sock).await;
        if report
            .phones
            .iter()
            .any(|p| p.serial == "dev" && p.state == PhoneState::Off)
        {
            break;
        }
        assert!(Instant::now() < deadline, "dev never went off");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn list_apps_from_the_session_catalogue() {
    let (daemon, helper, _) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for (pkg, label) in [
        ("com.example.c", "Lantern test C"),
        ("com.example.a", "Lantern test A"),
        ("com.example.b", "Lantern test B"),
    ] {
        helper.send(app(pkg, 0, label));
    }
    helper.send(apps_end(3));
    let apps = apps_until(&mut agent, 3).await;
    assert_eq!(
        apps,
        [
            ("com.example.a".into(), 0, "Lantern test A".into()),
            ("com.example.b".into(), 0, "Lantern test B".into()),
            ("com.example.c".into(), 0, "Lantern test C".into()),
        ],
        "sorted by label then package"
    );
    // A later full sync of two drops the third.
    helper.send(app("com.example.a", 0, "Lantern test A"));
    helper.send(app("com.example.b", 0, "Lantern test B"));
    helper.send(apps_end(2));
    assert_eq!(apps_until(&mut agent, 2).await.len(), 2);
    // A wrong count prunes nothing and keeps `synced` (the live `app` behind it shows it was
    // handled).
    helper.send(app("com.example.d", 0, "Lantern test D"));
    helper.send(apps_end(5));
    helper.send(app("com.example.e", 0, "Lantern test E"));
    let apps = apps_matching(&mut agent, |apps| has(apps, "com.example.e", 0)).await;
    for pkg in ["com.example.a", "com.example.b", "com.example.d"] {
        assert!(has(&apps, pkg, 0), "{pkg} was pruned");
    }
    // Another phone: not connected.
    let (code, _) = err_code(
        agent
            .ask(AgentCall::ListApps {
                serial: "nope".into(),
            })
            .await,
    );
    assert_eq!(code, code::NOT_CONNECTED);
    daemon.shutdown().await;
}

/// A paused or locked work profile is absent from a full sync: its apps stay listed.
#[tokio::test]
async fn full_sync_of_one_user_keeps_the_other_users_apps() {
    let (daemon, helper, _) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(app("com.example.a", 0, "Lantern test A"));
    helper.send(app("com.example.w", 10, "Lantern test W"));
    helper.send(apps_end(2));
    apps_until(&mut agent, 2).await;
    // A full sync of user 0 only (its app changed): user 10 sent nothing in it.
    helper.send(app("com.example.a2", 0, "Lantern test A2"));
    helper.send(apps_end(1));
    let apps = apps_matching(&mut agent, |apps| {
        has(apps, "com.example.a2", 0) && !has(apps, "com.example.a", 0)
    })
    .await;
    assert!(has(&apps, "com.example.w", 10), "user 10's app vanished");
    daemon.shutdown().await;
}

#[tokio::test]
async fn open_spawns_without_a_token() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(SETTINGS, None)).await;
    let seen = opens_until(&opens, 1).await;
    // No token, and marked as the agent's (its window must not take keyboard focus).
    assert_eq!(seen, [("dev".into(), SETTINGS.into(), 0, None, true)]);
    let (_client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened { win, reused: false })
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn reuse_sends_nothing_to_the_window() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(
        agent.ask(open_app(SETTINGS, Some(0))).await,
        Ok(AgentResult::Opened { win, reused: true })
    );
    assert_quiet_client(&mut client).await;
    assert!(opens.lock().unwrap().is_empty(), "the opener was asked");
    daemon.shutdown().await;
}

#[tokio::test]
async fn open_names_the_users_that_have_the_app() {
    let (daemon, helper, opens) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(app("com.example.work", 10, "Lantern test W"));
    helper.send(apps_end(1));
    apps_until(&mut agent, 1).await;
    let (code, msg) = err_code(agent.ask(open_app("com.example.work", None)).await);
    assert_eq!(code, code::NOT_ON_PHONE);
    assert_eq!(
        msg,
        "com.example.work is on this phone only for Android user(s) 10; pass user"
    );
    let (code, _) = err_code(agent.ask(open_app("bad pkg!", None)).await);
    assert_eq!(code, code::BAD_REQUEST);
    let (code, _) = err_code(
        agent
            .ask(AgentCall::OpenApp {
                serial: "nope".into(),
                pkg: SETTINGS.into(),
                user: None,
            })
            .await,
    );
    assert_eq!(code, code::NO_PHONE);
    assert!(opens.lock().unwrap().is_empty(), "the opener was asked");
    daemon.shutdown().await;
}

#[tokio::test]
async fn open_error_and_lock_are_reported() {
    let (events, _events_rx) = mpsc::unbounded_channel();
    let (daemon, mut helper, opens) =
        rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app("com.example.x", None)).await;
    opens_until(&opens, 1).await;
    let (_client, win) = start_window(&daemon.sock, &mut helper, "com.example.x", 0).await;
    helper.send(control(
        win,
        Control::error("Lantern test: no such activity"),
    ));
    assert_eq!(
        err_code(agent.reply(id).await),
        (
            code::OPEN_FAILED.into(),
            "Lantern test: no such activity".into()
        )
    );
    // The lock in the way: the hub rewrites the error, and the agent hears `locked`.
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    let id = agent.call(open_app("com.example.y", None)).await;
    opens_until(&opens, 2).await;
    let (_client, win) = start_window(&daemon.sock, &mut helper, "com.example.y", 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::LOCKED);
    assert_eq!(
        msg,
        "phone locked; Lantern asked for the unlock and reopens the app after it"
    );
    daemon.shutdown().await;
}

/// Fix 4 group A (N0): an agent's open that the phone's lock blocked is reopened after the
/// unlock as an agent's (the opener's `OpenFor::Agent`: no token, `LANTERN_AGENT_WINDOW`, its
/// pid listed for Lantern's KWin script), not by the unlock prompt as one of his windows. His
/// own blocked open still goes to the prompt's `Reopen`.
#[tokio::test]
async fn agent_open_reopened_after_the_unlock_stays_an_agents() {
    use lantern::unlock::LockEvent;
    let (events, mut events_rx) = mpsc::unbounded_channel();
    let (daemon, mut helper, opens) =
        rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    // The agent's open, blocked.
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app("com.example.y", None)).await;
    opens_until(&opens, 1).await;
    let (_agents, win) = start_window(&daemon.sock, &mut helper, "com.example.y", 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    assert_eq!(err_code(agent.reply(id).await).0, code::LOCKED);
    // His open, blocked (his window is not the agent's spawn).
    daemon.pids().his_turn();
    let (mut his, win) = start_window(&daemon.sock, &mut helper, "com.example.his", 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    assert_eq!(
        recv(&mut his).await.as_ref().map(decode),
        Some(Control::error(ipc::PHONE_LOCKED))
    );
    helper.send(control(0, Control::Unlocked));
    // The agent's app: through the opener, as an agent's.
    let seen = opens_until(&opens, 2).await;
    assert_eq!(
        seen[1],
        ("dev".into(), "com.example.y".into(), 0, None, true),
        "the agent's open came back as his"
    );
    // His app: to the unlock prompt, as before; the agent's is not in it.
    let deadline = Instant::now() + STEP;
    let mut got = Vec::new();
    while Instant::now() < deadline {
        if let Ok(event) = events_rx.try_recv() {
            if let LockEvent::Reopen { serial, apps } = &event {
                assert_eq!(serial, "dev");
                assert_eq!(apps, &[("com.example.his".to_owned(), 0)]);
                got.push(event);
                break;
            }
        } else {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    assert_eq!(got.len(), 1, "no Reopen for his app");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(opens.lock().unwrap().len(), 2, "a second agent spawn");
    daemon.shutdown().await;
}

#[tokio::test]
async fn two_opens_of_one_app_spawn_once() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut a = FakeAgent::connect(&daemon.sock).await;
    let mut b = FakeAgent::connect(&daemon.sock).await;
    let id_a = a.call(open_app(SETTINGS, None)).await;
    opens_until(&opens, 1).await;
    let id_b = b.call(open_app(SETTINGS, Some(0))).await;
    // b's open was handled (its next call is answered) without a second spawn.
    let probe = b.call(list_windows()).await;
    let (got, _) = b.next_reply().await;
    assert_eq!(got, probe);
    assert_eq!(opens.lock().unwrap().len(), 1, "a second spawn");
    let (_client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let want = Ok(AgentResult::Opened { win, reused: false });
    assert_eq!(a.reply(id_a).await, want);
    assert_eq!(b.reply(id_b).await, want);
    daemon.shutdown().await;
}

#[tokio::test]
async fn open_of_an_app_not_in_the_catalogue_is_tried() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(app("com.example.a", 0, "Lantern test A"));
    helper.send(apps_end(1));
    apps_until(&mut agent, 1).await;
    let id = agent.call(open_app("com.example.none", None)).await;
    assert_eq!(
        opens_until(&opens, 1).await,
        [("dev".into(), "com.example.none".into(), 0, None, true)]
    );
    let (_client, win) = start_window(&daemon.sock, &mut helper, "com.example.none", 0).await;
    helper.send(control(win, Control::error("Lantern test: not installed")));
    assert_eq!(err_code(agent.reply(id).await).0, code::OPEN_FAILED);
    daemon.shutdown().await;
}

#[tokio::test]
async fn open_times_out_and_a_late_window_is_not_credited() {
    let limits = limits_with(|l| l.open = Duration::from_millis(300));
    let (daemon, mut helper, opens) = rig(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(SETTINGS, None)).await;
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::TIMEOUT);
    assert!(msg.starts_with("the window did not open within"), "{msg}");
    opens_until(&opens, 1).await;
    let (_client, _win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let next = agent.call(list_windows()).await;
    let (got, reply) = agent.next_reply().await;
    assert_eq!(
        got, next,
        "the late window was credited to the timed-out open"
    );
    assert!(matches!(reply, Ok(AgentResult::Windows { .. })));
    daemon.shutdown().await;
}

#[tokio::test]
async fn session_end_answers_waiting_opens() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (_open, shown) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // A spawn with no window yet, one whose window has not opened, and a close in flight.
    let unbound = agent.call(open_app("com.example.x", None)).await;
    let bound = agent.call(open_app("com.example.y", None)).await;
    opens_until(&opens, 2).await;
    let (_client, _win) = start_window(&daemon.sock, &mut helper, "com.example.y", 0).await;
    let close = agent.call(AgentCall::CloseWindow { win: shown }).await;
    assert_eq!(decode(&helper.next().await), Control::Close);
    helper.die();
    let mut got = std::collections::BTreeMap::new();
    for _ in 0..3 {
        let (id, reply) = agent.next_reply().await;
        got.insert(id, reply.map_err(|e| e.code));
    }
    // Answered before the windows are released (which would say `window_closed`).
    assert_eq!(got[&unbound], Err(code::SESSION_ENDED.to_owned()));
    assert_eq!(got[&bound], Err(code::SESSION_ENDED.to_owned()));
    assert_eq!(got[&close], Ok(AgentResult::Closed { win: shown }));
    daemon.shutdown().await;
}

#[tokio::test]
async fn close_window_waits_for_its_release() {
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let (mut client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let (code, _) = err_code(agent.ask(AgentCall::CloseWindow { win: win + 100 }).await);
    assert_eq!(code, code::NO_WINDOW);
    let id = agent.call(AgentCall::CloseWindow { win }).await;
    let close = helper.next().await;
    assert_eq!((close.stream, decode(&close)), (win, Control::Close));
    // Not answered before the window is released.
    let probe = agent.call(list_windows()).await;
    assert_eq!(agent.next_reply().await.0, probe);
    helper.send(control(
        win,
        Control::Closed {
            reason: CloseReason::Closed,
        },
    ));
    assert_eq!(agent.reply(id).await, Ok(AgentResult::Closed { win }));
    // The window client got the closed and EOF.
    assert!(recv(&mut client).await.is_some());
    assert_eof(&mut client).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_gone_mid_request_drops_its_late_reply() {
    let capture = capture::start();
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut a = FakeAgent::connect(&daemon.sock).await;
    a.call(open_app(SETTINGS, None)).await;
    opens_until(&opens, 1).await;
    drop(a);
    let deadline = Instant::now() + STEP;
    while capture.log.count("INFO", "agent gone") == 0 {
        assert!(Instant::now() < deadline, "no agent gone line");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut b = FakeAgent::connect(&daemon.sock).await;
    // b's call takes id 1, as a's did: a reply meant for a must never reach b.
    let (_client, _win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let id = b.call(list_windows()).await;
    let (got, reply) = b.next_reply().await;
    assert_eq!(got, id);
    assert!(
        matches!(reply, Ok(AgentResult::Windows { .. })),
        "a stray reply reached b"
    );
    assert_quiet_client(&mut b.stream).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_that_stops_reading_is_dropped() {
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let (mut client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // Never reads: its replies pile up in its queue and socket until it is dropped.
    // 300 small replies fit in the 240-frame queue plus the socket buffer: far more.
    const CALLS: u64 = 3000;
    for id in 1..=CALLS {
        let call = control(
            0,
            Control::AgentCall {
                id,
                call: list_windows(),
            },
        );
        // Once it is dropped its sends fail (broken pipe).
        if write_frame_async(&mut agent.stream, &call).await.is_err() {
            break;
        }
    }
    // Window frames still flow both ways meanwhile.
    let video = Frame {
        kind: Kind::Video,
        stream: win,
        payload: vec![1; 16],
    };
    helper.send(video.clone());
    assert_eq!(recv(&mut client).await, Some(video));
    let got = drain_to_eof(&mut agent.stream).await;
    assert!(
        (got as u64) < CALLS,
        "every reply arrived: the agent was not dropped"
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn flooding_agent_gets_too_many_and_windows_keep_flowing() {
    let limits = limits_with(|l| l.open = Duration::from_secs(60));
    let (daemon, mut helper, opens) = rig(limits).await;
    let (mut client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for i in 0..8 {
        agent
            .call(open_app(&format!("com.example.a{i}"), None))
            .await;
    }
    opens_until(&opens, 8).await;
    let mut ids = Vec::new();
    for _ in 0..20 {
        ids.push(agent.call(list_windows()).await);
    }
    // Meanwhile a window's input reaches the helper.
    let input = Frame {
        kind: Kind::Input,
        stream: win,
        payload: vec![3, 0, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 0, 0],
    };
    send(&mut client, &input).await;
    assert_eq!(helper.next().await, input);
    for id in ids {
        assert_eq!(err_code(agent.reply(id).await).0, code::TOO_MANY);
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn too_many_agents() {
    let limits = limits_with(|l| l.max_agents = 2);
    let (daemon, _helper, _) = rig(limits).await;
    let mut a = FakeAgent::connect(&daemon.sock).await;
    let mut b = FakeAgent::connect(&daemon.sock).await;
    assert!(a.ask(list_windows()).await.is_ok());
    assert!(b.ask(list_windows()).await.is_ok());
    let mut c = UnixStream::connect(&daemon.sock).await.unwrap();
    send(&mut c, &control(0, Control::Agent)).await;
    assert_eq!(
        recv(&mut c).await.map(|f| decode(&f)),
        Some(Control::error("too many agent connections"))
    );
    assert_eof(&mut c).await;
    // One gone: a new one fits.
    drop(a);
    let deadline = Instant::now() + STEP;
    loop {
        let mut d = FakeAgent::connect(&daemon.sock).await;
        let id = d.call(list_windows()).await;
        match timeout(STEP, read_frame_async(&mut d.stream)).await {
            Ok(Ok(Some(f))) if matches!(decode(&f), Control::AgentReply { id: got, .. } if got == id) => {
                break
            }
            _ => assert!(Instant::now() < deadline, "no room after an agent left"),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_frames_on_other_streams_drop_the_agent() {
    let daemon = start_daemon_parts(None, Parts::default());
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert!(agent.ask(list_windows()).await.is_ok());
    send(
        &mut agent.stream,
        &control(
            5,
            Control::AgentCall {
                id: 9,
                call: AgentCall::ListPhones,
            },
        ),
    )
    .await;
    assert_eof(&mut agent.stream).await;
    // Anything but `agent_call` on stream 0 drops it too.
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    send(&mut agent.stream, &control(0, Control::Status)).await;
    assert_eof(&mut agent.stream).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_call_as_first_frame_is_refused() {
    let daemon = start_daemon_parts(None, Parts::default());
    let mut client = UnixStream::connect(&daemon.sock).await.unwrap();
    send(
        &mut client,
        &control(
            0,
            Control::AgentCall {
                id: 1,
                call: AgentCall::ListPhones,
            },
        ),
    )
    .await;
    assert_eq!(
        recv(&mut client).await.map(|f| decode(&f)),
        Some(Control::error("first frame must be open on stream 0"))
    );
    assert_eof(&mut client).await;
    daemon.shutdown().await;
}

/// Packages may be logged, labels never (except the existing `helper app` debug line of
/// `log_catalogue`, which logs each catalogue label by design).
#[tokio::test]
async fn agent_paths_log_no_text() {
    let capture = capture::start();
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let label = format!("Lantern test {SECRET}");
    helper.send(app("com.example.zq7secret", 0, &label));
    helper.send(app("com.example.work", 10, &label));
    helper.send(apps_end(2));
    let apps = apps_until(&mut agent, 2).await;
    assert!(
        apps.iter().all(|(_, _, l)| *l == label),
        "labels not listed"
    );
    let id = agent.call(open_app("com.example.zq7secret", None)).await;
    opens_until(&opens, 1).await;
    let (mut client, win) =
        start_window(&daemon.sock, &mut helper, "com.example.zq7secret", 0).await;
    helper.send(opened(win, 1280, 800));
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened { win, reused: false })
    );
    let Ok(AgentResult::Windows { windows }) = agent.ask(list_windows()).await else {
        panic!("no windows");
    };
    assert!(
        windows[0].label.as_deref() == Some(label.as_str()),
        "window label not listed"
    );
    let (code, _) = err_code(agent.ask(open_app("com.example.work", None)).await);
    assert_eq!(code, code::NOT_ON_PHONE);
    // Task 5: a tree with the secret in t, d, r and c, a typed secret, a screenshot with it.
    helper.send(companion_ready(None));
    let id = agent.call(AgentCall::ReadTree { win }).await;
    let rid = ui_tree_id(&mut helper, win).await;
    let node = format!(
        r#"[{{"i":0,"p":-1,"c":"{SECRET}","t":"{SECRET}","d":"{SECRET}","r":"{SECRET}","b":[0,0,9,9],"f":"n"}}]"#
    );
    helper.send(tree_reply(rid, win, 1280, &node));
    let Ok(AgentResult::Tree { nodes, .. }) = agent.reply(id).await else {
        panic!("no tree");
    };
    assert!(nodes[0].t.as_ref().is_some_and(|t| t.expose() == SECRET));
    // Amendment 21: the typed secret goes to the helper in `ui_type`; a refusal whose msg holds
    // it is logged by code only.
    let id = agent.call(type_text(win, SECRET)).await;
    let (rid, typed) = ui_type_of(&mut helper, win).await;
    assert!(typed == SECRET, "the helper did not get the typed text");
    let msg = format!("Lantern test {SECRET}");
    helper.send(type_result(rid, win, Some((code::NOT_APPLIED, &msg))));
    assert_eq!(err_code(agent.reply(id).await).0, code::NOT_APPLIED);
    assert!(matches!(
        recv(&mut client).await.map(|f| decode(&f)),
        Some(Control::Opened { .. })
    ));
    let id = agent.call(AgentCall::Screenshot { win }).await;
    let rid = shot_id(&mut client, win).await;
    let png = format!("{PNG_1X1}{SECRET}");
    send(&mut client, &shot_result(win, rid, &png)).await;
    assert!(matches!(
        agent.reply(id).await,
        Ok(AgentResult::Shot { .. })
    ));
    // A helper error carrying the secret, and a stray tree reply holding it, are logged by id
    // and size only.
    let id = agent.call(AgentCall::ReadTree { win }).await;
    let rid = ui_tree_id(&mut helper, win).await;
    helper.send(tree_error(
        rid,
        win,
        code::UI_UNAVAILABLE,
        &format!("Lantern test {SECRET}"),
    ));
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::UI_UNAVAILABLE);
    assert!(msg.contains(SECRET), "the helper's msg reaches the agent");
    helper.send(tree_reply(rid + 1000, win, 1280, &node));
    // Sync: the helper's frames are handled in order, so this read's answer comes after the
    // stray reply's drop line.
    let id = agent.call(AgentCall::ReadTree { win }).await;
    let rid = ui_tree_id(&mut helper, win).await;
    helper.send(golden_tree(rid, win));
    assert!(agent.reply(id).await.is_ok());
    daemon.shutdown().await;
    let log = capture.log.without_timestamps();
    assert!(log.contains("agent call"), "no agent call line");
    assert!(log.contains("com.example.zq7secret"), "packages are logged");
    assert!(
        log.contains("tree result for no waiting read; dropped"),
        "the stray reply's drop line did not run"
    );
    let leaks = log
        .lines()
        .filter(|line| line.contains("5813") && !line.contains(": helper app pkg="))
        .count();
    // Not printing the lines: they would carry the text this test says is absent.
    assert_eq!(
        leaks, 0,
        "a label, tree text, typed text or picture reached a log line"
    );
}

// ---------------------------------------------------------------------------------------------
// Task 5: trees, screenshots, input, his input pausing the phone, his window's focus.

const TWO: &str = "com.example.two";
const THREE: &str = "com.example.three";
/// A pid that is none of this test's fake windows (they are all this process's connections):
/// an agent's spawn that hasn't connected yet.
const OTHER_PID: u32 = u32::MAX - 1;
/// A 1×1 PNG, base64.
const PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn is_focus(f: &Frame) -> bool {
    f.kind == Kind::Control && matches!(decode(f), Control::Focus { .. })
}

/// The `ui_type` the helper got next (amendment 21): its id and text. It must be on stream 0
/// and name `win`.
async fn ui_type_of(helper: &mut FakeHelper, win: u32) -> (u64, String) {
    let f = helper.next_not_bye().await;
    assert_eq!(f.stream, 0, "ui_type goes on stream 0");
    match decode(&f) {
        Control::UiType { id, win: got, text } => {
            assert_eq!(got, win);
            (id, text.expose().to_owned())
        }
        _ => panic!("helper got something else than ui_type"),
    }
}

/// The helper's `ui_type_result`: `done` without `failed`, else `(code, msg)`.
fn type_result(id: u64, win: u32, failed: Option<(&str, &str)>) -> Frame {
    control(
        0,
        Control::UiTypeResult {
            id,
            win,
            error: failed.map(|(_, msg)| msg.to_owned()),
            code: failed.map(|(code, _)| code.to_owned()),
        },
    )
}

fn tap(win: u32, x: i32, y: i32) -> AgentCall {
    AgentCall::Tap {
        win,
        x,
        y,
        size: None,
    }
}

fn type_text(win: u32, text: &str) -> AgentCall {
    AgentCall::Type {
        win,
        text: UiText::new(text.into()),
    }
}

fn companion_ready(msg: Option<&str>) -> Frame {
    control(
        0,
        Control::Companion {
            state: CompanionState::Ready,
            msg: msg.map(str::to_owned),
        },
    )
}

/// The Task 1 golden `ui_tree_result` (2 nodes, truncated) with `id` and `win`.
fn golden_tree(id: u64, win: u32) -> Frame {
    let bytes = include_bytes!("../../proto/golden/control_ui_tree_result.bin");
    let frame = lantern_proto::read_frame(&mut &bytes[..]).unwrap().unwrap();
    match decode(&frame) {
        Control::UiTreeResult {
            w,
            h,
            nodes,
            truncated,
            error,
            code,
            ..
        } => control(
            0,
            Control::UiTreeResult {
                id,
                win,
                w,
                h,
                nodes,
                truncated,
                error,
                code,
            },
        ),
        _ => panic!("golden is not a ui_tree_result"),
    }
}

fn tree_reply(id: u64, win: u32, w: u32, nodes: &str) -> Frame {
    control(
        0,
        Control::UiTreeResult {
            id,
            win,
            w,
            h: 1440,
            nodes: Some(UiTreeJson::new(nodes.into())),
            truncated: false,
            error: None,
            code: None,
        },
    )
}

fn tree_error(id: u64, win: u32, code: &str, msg: &str) -> Frame {
    control(
        0,
        Control::UiTreeResult {
            id,
            win,
            w: 720,
            h: 1440,
            nodes: None,
            truncated: false,
            error: Some(msg.into()),
            code: Some(code.into()),
        },
    )
}

/// The `ui_tree` the helper got next: its id (it must name `win`).
async fn ui_tree_id(helper: &mut FakeHelper, win: u32) -> u64 {
    let f = helper.next_not_bye().await;
    assert_eq!(f.stream, 0, "ui_tree goes on stream 0");
    match decode(&f) {
        Control::UiTree { id, win: got } => {
            assert_eq!(got, win);
            id
        }
        _ => panic!("helper got something else than ui_tree"),
    }
}

/// The `shot` the window client got next: its id (on the window's own stream).
async fn shot_id(client: &mut UnixStream, win: u32) -> u64 {
    let f = recv(client).await.expect("window got EOF");
    assert_eq!(f.stream, win);
    match decode(&f) {
        Control::Shot { id } => id,
        _ => panic!("window got something else than shot"),
    }
}

fn shot_result(stream: u32, id: u64, png: &str) -> Frame {
    control(
        stream,
        Control::ShotResult {
            id,
            w: 720,
            h: 1440,
            scale: 1,
            png: Some(ShotPng::new(png.into())),
            error: None,
            code: None,
        },
    )
}

/// Phone `dev` with windows w1 (Settings) and w2 (`TWO`), both 720×1440.
async fn two_windows(
    limits: AgentLimits,
) -> (Daemon, FakeHelper, (UnixStream, u32), (UnixStream, u32)) {
    let (daemon, mut helper, _) = rig(limits).await;
    let one = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let two = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    (daemon, helper, one, two)
}

/// Phones `dev` and `b`, both ready, with their fake helpers.
async fn two_phones(parts: Parts) -> (Daemon, FakeHelper, FakeHelper) {
    let (mut dev, dev_port) = FakeHelper::spawn().await;
    let (mut b, b_port) = FakeHelper::spawn().await;
    let daemon = start_phones(&[("dev", dev_port), ("b", b_port)], parts);
    dev.next_session().await;
    b.next_session().await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let deadline = Instant::now() + STEP;
    loop {
        if let Ok(AgentResult::Phones { phones }) = agent.ask(AgentCall::ListPhones).await {
            if phones.len() == 2 && phones.iter().all(|p| p.state == PhoneState::Ready) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "phones never ready");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (daemon, dev, b)
}

/// Waits until the hub has taken `frame` from the window (the helper got it).
async fn his_frame(client: &mut UnixStream, helper: &mut FakeHelper, frame: Frame) {
    send(client, &frame).await;
    assert_eq!(helper.next().await, frame);
}

fn done(win: u32, w: u32, h: u32) -> Reply {
    Ok(AgentResult::Done { win, w, h })
}

#[tokio::test]
async fn read_tree_relays_by_id() {
    let (daemon, mut helper, _one, (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::ReadTree { win: w2 }).await;
    let rid = ui_tree_id(&mut helper, w2).await;
    helper.send(golden_tree(rid, w2));
    match agent.reply(id).await {
        Ok(AgentResult::Tree {
            win,
            w,
            h,
            nodes,
            truncated,
        }) => {
            assert_eq!(
                (win, w, h, nodes.len(), truncated),
                (w2, 720, 1440, 2, true)
            );
            assert_eq!(nodes[1].b, [24, 96, 696, 160]);
        }
        _ => panic!("no tree"),
    }
    let (code, _) = err_code(agent.ask(AgentCall::ReadTree { win: w2 + 100 }).await);
    assert_eq!(code, code::NO_WINDOW);
    daemon.shutdown().await;
}

/// The anti-goal "trees only of a Lantern window's display": every `ui_tree` names a window.
#[tokio::test]
async fn ui_tree_names_a_window_never_a_display() {
    let (daemon, mut helper, (_c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for win in [w1, w2, w1] {
        let id = agent.call(AgentCall::ReadTree { win }).await;
        let f = helper.next_not_bye().await;
        let json: serde_json::Value = serde_json::from_slice(&f.payload).unwrap();
        assert_eq!(json["t"], "ui_tree");
        assert_eq!(json["win"], win, "ui_tree names the window asked for");
        assert!([w1, w2].contains(&(json["win"].as_u64().unwrap() as u32)));
        assert!(json.get("display").is_none(), "ui_tree carries a display");
        helper.send(golden_tree(json["id"].as_u64().unwrap(), win));
        assert!(agent.reply(id).await.is_ok());
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn tree_reply_for_another_id_or_phone_is_dropped() {
    let (daemon, mut dev, b) = two_phones(Parts::default()).await;
    let (_client, w) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_other, w_other) = open_window_on(&daemon.sock, &mut dev, TWO, "dev").await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::ReadTree { win: w }).await;
    let rid = ui_tree_id(&mut dev, w).await;
    dev.send(golden_tree(rid + 1, w));
    b.send(golden_tree(rid, w));
    // The right id from the right phone, naming another of its windows.
    dev.send(golden_tree(rid, w_other));
    assert_quiet_client(&mut agent.stream).await;
    dev.send(golden_tree(rid, w));
    assert!(matches!(
        agent.reply(id).await,
        Ok(AgentResult::Tree { .. })
    ));
    dev.send(golden_tree(rid, w));
    assert_quiet_client(&mut agent.stream).await;
    let probe = agent.call(list_windows()).await;
    assert!(agent.reply(probe).await.is_ok());
    daemon.shutdown().await;
}

#[tokio::test]
async fn tree_timeout_then_late_reply_is_dropped() {
    let limits = limits_with(|l| l.tree = Duration::from_millis(300));
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::ReadTree { win: w1 }).await;
    let late = ui_tree_id(&mut helper, w1).await;
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::TIMEOUT);
    assert!(
        msg.starts_with("the phone did not read the tree within"),
        "{msg}"
    );
    helper.send(golden_tree(late, w1));
    let id = agent.call(AgentCall::ReadTree { win: w1 }).await;
    let rid = ui_tree_id(&mut helper, w1).await;
    assert_ne!(rid, late);
    helper.send(tree_reply(rid, w1, 99, "[]"));
    // Its own reply (w 99, no nodes), not the late golden one.
    match agent.reply(id).await {
        Ok(AgentResult::Tree { w, nodes, .. }) => assert_eq!((w, nodes.len()), (99, 0)),
        _ => panic!("no tree"),
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn tree_error_codes_pass_through() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for (code, msg) in [
        (code::UI_IN_USE, "UI automation is in use by another tool"),
        (
            code::NO_CONTENT,
            "the window shows nothing UI automation can read",
        ),
        (code::BUSY, "too many tree reads are waiting"),
    ] {
        let id = agent.call(AgentCall::ReadTree { win: w1 }).await;
        let rid = ui_tree_id(&mut helper, w1).await;
        helper.send(tree_error(rid, w1, code, msg));
        assert_eq!(err_code(agent.reply(id).await), (code.into(), msg.into()));
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn oversize_tree_from_the_helper_is_refused() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::ReadTree { win: w1 }).await;
    let rid = ui_tree_id(&mut helper, w1).await;
    let nodes: Vec<String> = (0..2001)
        .map(|i| format!(r#"{{"i":{i},"p":-1,"c":"x","b":[0,0,1,1],"f":"n"}}"#))
        .collect();
    helper.send(tree_reply(rid, w1, 720, &format!("[{}]", nodes.join(","))));
    // `next_reply` reads one whole frame: none over MAX_PAYLOAD reaches the agent.
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::UI_UNAVAILABLE);
    assert!(
        msg.starts_with("the phone sent a tree Lantern can't use"),
        "{msg}"
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn session_end_answers_waiting_reads() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let read = agent.call(AgentCall::ReadTree { win: w1 }).await;
    ui_tree_id(&mut helper, w1).await;
    let press = agent
        .call(AgentCall::LongPress {
            win: w1,
            x: 10,
            y: 10,
            ms: 2000,
            size: None,
        })
        .await;
    let down = helper.next().await;
    assert_eq!(ptr(&down).map(|p| p.0), Some(PointerAction::Down));
    let started = Instant::now();
    helper.die();
    let mut got = std::collections::BTreeMap::new();
    for _ in 0..2 {
        let (id, reply) = agent.next_reply().await;
        got.insert(id, reply.map_err(|e| e.code));
    }
    assert!(started.elapsed() < Duration::from_secs(1), "not at once");
    assert_eq!(got[&read], Err(code::SESSION_ENDED.to_owned()));
    assert_eq!(got[&press], Err(code::SESSION_ENDED.to_owned()));
    daemon.shutdown().await;
}

#[tokio::test]
async fn three_agents_get_their_own_trees() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agents = Vec::new();
    for _ in 0..3 {
        agents.push(FakeAgent::connect(&daemon.sock).await);
    }
    let mut asked = Vec::new();
    for agent in &mut agents {
        // Each agent's own call id is 1, then 2: ids from different agents collide on purpose.
        agent.ask(list_windows()).await.unwrap();
        let id = agent.call(AgentCall::ReadTree { win: w1 }).await;
        asked.push((id, ui_tree_id(&mut helper, w1).await));
    }
    for (k, (_, rid)) in asked.iter().enumerate().rev() {
        helper.send(tree_reply(*rid, w1, 100 + k as u32, "[]"));
    }
    for (k, agent) in agents.iter_mut().enumerate() {
        match agent.reply(asked[k].0).await {
            Ok(AgentResult::Tree { w, .. }) => assert_eq!(w, 100 + k as u32, "agent {k}"),
            _ => panic!("no tree for agent {k}"),
        }
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn screenshot_relays_by_id_and_stream() {
    let (daemon, mut helper, (mut c1, w1), (mut c2, w2)) =
        two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::Screenshot { win: w1 }).await;
    let rid = shot_id(&mut c1, w1).await;
    // Another stream, another id: dropped; the window stays.
    send(&mut c1, &shot_result(0, rid, PNG_1X1)).await;
    send(&mut c1, &shot_result(w1 + 1, rid, PNG_1X1)).await;
    send(&mut c1, &shot_result(w1, rid + 1, PNG_1X1)).await;
    // The pending id from another window's client, on that client's own stream.
    send(&mut c2, &shot_result(w2, rid, PNG_1X1)).await;
    assert_quiet_client(&mut agent.stream).await;
    let video2 = Frame {
        kind: Kind::Video,
        stream: w2,
        payload: vec![2; 8],
    };
    helper.send(video2.clone());
    assert_eq!(recv(&mut c2).await, Some(video2), "w2's client was dropped");
    send(&mut c1, &shot_result(w1, rid, PNG_1X1)).await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Shot {
            win: w1,
            w: 720,
            h: 1440,
            scale: 1,
            png: ShotPng::new(PNG_1X1.into()),
        })
    );
    // The window client was not dropped, and no shot_result reached the helper.
    assert_quiet_client(&mut c1).await;
    let video = Frame {
        kind: Kind::Video,
        stream: w1,
        payload: vec![1; 8],
    };
    helper.send(video.clone());
    assert_eq!(recv(&mut c1).await, Some(video));
    helper.assert_quiet(Duration::from_millis(100)).await;
    // An error passes through with its code.
    let id = agent.call(AgentCall::Screenshot { win: w1 }).await;
    let rid = shot_id(&mut c1, w1).await;
    let err = Control::ShotResult {
        id: rid,
        w: 0,
        h: 0,
        scale: 1,
        png: None,
        error: Some("no picture yet".into()),
        code: Some(code::NO_PICTURE.into()),
    };
    send(&mut c1, &control(w1, err)).await;
    assert_eq!(
        err_code(agent.reply(id).await),
        (code::NO_PICTURE.into(), "no picture yet".into())
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn window_gone_answers_waiting_shots() {
    let (daemon, _helper, (mut c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::Screenshot { win: w1 }).await;
    shot_id(&mut c1, w1).await;
    drop(c1);
    assert_eq!(err_code(agent.reply(id).await).0, code::WINDOW_CLOSED);
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_input_goes_only_to_the_named_window() {
    let (daemon, mut helper, _one, (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 360, 720)).await, done(w2, 720, 1440));
    let down = helper.next().await;
    let up = helper.next().await;
    assert_eq!((down.stream, up.stream), (w2, w2));
    assert_eq!(ptr(&down), Some((PointerAction::Down, 1, 0.5, 0.5)));
    assert_eq!(ptr(&up), Some((PointerAction::Up, 1, 0.5, 0.5)));
    helper.assert_quiet(Duration::from_millis(300)).await;
    // Outside the captured video: refused, nothing sent.
    let (code, msg) = err_code(agent.ask(tap(w2, 720, 0)).await);
    assert_eq!(code, code::OUTSIDE);
    assert!(msg.contains("720x1440"), "{msg}");
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn two_phones_agent_input_stays_on_its_phone() {
    let (daemon, mut dev, mut b) = two_phones(Parts::default()).await;
    let (_on_dev, w_dev) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_on_b, _w_b) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w_dev, 10, 10)).await, done(w_dev, 1280, 800));
    assert_eq!(dev.next().await.stream, w_dev);
    assert_eq!(dev.next().await.stream, w_dev);
    b.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn input_before_opened_is_refused() {
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let (_client, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for call in [
        tap(win, 1, 1),
        type_text(win, "x"),
        AgentCall::ReadTree { win },
    ] {
        assert_eq!(err_code(agent.ask(call).await).0, code::NOT_OPENED);
    }
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn stale_size_is_refused() {
    let (daemon, mut helper, (mut c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let resized = control(w1, Control::Resized { w: 1000, h: 1000 });
    helper.send(resized.clone());
    assert_eq!(recv(&mut c1).await, Some(resized));
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let call = AgentCall::Tap {
        win: w1,
        x: 10,
        y: 10,
        size: Some([1280, 800]),
    };
    let (code, msg) = err_code(agent.ask(call).await);
    assert_eq!(code, code::STALE_TREE);
    assert_eq!(
        msg,
        "the window was resized since the tree was read; read it again"
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    // The current size goes through.
    let call = AgentCall::Tap {
        win: w1,
        x: 10,
        y: 10,
        size: Some([1000, 1000]),
    };
    assert_eq!(agent.ask(call).await, done(w1, 1000, 1000));
    daemon.shutdown().await;
}

/// His window w1 sends `frame`; then an agent tap on w2 of the same phone. A refused tap sends
/// the helper nothing.
async fn tap_after_his(frame: impl Fn(u32) -> Frame) -> Reply {
    let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    his_frame(&mut c1, &mut helper, frame(w1)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let reply = agent.ask(tap(w2, 1, 1)).await;
    if reply.is_err() {
        helper.assert_quiet(Duration::from_millis(300)).await;
    }
    daemon.shutdown().await;
    reply
}

#[tokio::test]
async fn his_input_pauses_actions_on_every_window_of_that_phone() {
    let reply = tap_after_his(|w1| his(w1, PointerAction::Down)).await;
    let Err(AgentError {
        code,
        msg,
        retry_ms,
    }) = reply
    else {
        panic!("the tap went through while he was using the phone");
    };
    assert_eq!(code, code::USER_ACTIVE);
    assert_eq!(
        msg,
        "user is using this phone; agent actions wait until 60 s after the last input"
    );
    assert!(
        retry_ms.is_some_and(|ms| ms > 0 && ms <= 60_000),
        "{retry_ms:?}"
    );
    // A key and an ime count too; a hover move does not.
    let key = |w1| {
        input(
            w1,
            InputEvent::Key {
                action: KeyAction::Down,
                keycode: 29,
                meta: 0,
                repeat: 0,
            },
        )
    };
    assert_eq!(err_code(tap_after_his(key).await).0, code::USER_ACTIVE);
    let ime = |w1| {
        let ime = Control::Ime {
            op: ImeOp::Commit,
            text: "a".into(),
        };
        control(w1, ime)
    };
    assert_eq!(err_code(tap_after_his(ime).await).0, code::USER_ACTIVE);
    let hover = tap_after_his(|w1| his(w1, PointerAction::HoverMove)).await;
    assert!(
        matches!(hover, Ok(AgentResult::Done { .. })),
        "hover paused the phone"
    );
}

#[tokio::test]
async fn reads_work_while_paused() {
    let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(
        err_code(agent.ask(tap(w2, 1, 1)).await).0,
        code::USER_ACTIVE
    );
    let id = agent.call(AgentCall::ReadTree { win: w2 }).await;
    let rid = ui_tree_id(&mut helper, w2).await;
    helper.send(golden_tree(rid, w2));
    assert!(matches!(
        agent.reply(id).await,
        Ok(AgentResult::Tree { .. })
    ));
    let id = agent.call(AgentCall::Screenshot { win: w1 }).await;
    let rid = shot_id(&mut c1, w1).await;
    send(&mut c1, &shot_result(w1, rid, PNG_1X1)).await;
    assert!(matches!(
        agent.reply(id).await,
        Ok(AgentResult::Shot { .. })
    ));
    assert!(matches!(
        agent.ask(list_windows()).await,
        Ok(AgentResult::Windows { .. })
    ));
    daemon.shutdown().await;
}

#[tokio::test]
async fn other_phone_is_not_paused() {
    let parts = Parts {
        agent_limits: limits_with(|l| l.user_pause = Duration::from_secs(60)),
        ..Default::default()
    };
    let (daemon, mut dev, mut b) = two_phones(parts).await;
    let (mut on_dev, w_dev) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_on_b, w_b) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    his_frame(&mut on_dev, &mut dev, his(w_dev, PointerAction::Down)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(
        err_code(agent.ask(tap(w_dev, 1, 1)).await).0,
        code::USER_ACTIVE
    );
    assert_eq!(agent.ask(tap(w_b, 1, 1)).await, done(w_b, 1280, 800));
    daemon.shutdown().await;
}

#[tokio::test]
async fn pause_ends() {
    let limits = limits_with(|l| l.user_pause = Duration::from_millis(1));
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
    // A held pointer keeps the phone in use (F1): the pause runs from his up.
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Up)).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    daemon.shutdown().await;
}

/// Binding: the hub queues the agent's cancel before it forwards his first frame, on the
/// multi-threaded runtime lanternd runs on; 50 rounds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn his_input_cancels_a_running_gesture() {
    let limits = limits_with(|l| l.user_pause = Duration::from_millis(1));
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for round in 0..50 {
        let swipe = AgentCall::Swipe {
            win: w2,
            x1: 100,
            y1: 100,
            x2: 600,
            y2: 1300,
            ms: 2000,
            size: None,
        };
        let id = agent.call(swipe).await;
        loop {
            let f = helper.next().await;
            assert_eq!(f.stream, w2, "round {round}");
            if ptr(&f).map(|p| p.0) == Some(PointerAction::Move) {
                break;
            }
        }
        let down = his(w1, PointerAction::Down);
        send(&mut c1, &down).await;
        let mut cancelled = false;
        loop {
            let f = helper.next().await;
            if f == down {
                break;
            }
            assert_eq!(f.stream, w2, "round {round}: a frame on another stream");
            assert!(!cancelled, "round {round}: an agent frame after its cancel");
            match ptr(&f) {
                Some((PointerAction::Cancel, 1, ..)) => cancelled = true,
                Some((PointerAction::Move, 1, ..)) => {}
                _ => panic!("round {round}: unexpected agent frame"),
            }
        }
        assert!(
            cancelled,
            "round {round}: his down reached the helper before the cancel"
        );
        helper.assert_quiet(Duration::from_millis(50)).await;
        assert_eq!(err_code(agent.reply(id).await).0, code::USER_ACTIVE);
        his_frame(&mut c1, &mut helper, his(w1, PointerAction::Up)).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    daemon.shutdown().await;
}

/// A 2000 ms long press on w1 whose agent goes (`gone`) or whose deadline passes after the
/// down: the helper gets the cancel at the down's point and nothing after it.
async fn pressed_pointer_is_cancelled(gone: bool) {
    let limits = limits_with(|l| {
        if !gone {
            l.act_deadline = Some(Duration::from_millis(300));
        }
    });
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let press = AgentCall::LongPress {
        win: w1,
        x: 360,
        y: 720,
        ms: 2000,
        size: None,
    };
    let id = agent.call(press).await;
    let down = helper.next().await;
    let pressed = Instant::now();
    assert_eq!(ptr(&down), Some((PointerAction::Down, 1, 0.5, 0.5)));
    if gone {
        drop(agent);
    } else {
        let (code, msg) = err_code(agent.reply(id).await);
        assert_eq!(
            (code.as_str(), msg.as_str()),
            (code::TIMEOUT, "the action did not finish in time")
        );
    }
    let cancel = helper.next().await;
    assert_eq!(cancel.stream, w1);
    assert_eq!(ptr(&cancel), Some((PointerAction::Cancel, 1, 0.5, 0.5)));
    // Past the press's own end: no up, nothing.
    let rest = Duration::from_millis(2300).saturating_sub(pressed.elapsed());
    helper.assert_quiet(rest).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn gone_agent_and_deadline_cancel_a_pressed_pointer() {
    pressed_pointer_is_cancelled(true).await;
    pressed_pointer_is_cancelled(false).await;
}

#[tokio::test]
async fn second_gesture_on_a_phone_is_busy() {
    let (daemon, mut dev, mut b) = two_phones(Parts::default()).await;
    let (_c1, w1) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_c2, w2) = open_window_on(&daemon.sock, &mut dev, TWO, "dev").await;
    let (_cb, w_b) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let press = AgentCall::LongPress {
        win: w1,
        x: 1,
        y: 1,
        ms: 2000,
        size: None,
    };
    let id = agent.call(press).await;
    assert_eq!(
        ptr(&dev.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    for win in [w1, w2] {
        assert_eq!(
            err_code(agent.ask(tap(win, 1, 1)).await).0,
            code::BUSY,
            "win {win}"
        );
    }
    assert_eq!(agent.ask(tap(w_b, 1, 1)).await, done(w_b, 1280, 800));
    assert_eq!(agent.reply(id).await, done(w1, 1280, 800));
    daemon.shutdown().await;
}

/// The helper's frames before this are handled: a tree read answered on the same connection.
async fn sync(agent: &mut FakeAgent, helper: &mut FakeHelper, win: u32) {
    let id = agent.call(AgentCall::ReadTree { win }).await;
    let rid = ui_tree_id(helper, win).await;
    helper.send(golden_tree(rid, win));
    assert!(agent.reply(id).await.is_ok());
}

/// Amendment 21: `type_text` is one `ui_type` to the helper on stream 0 (the field's text set
/// through UiAutomation): no `focus` or `ime` before it. Fix 6 round 1 (Important 1): Android's
/// `performAccessibilityAction` moves the phone's focus to the agent's window, so after the
/// type's result (done, not_applied or an error) lanternd sends `focus` for his PC-focused
/// window w1, the same per-action restore a tap gets, and counts the phone's focus on w1 (his
/// next key needs no second `focus`). The keyboard is not needed (no companion).
#[tokio::test]
async fn type_sets_the_field_through_the_helper_then_restores_his_focus() {
    let pause = Duration::from_millis(100);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    for result in [
        None,
        Some((code::NOT_APPLIED, "the field did not take the text")),
        Some((code::NO_FIELD, "no text field")),
    ] {
        let id = agent.call(type_text(w2, "Lantern test")).await;
        let (rid, typed) = ui_type_of(&mut helper, w2).await;
        assert_eq!(typed, "Lantern test");
        helper.assert_quiet(Duration::from_millis(300)).await;
        helper.send(type_result(rid, w2, result));
        let restore = helper.next_not_bye().await;
        assert!(
            is_focus(&restore) && restore.stream == w1,
            "no restore of his window after the type's result ({:?})",
            result.map(|r| r.0)
        );
        let reply = agent.reply(id).await;
        match result {
            None => assert_eq!(reply, done(w2, 720, 1440)),
            Some((code, _)) => assert_eq!(err_code(reply).0, code),
        }
        helper.assert_quiet(Duration::from_millis(200)).await;
    }
    // The phone's focus counts as w1's again: his key goes without a second `focus`.
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
    helper.assert_quiet(Duration::from_millis(200)).await;
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    // Taps are unchanged: down, up, then w1's focus back.
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    let mut frames = Vec::new();
    for _ in 0..3 {
        frames.push(helper.next().await);
    }
    assert_eq!(ptr(&frames[0]).map(|p| p.0), Some(PointerAction::Down));
    assert_eq!(ptr(&frames[1]).map(|p| p.0), Some(PointerAction::Up));
    assert!(
        is_focus(&frames[2]) && frames[2].stream == w1,
        "the tap's restore"
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 6 round 1 (Important 1): a pending type is the phone's one agent action: a tap (or a
/// second type) on any window of that phone is refused `busy` until its result, and a type is
/// refused `busy` while a gesture runs.
#[tokio::test]
async fn a_pending_type_is_the_phones_one_action() {
    let (daemon, mut helper, (_c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w2, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    for call in [tap(w1, 1, 1), tap(w2, 1, 1), type_text(w1, "y")] {
        assert_eq!(err_code(agent.ask(call).await).0, code::BUSY);
    }
    helper.assert_quiet(Duration::from_millis(200)).await;
    helper.send(type_result(rid, w2, None));
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    // A type while a gesture runs is refused the same.
    let press = AgentCall::LongPress {
        win: w1,
        x: 1,
        y: 1,
        ms: 800,
        size: None,
    };
    let id = agent.call(press).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    assert_eq!(err_code(agent.ask(type_text(w2, "z")).await).0, code::BUSY);
    assert_eq!(agent.reply(id).await, done(w1, 720, 1440));
    daemon.shutdown().await;
}

/// Fix 6 round 1 (Important 1): an agent window's `opened` while a type is pending sends no
/// focus-back (it would race the type's set); the type's restore after its result gives his
/// window the phone's focus.
#[tokio::test]
async fn agent_open_sends_no_focus_back_while_a_type_is_pending() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let (_c2, w2) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let mut typer = FakeAgent::connect(&daemon.sock).await;
    let mut opener = FakeAgent::connect(&daemon.sock).await;
    let open_id = opener.call(open_app(THREE, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = start_window(&daemon.sock, &mut helper, THREE, 0).await;
    let id = typer.call(type_text(w2, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    helper.send(opened(wa, 720, 1440));
    assert_eq!(recv(&mut ca).await, Some(opened(wa, 720, 1440)));
    assert_eq!(
        opener.reply(open_id).await,
        Ok(AgentResult::Opened {
            win: wa,
            reused: false
        })
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    helper.send(type_result(rid, w2, None));
    let restore = helper.next_not_bye().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "the type's restore"
    );
    assert_eq!(typer.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 6 rounds 1 and 2 (re-review Important 1): his input on that phone before the helper
/// answered a type cancels it, but lanternd keeps it as the phone's one agent action until the
/// helper's result: his key goes after `focus` for his window, the agent gets nothing yet, and
/// a tap after his pause is refused `busy`. The helper's result then gives the agent its real
/// outcome (a set that happened is `done`, never `user_active`; a `stale` stays `stale` with
/// its `retry_ms`), and his window gets the phone's focus back, since the set may have moved
/// it after his frame. His next key then needs no second `focus`.
#[tokio::test]
async fn his_input_cancels_a_pending_type_answered_by_its_real_result() {
    let pause = Duration::from_millis(300);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let stale = "the type waited too long behind other UI requests; nothing was set";
    for result in [None, Some((code::STALE, stale))] {
        tokio::time::sleep(pause + Duration::from_millis(50)).await;
        let id = agent.call(type_text(w2, "x")).await;
        let (rid, _) = ui_type_of(&mut helper, w2).await;
        refocused_then(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
        his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
        tokio::time::sleep(pause + Duration::from_millis(50)).await;
        // Still the phone's one action, and not answered yet: the tap's reply comes first.
        assert_eq!(err_code(agent.ask(tap(w1, 1, 1)).await).0, code::BUSY);
        helper.assert_quiet(Duration::from_millis(100)).await;
        helper.send(type_result(rid, w2, result));
        let restore = helper.next_not_bye().await;
        assert!(
            is_focus(&restore) && restore.stream == w1,
            "no restore of his window after the cancelled type's result ({:?})",
            result.map(|r| r.0)
        );
        match (result, agent.reply(id).await) {
            (None, reply) => assert_eq!(reply, done(w2, 720, 1440)),
            (
                Some(_),
                Err(AgentError {
                    code: c,
                    retry_ms: Some(_),
                    ..
                }),
            ) => assert_eq!(c, code::STALE),
            (Some(_), reply) => panic!("not answered stale with a retry: {reply:?}"),
        }
        helper.assert_quiet(Duration::from_millis(200)).await;
        // The phone's focus counts as w1's again: his key goes without a second `focus`.
        his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
        his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
        helper.assert_quiet(Duration::from_millis(100)).await;
    }
    // The phone is free for the next action once his pause is over.
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    let id = agent.call(type_text(w2, "y")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    helper.send(type_result(rid, w2, None));
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    daemon.shutdown().await;
}

/// Fix 6 round 2 (re-review Minor 3): a type that timed out, or whose agent left, no longer
/// holds the phone, but the helper may still set the text later: its late result (nothing goes
/// to any agent) still gives his PC-focused window the phone's focus back.
#[tokio::test]
async fn a_type_result_after_its_timeout_or_its_agent_left_still_restores_his_focus() {
    let limits = limits_with(|l| {
        l.user_pause = Duration::from_millis(100);
        l.tree = Duration::from_millis(300);
    });
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // Timed out.
    let id = agent.call(type_text(w2, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    assert_eq!(err_code(agent.reply(id).await).0, code::TIMEOUT);
    helper.assert_quiet(Duration::from_millis(100)).await;
    helper.send(type_result(rid, w2, None));
    let restore = helper.next_not_bye().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "no restore after a timed-out type's late result"
    );
    helper.assert_quiet(Duration::from_millis(200)).await;
    // Its agent left.
    let mut gone = FakeAgent::connect(&daemon.sock).await;
    gone.call(type_text(w2, "y")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    drop(gone);
    // The phone is free once lanternd has seen the agent go: a tap then runs (down, up and
    // its restore of w1).
    let deadline = Instant::now() + STEP;
    while agent.ask(tap(w2, 1, 1)).await.is_err() {
        assert!(
            Instant::now() < deadline,
            "the gone agent's type held the phone"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for _ in 0..3 {
        helper.next().await;
    }
    helper.assert_quiet(Duration::from_millis(100)).await;
    helper.send(type_result(rid, w2, None));
    let restore = helper.next_not_bye().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "no restore after a gone agent's type's late result"
    );
    helper.assert_quiet(Duration::from_millis(200)).await;
    daemon.shutdown().await;
}

/// Fix 7 part C (re-review 2 Minor 1): a late type result while another agent action runs on
/// that phone sends no restore (that action owns the phone), but lanternd now counts the
/// phone's focus on the late type's window: here the running action is a long press in his
/// PC-focused window, so it restores nothing, and his next key still goes after `focus` for
/// his window.
#[tokio::test]
async fn a_late_type_result_during_another_action_makes_his_next_key_refocus() {
    let limits = limits_with(|l| {
        l.user_pause = Duration::from_millis(100);
        l.tree = Duration::from_millis(300);
    });
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w2, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w2).await;
    assert_eq!(err_code(agent.reply(id).await).0, code::TIMEOUT);
    let press = AgentCall::LongPress {
        win: w1,
        x: 1,
        y: 1,
        ms: 600,
        size: None,
    };
    let id = agent.call(press).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    helper.send(type_result(rid, w2, None));
    // No restore while the press runs: its up is the next frame.
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Up)
    );
    assert_eq!(agent.reply(id).await, done(w1, 720, 1440));
    helper.assert_quiet(Duration::from_millis(150)).await;
    // The late set may have left the phone's focus on w2: his key goes after w1's `focus`.
    refocused_then(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 6 round 1 (Important 2): the helper's `stale` (a type that waited over 1 s in its UI
/// queue sets nothing) reaches the agent as `stale` with a `retry_ms`, like `user_active`.
#[tokio::test]
async fn a_stale_type_is_answered_retryable() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w1, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    let msg = "the type waited too long behind other UI requests; nothing was set";
    helper.send(type_result(rid, w1, Some(("stale", msg))));
    let Err(AgentError {
        code: c,
        msg: m,
        retry_ms: Some(_),
    }) = agent.reply(id).await
    else {
        panic!("not answered with a retry");
    };
    assert_eq!((c.as_str(), m.as_str()), (code::STALE, msg));
    daemon.shutdown().await;
}

/// Fix 6 round 1 (Minor 1): empty text is refused `bad_request` by lanternd; nothing goes to the
/// helper (which treats an empty `ui_type` text as a protocol error that ends the session).
#[tokio::test]
async fn empty_type_text_is_refused_with_nothing_sent() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(
        err_code(agent.ask(type_text(w1, "")).await).0,
        code::BAD_REQUEST
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn type_answers_from_the_helper_pass_through() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for (code, msg) in [
        (
            code::NO_FIELD,
            "no text field has input focus in this window; tap a text field first",
        ),
        (code::NOT_APPLIED, "the field did not take the text"),
        (code::UI_IN_USE, "UI automation is in use by another tool"),
        (code::NO_CONTENT, "no window on this display yet"),
    ] {
        let id = agent.call(type_text(w1, "x")).await;
        let (rid, _) = ui_type_of(&mut helper, w1).await;
        helper.send(type_result(rid, w1, Some((code, msg))));
        assert_eq!(err_code(agent.reply(id).await), (code.into(), msg.into()));
    }
    // An error without a code is ui_unavailable.
    let id = agent.call(type_text(w1, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    let failed = Control::UiTypeResult {
        id: rid,
        win: w1,
        error: Some("broken".into()),
        code: None,
    };
    helper.send(control(0, failed));
    assert_eq!(err_code(agent.reply(id).await).0, code::UI_UNAVAILABLE);
    daemon.shutdown().await;
}

#[tokio::test]
async fn type_timeout_then_late_reply_is_dropped() {
    let limits = limits_with(|l| l.tree = Duration::from_millis(300));
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w1, "x")).await;
    let (late, _) = ui_type_of(&mut helper, w1).await;
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::TIMEOUT);
    assert!(
        msg.starts_with("the phone did not set the text within"),
        "{msg}"
    );
    helper.send(type_result(late, w1, None));
    let id = agent.call(type_text(w1, "y")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    assert_ne!(rid, late);
    helper.send(type_result(rid, w1, Some((code::NOT_APPLIED, "m"))));
    // Its own answer, not the late `done`.
    assert_eq!(err_code(agent.reply(id).await).0, code::NOT_APPLIED);
    // A result for another window of that id is not its answer either.
    let id = agent.call(type_text(w1, "z")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    helper.send(type_result(rid, w1 + 1, None));
    helper.send(type_result(rid, w1, Some((code::NO_FIELD, "m"))));
    assert_eq!(err_code(agent.reply(id).await).0, code::NO_FIELD);
    daemon.shutdown().await;
}

#[tokio::test]
async fn window_close_and_session_end_answer_a_waiting_type() {
    let (daemon, mut helper, (c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w1, "x")).await;
    ui_type_of(&mut helper, w1).await;
    drop(c1);
    assert_eq!(err_code(agent.reply(id).await).0, code::WINDOW_CLOSED);
    daemon.shutdown().await;
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(type_text(w1, "x")).await;
    ui_type_of(&mut helper, w1).await;
    let started = Instant::now();
    helper.die();
    assert_eq!(err_code(agent.reply(id).await).0, code::SESSION_ENDED);
    assert!(started.elapsed() < Duration::from_secs(1), "not at once");
    daemon.shutdown().await;
}

#[tokio::test]
async fn phone_wide_keys_are_refused() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for keycode in [26, 3] {
        let (code, msg) = err_code(agent.ask(AgentCall::Key { win: w1, keycode }).await);
        assert_eq!(code, code::REFUSED_KEY);
        assert_eq!(
            msg,
            format!("{keycode} acts on the whole phone, not the window")
        );
    }
    helper.assert_quiet(Duration::from_millis(300)).await;
    assert_eq!(
        agent
            .ask(AgentCall::Key {
                win: w1,
                keycode: 4
            })
            .await,
        done(w1, 720, 1440)
    );
    for action in [KeyAction::Down, KeyAction::Up] {
        let f = helper.next().await;
        assert_eq!(f.stream, w1);
        assert_eq!(
            event(&f),
            Some(InputEvent::Key {
                action,
                keycode: 4,
                meta: 0,
                repeat: 0
            })
        );
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn agent_action_restores_his_window_focus() {
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Up)
    );
    let restore = helper.next().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "his window's focus back"
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
    // No PC-focused window: nothing after the up.
    let (daemon, mut helper, _one, (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    helper.next().await;
    helper.next().await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// Fix 4 group B: an agent's open moves the phone's focus to its display (Android focuses the
/// launched app; the agent window's map-time `focus`). When his window of that phone holds the
/// PC focus, lanternd sends `focus` for his window after the agent's `opened`, and again after
/// the agent window's map-time enter/leave (KWin's script handed the PC focus back): his
/// window's `focus` is the last one the helper sees.
#[tokio::test]
async fn agent_open_gives_the_phones_focus_back_to_his_window() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let focus = || Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened {
            win: wa,
            reused: false
        })
    );
    let back = helper.next().await;
    assert!(
        is_focus(&back) && back.stream == w1,
        "his window's focus after the agent's opened"
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    // The agent window maps: KWin's enter (forwarded), the script's hand-back (its leave).
    his_frame(&mut ca, &mut helper, control(wa, focus())).await;
    send(&mut ca, &control(wa, Control::Blur)).await;
    let back = helper.next().await;
    assert!(
        is_focus(&back) && back.stream == w1,
        "his window's focus after the agent window's hand-back"
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    // Never the PC's focus: his window's client got nothing from either focus-back.
    assert_quiet_client(&mut c1).await;
    // His typing in his window goes straight on (the phone's focus is his window's already).
    let key = his_key(w1, KeyAction::Down);
    his_frame(&mut c1, &mut helper, key).await;
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 6 round 2 (re-review Minor 2): the agent window's map-time hand-back while a type is
/// pending sends no focus-back (it would race the set); the type's restore after its result
/// gives his window (the one the hand-back made focused again) the phone's focus.
#[tokio::test]
async fn agent_window_hand_back_waits_for_a_pending_type() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let focus = || Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened {
            win: wa,
            reused: false
        })
    );
    let back = helper.next().await;
    assert!(
        is_focus(&back) && back.stream == w1,
        "his window's focus after the agent's opened"
    );
    // A type in the agent window, then its map-time enter and the script's hand-back (leave).
    let id = agent.call(type_text(wa, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, wa).await;
    his_frame(&mut ca, &mut helper, control(wa, focus())).await;
    send(&mut ca, &control(wa, Control::Blur)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    helper.send(type_result(rid, wa, None));
    let restore = helper.next_not_bye().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "the type's restore of his window after the hand-back"
    );
    assert_eq!(agent.reply(id).await, done(wa, 720, 1440));
    helper.assert_quiet(Duration::from_millis(200)).await;
    // His typing in his window goes straight on.
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// One map-time keyboard event of fix 5's interleavings: his window's (KWin's leave at the
/// agent window's activation, its enter at the script's hand-back) or the agent window's.
#[derive(Debug, Clone, Copy)]
enum MapEvent {
    HisBlur,
    HisFocus,
    AgentFocus,
    AgentBlur,
}

/// Fix 5 (a): at the agent window's map, KWin's activation and the script's hand-back give his
/// window a leave and an enter and the agent window an enter and a leave: four frames on two
/// connections, in any interleaving that keeps each window's own order. Whatever order lanternd
/// reads them in, the last `focus` the helper sees is his window's, and lanternd still counts
/// his window as the PC-focused one (an agent's tap afterwards restores it). Before fix 5, his
/// enter disarmed the hand-back, so the order his-leave, his-enter, agent-enter, agent-leave
/// left the phone on the agent's display and lanternd with no focused window (W34's runs on
/// `f47bbcd`: `restore=""` in the journal exactly where the phone's focus moved).
#[tokio::test]
async fn agent_map_events_in_any_order_leave_the_phones_focus_with_his_window() {
    use MapEvent::*;
    let orders: [[MapEvent; 4]; 6] = [
        [AgentFocus, AgentBlur, HisBlur, HisFocus],
        [AgentFocus, HisBlur, AgentBlur, HisFocus],
        [AgentFocus, HisBlur, HisFocus, AgentBlur],
        [HisBlur, AgentFocus, AgentBlur, HisFocus],
        [HisBlur, AgentFocus, HisFocus, AgentBlur],
        [HisBlur, HisFocus, AgentFocus, AgentBlur],
    ];
    let focus = || Control::Focus {
        activation_token: None,
    };
    for order in orders {
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        his_frame(&mut c1, &mut helper, control(w1, focus())).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(open_app(TWO, None)).await;
        opens_until(&opens, 1).await;
        let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
        agent.reply(id).await.unwrap();
        let back = helper.next().await;
        assert!(
            is_focus(&back) && back.stream == w1,
            "{order:?}: after opened"
        );
        for event in order {
            match event {
                HisBlur => send(&mut c1, &control(w1, Control::Blur)).await,
                HisFocus => send(&mut c1, &control(w1, focus())).await,
                AgentFocus => send(&mut ca, &control(wa, focus())).await,
                AgentBlur => send(&mut ca, &control(wa, Control::Blur)).await,
            }
            // The hub has read it before the next one is sent (an answered call comes after).
            agent.ask(list_windows()).await.unwrap();
        }
        let frames = helper.drain().await;
        let last = frames.iter().rev().find(|f| is_focus(f));
        assert_eq!(
            last.map(|f| f.stream),
            Some(w1),
            "{order:?}: the phone's last focus ({} frames)",
            frames.len()
        );
        // lanternd still counts his window as the PC-focused one: an agent action restores it.
        assert_eq!(agent.ask(tap(wa, 1, 1)).await, done(wa, 720, 1440));
        helper.next().await;
        helper.next().await;
        let restore = helper.next().await;
        assert!(
            is_focus(&restore) && restore.stream == w1,
            "{order:?}: the tap's restore"
        );
        helper.assert_quiet(Duration::from_millis(100)).await;
        daemon.shutdown().await;
    }
}

/// Fix 5 round 1 (amendment 20's cost, pinned): the agent window never sent its map-time
/// enter/leave, only his window did (blur, focus). The hand-back stays armed through his enter;
/// when he later focuses the agent window without giving it input (Alt-Tab) and leaves it for
/// another program, its leave hands the phone's focus back to his window and lanternd counts his
/// window focused although KWin's active window is the other program: an agent's tap then
/// restores his window. A change of this documented behaviour must be deliberate.
#[tokio::test]
async fn armed_hand_back_without_the_agent_windows_map_events_counts_his_window_focused() {
    let focus = || Control::Focus {
        activation_token: None,
    };
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    agent.reply(id).await.unwrap();
    let back = helper.next().await;
    assert!(is_focus(&back) && back.stream == w1, "after opened");
    // Only his window's map-time leave and enter.
    send(&mut c1, &control(w1, Control::Blur)).await;
    agent.ask(list_windows()).await.unwrap();
    send(&mut c1, &control(w1, focus())).await;
    agent.ask(list_windows()).await.unwrap();
    helper.drain().await;
    // Later: he Alt-Tabs to the agent window (no input in it), then to another program.
    send(&mut ca, &control(wa, focus())).await;
    agent.ask(list_windows()).await.unwrap();
    send(&mut ca, &control(wa, Control::Blur)).await;
    agent.ask(list_windows()).await.unwrap();
    let frames = helper.drain().await;
    let focuses: Vec<u32> = frames
        .iter()
        .filter(|f| is_focus(f))
        .map(|f| f.stream)
        .collect();
    assert_eq!(
        focuses,
        vec![wa, w1],
        "the agent window's focus, then the armed hand-back to his window"
    );
    // lanternd counts his window focused: the agent's tap restores it.
    assert_eq!(agent.ask(tap(wa, 1, 1)).await, done(wa, 720, 1440));
    helper.next().await;
    helper.next().await;
    let restore = helper.next().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "the tap's restore goes to his window"
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 4 group B: no extra `focus` when no Lantern window of that phone has the PC focus (the
/// phone's focus may stay on the agent's display), and none for his own opens.
#[tokio::test]
async fn agent_open_without_his_focused_window_and_his_open_send_no_focus() {
    let focus = || Control::Focus {
        activation_token: None,
    };
    // His window lost the PC focus (another program has it).
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    send(&mut c1, &control(w1, Control::Blur)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // The blur reached the hub before the open (an answered call comes after it).
    agent.ask(list_windows()).await.unwrap();
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    agent.reply(id).await.unwrap();
    his_frame(&mut ca, &mut helper, control(wa, focus())).await;
    send(&mut ca, &control(wa, Control::Blur)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
    // His own open while his window has the PC focus: nothing but his new window's own focus.
    let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let (mut c2, w2) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    his_frame(&mut c2, &mut helper, control(w2, focus())).await;
    send(&mut c2, &control(w2, Control::Blur)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// Fix 4 groups A+B: the agent's open the lock blocked, reopened after the unlock, is an agent's
/// open too: its `opened` gives the phone's focus back to his focused window.
#[tokio::test]
async fn agents_reopen_after_the_unlock_gives_the_focus_back_too() {
    let (events, _events_rx) = mpsc::unbounded_channel();
    let (daemon, mut helper, opens) =
        rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (_blocked, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    helper.send(control(
        win,
        Control::Closed {
            reason: CloseReason::Error,
        },
    ));
    assert_eq!(err_code(agent.reply(id).await).0, code::LOCKED);
    helper.send(control(0, Control::Unlocked));
    assert!(opens_until(&opens, 2).await[1].4, "reopened as the agent's");
    // No agent waits for the reopened window; it is still the agent's open.
    let (_ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    assert_ne!(wa, win);
    let back = helper.next().await;
    assert!(
        is_focus(&back) && back.stream == w1,
        "his window's focus after the reopened agent window's opened"
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// Fix 4 round 1 (M5): his PC-focused window is on ANOTHER phone: an agent's open on `dev`
/// sends no `focus` to either phone (the map-time enter/leave included), and his window's
/// client gets nothing.
#[tokio::test]
async fn agent_open_with_his_focused_window_on_another_phone_sends_no_focus() {
    let focus = || Control::Focus {
        activation_token: None,
    };
    let pids = AgentPids::new();
    let (parts, opens) = agent_parts(AgentLimits::default(), &pids);
    let (daemon, mut dev, mut b) = two_phones(parts).await;
    let (mut cb, wb) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    his_frame(&mut cb, &mut b, control(wb, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    assert!(opens_until(&opens, 1).await[0].4);
    let (mut ca, wa) = open_window_on(&daemon.sock, &mut dev, TWO, "dev").await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened {
            win: wa,
            reused: false
        })
    );
    his_frame(&mut ca, &mut dev, control(wa, focus())).await;
    send(&mut ca, &control(wa, Control::Blur)).await;
    dev.assert_quiet(Duration::from_millis(300)).await;
    b.assert_quiet(Duration::from_millis(100)).await;
    assert_quiet_client(&mut cb).await;
    daemon.shutdown().await;
}

/// Fix 4 round 1 (M1): an agent window's `opened` while another agent's action runs on that
/// phone sends no focus-back (it would cut into the action): the action's own restore gives his
/// window the phone's focus at its end. (A type gets the same: see
/// `agent_open_sends_no_focus_back_while_a_type_is_pending`.)
#[tokio::test]
async fn agent_open_sends_no_focus_back_while_an_action_runs() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let (_c2, w2) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let mut presser = FakeAgent::connect(&daemon.sock).await;
    let mut opener = FakeAgent::connect(&daemon.sock).await;
    let open_id = opener.call(open_app(THREE, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = start_window(&daemon.sock, &mut helper, THREE, 0).await;
    let press = AgentCall::LongPress {
        win: w2,
        x: 10,
        y: 10,
        ms: 800,
        size: None,
    };
    let id = presser.call(press).await;
    let down = helper.next().await;
    assert!(
        ptr(&down).map(|p| p.0) == Some(PointerAction::Down) && down.stream == w2,
        "the press's down first"
    );
    // The agent's window opens while the press is held.
    helper.send(opened(wa, 720, 1440));
    assert_eq!(recv(&mut ca).await, Some(opened(wa, 720, 1440)));
    assert_eq!(
        opener.reply(open_id).await,
        Ok(AgentResult::Opened {
            win: wa,
            reused: false
        })
    );
    let next = helper.next().await;
    assert!(
        ptr(&next).map(|p| p.0) == Some(PointerAction::Up) && next.stream == w2,
        "the focus-back cut into the press (focus: {}, stream {})",
        is_focus(&next),
        next.stream
    );
    let restore = helper.next().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "the press's restore"
    );
    assert_eq!(presser.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

/// Fix 4 round 1 (M2): the unlock's reopen of an agent's blocked open, when a window of that
/// app on that phone is open by then, reuses it as `open_app` does: no spawn, nothing to that
/// window.
#[tokio::test]
async fn agents_reopen_reuses_an_open_window_of_its_app() {
    let (events, _events_rx) = mpsc::unbounded_channel();
    let (daemon, mut helper, opens) =
        rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut blocked, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    helper.send(control(
        win,
        Control::Closed {
            reason: CloseReason::Error,
        },
    ));
    assert_eq!(err_code(agent.reply(id).await).0, code::LOCKED);
    drain_to_eof(&mut blocked).await;
    daemon.pids().his_turn();
    // His window of the app is open by the unlock.
    let (mut his, w) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    assert_ne!(w, win);
    helper.send(control(0, Control::Unlocked));
    // The unlock is handled (an answered call after it), then the run loop's turn.
    agent.ask(list_windows()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        opens.lock().unwrap().len(),
        1,
        "the agent's app was spawned again"
    );
    assert_quiet_client(&mut his).await;
    daemon.shutdown().await;
}

/// Fix 4 round 1 (M3): his window that claims the app while an agent's spawn of it is in
/// flight is his (its connection's pid is not the agent's spawn): no focus-back at its
/// `opened`, and when the lock blocks it, the unlock prompt reopens it as his.
#[tokio::test]
async fn his_window_claiming_during_an_agents_spawn_is_his() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    daemon.pids().spawning_as(OTHER_PID);
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    // His click on the app connects before the agent's spawn does.
    let (_c2, w2) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    assert_eq!(
        agent.reply(id).await,
        Ok(AgentResult::Opened {
            win: w2,
            reused: false
        })
    );
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;

    use lantern::unlock::LockEvent;
    let (events, mut events_rx) = mpsc::unbounded_channel();
    let (daemon, mut helper, opens) =
        rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    daemon.pids().spawning_as(OTHER_PID);
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (_his, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    assert_eq!(err_code(agent.reply(id).await).0, code::LOCKED);
    helper.send(control(0, Control::Unlocked));
    let deadline = Instant::now() + STEP;
    let apps = loop {
        match events_rx.try_recv() {
            Ok(LockEvent::Reopen { apps, .. }) => break apps,
            Ok(_) => {}
            Err(_) => {
                assert!(
                    Instant::now() < deadline,
                    "his blocked open was not reopened as his"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    };
    assert_eq!(apps, [(TWO.to_owned(), 0)]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(opens.lock().unwrap().len(), 1, "reopened as an agent's");
    daemon.shutdown().await;
}

/// Fix 4 round 1 (M3): an agent's window whose agent stopped waiting before the lock's error
/// (its open timed out) is still the agent's spawn: the unlock reopens it as an agent's.
#[tokio::test]
async fn agents_open_whose_agent_left_before_the_lock_error_reopens_as_an_agents() {
    use lantern::unlock::LockEvent;
    let (events, mut events_rx) = mpsc::unbounded_channel();
    let limits = limits_with(|l| l.open = Duration::from_millis(300));
    let (daemon, mut helper, opens) = rig_with(limits, |p| p.lock_events = Some(events)).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Open,
        },
    ));
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (_agents, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
    assert_eq!(err_code(agent.reply(id).await).0, code::TIMEOUT);
    drop(agent);
    helper.send(control(win, Control::error("Lantern test: keyguard")));
    helper.send(control(0, Control::Unlocked));
    let seen = opens_until(&opens, 2).await;
    assert_eq!(
        seen[1],
        ("dev".into(), TWO.into(), 0, None, true),
        "reopened as his"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    while let Ok(event) = events_rx.try_recv() {
        assert!(
            !matches!(event, LockEvent::Reopen { .. }),
            "the prompt reopens the agent's app"
        );
    }
    daemon.shutdown().await;
}

/// Fix 4 group B: the hand-back is the agent window's map-time leave only. Without Lantern's
/// KWin script the agent's window keeps the PC focus; his click in it then disarms the
/// hand-back, and its later leave sends nothing.
#[tokio::test]
async fn his_input_in_the_agent_window_disarms_the_hand_back() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let focus = || Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(TWO, None)).await;
    opens_until(&opens, 1).await;
    let (mut ca, wa) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    agent.reply(id).await.unwrap();
    let back = helper.next().await;
    assert!(is_focus(&back) && back.stream == w1);
    his_frame(&mut ca, &mut helper, control(wa, focus())).await;
    his_frame(&mut ca, &mut helper, his(wa, PointerAction::Down)).await;
    his_frame(&mut ca, &mut helper, his(wa, PointerAction::Up)).await;
    send(&mut ca, &control(wa, Control::Blur)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// Amendment 21: `type_text` needs no Lantern keyboard; his pause, the phone's lock and the size
/// limit still refuse it, with nothing sent to the helper.
#[tokio::test]
async fn type_is_refused_while_he_is_active_or_locked_and_needs_no_keyboard() {
    let pause = Duration::from_millis(600);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), _two) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // No companion state at all (and then the keyboard switched off): typing still works.
    let id = agent.call(type_text(w1, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    helper.send(type_result(rid, w1, None));
    assert_eq!(agent.reply(id).await, done(w1, 720, 1440));
    helper.send(companion_ready(Some("keyboard off in Lantern settings")));
    sync(&mut agent, &mut helper, w1).await;
    let id = agent.call(type_text(w1, "x")).await;
    let (rid, _) = ui_type_of(&mut helper, w1).await;
    helper.send(type_result(rid, w1, None));
    assert_eq!(agent.reply(id).await, done(w1, 720, 1440));
    let long = "a".repeat(MAX_IME_TEXT + 1);
    assert_eq!(
        err_code(agent.ask(type_text(w1, &long)).await).0,
        code::BAD_REQUEST
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    // His input in his window: refused with the time left, nothing sent.
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Up)).await;
    let refused = agent.ask(type_text(w1, "x")).await;
    let Err(AgentError {
        code: c,
        retry_ms: Some(retry),
        ..
    }) = refused
    else {
        panic!("not refused with a retry");
    };
    assert_eq!(c, code::USER_ACTIVE);
    assert!(retry <= pause.as_millis() as u64, "{retry}");
    helper.assert_quiet(Duration::from_millis(100)).await;
    tokio::time::sleep(pause).await;
    helper.send(control(
        0,
        Control::Locked {
            reason: LockReason::Clipboard,
        },
    ));
    sync(&mut agent, &mut helper, w1).await;
    assert_eq!(
        err_code(agent.ask(type_text(w1, "x")).await).0,
        code::LOCKED
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn host_only_agent_frames_never_reach_a_helper() {
    use clip_and_notifs::*;
    use lantern_proto::{LockRead, UnlockOutcome};
    let mut prompt = None;
    let (daemon, mut helper, opens) = rig_with(AgentLimits::default(), |p| {
        prompt = Some(unlock_phone::with_prompt(p))
    })
    .await;
    let _prompt = prompt;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let mut seen = Vec::new();
    let id = agent.call(open_app(SETTINGS, None)).await;
    opens_until(&opens, 1).await;
    let (mut client, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
    seen.push(open(SETTINGS, 0, None)); // the Open start_window checked
    helper.send(opened(win, 720, 1440));
    assert!(agent.reply(id).await.is_ok());
    helper.send(companion_ready(None));
    let read = agent.call(AgentCall::ReadTree { win }).await;
    let f = helper.next().await;
    seen.push(f.clone());
    let rid = match decode(&f) {
        Control::UiTree { id, .. } => id,
        _ => panic!("no ui_tree"),
    };
    helper.send(golden_tree(rid, win));
    assert!(agent.reply(read).await.is_ok());
    let shot = agent.call(AgentCall::Screenshot { win }).await;
    // The opened and the shot reach the window.
    assert!(matches!(
        recv(&mut client).await.map(|f| decode(&f)),
        Some(Control::Opened { .. })
    ));
    let rid = shot_id(&mut client, win).await;
    send(&mut client, &shot_result(win, rid, PNG_1X1)).await;
    assert!(agent.reply(shot).await.is_ok());
    // Plan 8b: the unlock's lock read, both clipboard calls and a notification's open.
    let id = agent.call(unlock_phone::unlock("dev")).await;
    let f = helper.next().await;
    seen.push(f.clone());
    let Control::LockQuery { id: rid } = decode(&f) else {
        panic!("no lock_query");
    };
    helper.send(unlock_phone::lock_state(rid, LockRead::Unlocked));
    assert_eq!(
        agent.reply(id).await,
        unlock_phone::unlock_result(UnlockOutcome::AlreadyUnlocked, None)
    );
    for call in [read_clip("dev"), write_clip("dev", "Lantern test")] {
        let id = agent.call(call).await;
        let f = helper.next().await;
        seen.push(f.clone());
        let rid = match decode(&f) {
            Control::ClipRead { id } | Control::ClipWrite { id, .. } => id,
            _ => panic!("no clip_read or clip_write"),
        };
        helper.send(clip_result(rid, None, false, None));
        assert!(agent.reply(id).await.is_ok());
    }
    helper.send(notif(K1, SETTINGS, "Lantern test", "open", 1));
    notifs_matching(&mut agent, |l| l.len() == 1).await;
    assert!(agent.ask(open_notif(K1)).await.is_ok());
    seen.push(helper.next().await);
    for call in [
        tap(win, 1, 1),
        AgentCall::Key { win, keycode: 4 },
        type_text(win, "x"),
        AgentCall::Scroll {
            win,
            x: 1,
            y: 1,
            dx: 0,
            dy: 1,
            size: None,
        },
        AgentCall::Swipe {
            win,
            x1: 1,
            y1: 1,
            x2: 100,
            y2: 100,
            ms: 50,
            size: None,
        },
        AgentCall::CloseWindow { win },
    ] {
        let id = agent.call(call).await;
        let frames = helper.drain().await;
        // A type holds the phone until the helper answers it (fix 6 round 1): answer it.
        for f in frames.iter().filter(|f| f.kind == Kind::Control) {
            if let Control::UiType { id: rid, .. } = decode(f) {
                helper.send(type_result(rid, win, None));
            }
        }
        seen.extend(frames);
        // Each action is done (the close waits for a `closed` nobody sends).
        if let Ok(reply) = timeout(Duration::from_millis(100), agent.reply(id)).await {
            assert!(matches!(reply, Ok(AgentResult::Done { .. })));
        }
    }
    assert!(seen.len() > 8, "too few frames seen: {}", seen.len());
    let mut typed = false;
    for f in &seen {
        match f.kind {
            Kind::Input => {}
            Kind::Control => {
                let json: serde_json::Value = serde_json::from_slice(&f.payload).unwrap();
                let t = json["t"].as_str().unwrap().to_owned();
                assert!(
                    [
                        "open",
                        "focus",
                        "close",
                        "ui_tree",
                        "ui_type",
                        "lock_query",
                        "clip_read",
                        "clip_write",
                        "notif_open"
                    ]
                    .contains(&t.as_str()),
                    "the helper got {t}"
                );
                typed |= t == "ui_type";
            }
            Kind::Video => panic!("the helper got video"),
            Kind::Audio => panic!("the helper got audio"),
        }
    }
    assert!(typed, "type_text sent no ui_type");
    for t in ["lock_query", "clip_read", "clip_write", "notif_open"] {
        assert!(
            seen.iter().any(|f| f.kind == Kind::Control
                && serde_json::from_slice::<serde_json::Value>(&f.payload).unwrap()["t"] == t),
            "no {t} seen"
        );
    }
    daemon.shutdown().await;
}

// Task 4 review carry-overs.

#[tokio::test]
async fn open_whose_window_goes_before_opened_is_window_closed() {
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(open_app(SETTINGS, None)).await;
    opens_until(&opens, 1).await;
    let (client, _win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
    drop(client);
    assert_eq!(err_code(agent.reply(id).await).0, code::WINDOW_CLOSED);
    daemon.shutdown().await;
}

#[tokio::test]
async fn close_limit_passing_is_timeout() {
    let limits = limits_with(|l| l.close = Duration::from_millis(300));
    let (daemon, mut helper, _) = rig(limits).await;
    let (_client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (1280, 800)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::CloseWindow { win }).await;
    assert_eq!(decode(&helper.next().await), Control::Close);
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::TIMEOUT);
    assert_eq!(msg, "the window did not close within 300 ms");
    daemon.shutdown().await;
}

#[tokio::test]
async fn no_opener_is_open_failed() {
    let (daemon, _helper, _) = rig_with(AgentLimits::default(), |p| p.opener = None).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let (code, msg) = err_code(agent.ask(open_app(SETTINGS, None)).await);
    assert_eq!(code, code::OPEN_FAILED);
    assert_eq!(msg, "Lantern can't open windows here");
    daemon.shutdown().await;
}

/// Decision 8: `open_app`, `close_window` and `disconnect_phone` wait too; `connect_phone` and
/// the reads do not.
#[tokio::test]
async fn his_input_pauses_open_close_and_disconnect() {
    let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
    let (daemon, mut helper, opens) = rig(limits).await;
    let (mut client, win) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    his_frame(&mut client, &mut helper, his(win, PointerAction::Down)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    for call in [
        open_app("com.example.a", None),
        AgentCall::CloseWindow { win },
        AgentCall::Disconnect {
            serial: "dev".into(),
        },
    ] {
        assert_eq!(err_code(agent.ask(call).await).0, code::USER_ACTIVE);
    }
    helper.assert_quiet(Duration::from_millis(300)).await;
    assert!(opens.lock().unwrap().is_empty(), "the opener was asked");
    assert_eq!(
        agent
            .ask(AgentCall::Connect {
                serial: "dev".into()
            })
            .await,
        Ok(AgentResult::Queued)
    );
    assert!(agent.ask(list_windows()).await.is_ok());
    daemon.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Fix round 1.

/// I-A: the restore goes to the window that has the PC focus when the action ends.
#[tokio::test]
async fn restore_follows_his_focus_change_mid_action() {
    let focus = || Control::Focus {
        activation_token: None,
    };
    let press = |win| AgentCall::LongPress {
        win,
        x: 1,
        y: 1,
        ms: 500,
        size: None,
    };
    // He focuses w2 itself mid-press: nothing goes to w1 after the up.
    let (daemon, mut helper, (mut c1, w1), (mut c2, w2)) =
        two_windows(AgentLimits::default()).await;
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(press(w2)).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    his_frame(&mut c2, &mut helper, control(w2, focus())).await;
    let up = helper.next().await;
    assert_eq!(
        (up.stream, ptr(&up).map(|p| p.0)),
        (w2, Some(PointerAction::Up))
    );
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;

    // Focus moves from w1 to w3 mid-press: the restore goes to w3.
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let (mut c3, w3) = open_window(
        &daemon.sock,
        &mut helper,
        "com.example.three",
        0,
        (720, 1440),
    )
    .await;
    his_frame(&mut c1, &mut helper, control(w1, focus())).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(press(w2)).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    his_frame(&mut c3, &mut helper, control(w3, focus())).await;
    let up = helper.next().await;
    assert_eq!(
        (up.stream, ptr(&up).map(|p| p.0)),
        (w2, Some(PointerAction::Up))
    );
    let restore = helper.next().await;
    assert!(is_focus(&restore), "no restore after the up");
    assert_eq!(restore.stream, w3, "the restore went to the window he left");
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(300)).await;
    // He blurs to a non-Lantern window mid-press: no restore at all.
    let id = agent.call(press(w2)).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    send(&mut c3, &control(w3, Control::Blur)).await;
    // The blur is host-only: a tree read that the hub handles after it is the sync point.
    let read = agent.call(AgentCall::ReadTree { win: w1 }).await;
    let rid = ui_tree_id(&mut helper, w1).await;
    helper.send(golden_tree(rid, w1));
    assert!(agent.reply(read).await.is_ok());
    let up = helper.next().await;
    assert_eq!(ptr(&up).map(|p| p.0), Some(PointerAction::Up));
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// A5: `Done` carries the window's size when the action ends.
#[tokio::test]
async fn done_carries_the_current_size() {
    let (daemon, mut helper, (mut c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let press = AgentCall::LongPress {
        win: w1,
        x: 1,
        y: 1,
        ms: 300,
        size: None,
    };
    let id = agent.call(press).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    let resized = control(w1, Control::Resized { w: 1000, h: 1000 });
    helper.send(resized.clone());
    assert_eq!(recv(&mut c1).await, Some(resized));
    assert_eq!(agent.reply(id).await, done(w1, 1000, 1000));
    daemon.shutdown().await;
}

/// B4: a picture over the cap is answered `too_large`; the agent stays connected.
#[tokio::test]
async fn oversize_screenshot_is_too_large() {
    let (daemon, _helper, (mut c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let id = agent.call(AgentCall::Screenshot { win: w1 }).await;
    let rid = shot_id(&mut c1, w1).await;
    let over = "A".repeat(lantern_proto::MAX_SHOT_PNG.div_ceil(3) * 4 + 1);
    send(&mut c1, &shot_result(w1, rid, &over)).await;
    let (code, msg) = err_code(agent.reply(id).await);
    assert_eq!(code, code::TOO_LARGE);
    assert_eq!(msg, "the window sent a picture over the limit");
    assert!(
        agent.ask(list_windows()).await.is_ok(),
        "the agent was dropped"
    );
    daemon.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Final fix wave: F1 (his held input keeps the phone busy), S1/D1 (his typing goes to his
// window after any agent action).

/// His key event (keycode 29) on window `win`.
fn his_key(win: u32, action: KeyAction) -> Frame {
    input(
        win,
        InputEvent::Key {
            action,
            keycode: 29,
            meta: 0,
            repeat: 0,
        },
    )
}

/// F1: a pointer (or key) he holds still keeps the phone paused past the pause, with the whole
/// pause as `retry_ms`; the pause runs again from his up.
#[tokio::test]
async fn his_held_pointer_keeps_the_phone_paused() {
    let pause = Duration::from_millis(500);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // The key first: after the first round's tap on w2, his key on w1 would get a `focus`
    // for w1 first (S1); a pointer down needs none.
    let held = [
        (
            his_key(w1, KeyAction::Down),
            his_key(w1, KeyAction::Up),
            "key",
        ),
        (
            his(w1, PointerAction::Down),
            his(w1, PointerAction::Up),
            "pointer",
        ),
    ];
    for (down, up, what) in held {
        his_frame(&mut c1, &mut helper, down).await;
        tokio::time::sleep(pause * 2).await;
        match agent.ask(tap(w2, 1, 1)).await {
            Err(AgentError { code, retry_ms, .. }) => {
                assert_eq!(code, code::USER_ACTIVE, "{what}");
                assert_eq!(retry_ms, Some(500), "{what}: retry_ms is the pause");
            }
            Ok(_) => panic!("{what}: a tap went through while he held it"),
        }
        helper.assert_quiet(Duration::from_millis(100)).await;
        his_frame(&mut c1, &mut helper, up).await;
        let up_at = Instant::now();
        assert_eq!(
            err_code(agent.ask(tap(w2, 1, 1)).await).0,
            code::USER_ACTIVE,
            "{what}: the pause runs from the up"
        );
        tokio::time::sleep_until(up_at + pause + Duration::from_millis(50)).await;
        assert_eq!(
            agent.ask(tap(w2, 1, 1)).await,
            done(w2, 720, 1440),
            "{what}"
        );
        assert_eq!(
            ptr(&helper.next().await).map(|p| p.0),
            Some(PointerAction::Down)
        );
        assert_eq!(
            ptr(&helper.next().await).map(|p| p.0),
            Some(PointerAction::Up)
        );
    }
    daemon.shutdown().await;
}

/// F1: what he held in a window that is released no longer pauses the phone.
#[tokio::test]
async fn his_held_pointer_ends_with_its_window() {
    let pause = Duration::from_millis(300);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
    drop(c1);
    let close = helper.next().await;
    assert_eq!(
        (close.stream, decode(&close)),
        (w1, Control::Close),
        "the window was not released"
    );
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    daemon.shutdown().await;
}

/// F1: what he held on a phone whose session ended no longer pauses it in the next session.
#[tokio::test]
async fn his_held_pointer_ends_with_the_session() {
    let pause = Duration::from_millis(300);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, _) = rig(limits).await;
    let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
    helper.die();
    helper.next_session().await;
    assert_eof(&mut c1).await;
    let (_c2, w2) = open_window(&daemon.sock, &mut helper, TWO, 0, (720, 1440)).await;
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    daemon.shutdown().await;
}

/// F1: a pointer he holds on one phone does not pause another.
#[tokio::test]
async fn his_held_pointer_pauses_only_its_phone() {
    let pause = Duration::from_millis(300);
    let parts = Parts {
        agent_limits: limits_with(|l| l.user_pause = pause),
        ..Default::default()
    };
    let (daemon, mut dev, mut b) = two_phones(parts).await;
    let (mut on_dev, w_dev) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
    let (_on_b, w_b) = open_window_on(&daemon.sock, &mut b, SETTINGS, "b").await;
    his_frame(&mut on_dev, &mut dev, his(w_dev, PointerAction::Down)).await;
    tokio::time::sleep(pause * 2).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w_b, 1, 1)).await, done(w_b, 1280, 800));
    assert_eq!(
        err_code(agent.ask(tap(w_dev, 1, 1)).await).0,
        code::USER_ACTIVE
    );
    daemon.shutdown().await;
}

/// He has the PC focus on w1; an agent's 2000 ms long press on w2 has pressed (the phone's
/// focus is on w2 now).
async fn pressing_w2_while_w1_has_focus(
    limits: AgentLimits,
) -> (
    Daemon,
    FakeHelper,
    FakeAgent,
    u64,
    (UnixStream, u32),
    (UnixStream, u32),
) {
    let (daemon, mut helper, (mut c1, w1), (c2, w2)) = two_windows(limits).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    let press = AgentCall::LongPress {
        win: w2,
        x: 360,
        y: 720,
        ms: 2000,
        size: None,
    };
    let id = agent.call(press).await;
    let down = helper.next().await;
    assert_eq!(
        (down.stream, ptr(&down).map(|p| p.0)),
        (w2, Some(PointerAction::Down))
    );
    (daemon, helper, agent, id, (c1, w1), (c2, w2))
}

/// His `frame` on `win`: the helper gets `focus` for `win` and then the frame, nothing else.
async fn refocused_then(client: &mut UnixStream, helper: &mut FakeHelper, frame: Frame) {
    let win = frame.stream;
    send(client, &frame).await;
    let first = helper.next().await;
    assert!(
        is_focus(&first) && first.stream == win,
        "his frame went to the phone without its window's focus first"
    );
    assert_eq!(helper.next().await, frame);
}

fn is_cancel_on(f: &Frame, win: u32) -> bool {
    f.stream == win && matches!(ptr(f), Some((PointerAction::Cancel, 1, ..)))
}

/// S1/D1: his key in his window w1 stops an agent's press on w2: the cancel, then `focus` for
/// w1, then his key; his next key needs no second focus.
#[tokio::test]
async fn his_key_after_a_stopped_action_refocuses_his_window() {
    let limits = limits_with(|l| l.user_pause = Duration::from_millis(1));
    let (daemon, mut helper, mut agent, id, (mut c1, w1), (_c2, w2)) =
        pressing_w2_while_w1_has_focus(limits).await;
    send(&mut c1, &his_key(w1, KeyAction::Down)).await;
    assert!(is_cancel_on(&helper.next().await, w2), "no cancel first");
    let focus = helper.next().await;
    assert!(
        is_focus(&focus) && focus.stream == w1,
        "his key before his window's focus"
    );
    assert_eq!(helper.next().await, his_key(w1, KeyAction::Down));
    assert_eq!(err_code(agent.reply(id).await).0, code::USER_ACTIVE);
    // The phone's focus is on w1 now: no second focus.
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// S1/D1: after an action stopped because its agent went (scroll) or by its deadline (ime),
/// his input in w1 gets `focus` for w1 first.
#[tokio::test]
async fn his_input_after_an_agent_gone_or_deadline_refocuses_his_window() {
    // The agent goes: the cancel, then on his scroll `focus` for w1 first.
    let (daemon, mut helper, agent, _id, (mut c1, w1), (_c2, w2)) =
        pressing_w2_while_w1_has_focus(AgentLimits::default()).await;
    drop(agent);
    assert!(is_cancel_on(&helper.next().await, w2), "no cancel");
    let scroll = InputEvent::Scroll {
        x: 0.5,
        y: 0.5,
        h: 0.0,
        v: 1.0,
    };
    refocused_then(&mut c1, &mut helper, input(w1, scroll)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
    // The deadline: the cancel, then on his ime `focus` for w1 first.
    let limits = limits_with(|l| l.act_deadline = Some(Duration::from_millis(300)));
    let (daemon, mut helper, mut agent, id, (mut c1, w1), (_c2, w2)) =
        pressing_w2_while_w1_has_focus(limits).await;
    assert_eq!(err_code(agent.reply(id).await).0, code::TIMEOUT);
    assert!(is_cancel_on(&helper.next().await, w2), "no cancel");
    let ime = Control::Ime {
        op: ImeOp::Commit,
        text: "a".into(),
    };
    refocused_then(&mut c1, &mut helper, control(w1, ime)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// S1: no extra `focus` when the phone's focus is already on his window (the agent's restore
/// put it there, or he never left it).
#[tokio::test]
async fn his_key_sends_no_focus_when_the_phone_focus_is_his() {
    let pause = Duration::from_millis(100);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Up)).await;
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Up)
    );
    let restore = helper.next().await;
    assert!(is_focus(&restore) && restore.stream == w1, "no restore");
    his_frame(&mut c1, &mut helper, his_key(w1, KeyAction::Down)).await;
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

// Residual rulings R-A (FC-N1) and R-B (FC-N2).

/// R-A: a hover scroll over w2 while w1 has the PC focus (the wheel goes to the window under the
/// cursor) sends no `focus` for w2, and his next key on w1 sends no `focus` either.
#[tokio::test]
async fn a_hover_scroll_on_an_unfocused_window_sends_no_focus() {
    let (daemon, mut helper, (mut c1, w1), (mut c2, w2)) =
        two_windows(AgentLimits::default()).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let scroll = InputEvent::Scroll {
        x: 0.5,
        y: 0.5,
        h: 0.0,
        v: 1.0,
    };
    send(&mut c2, &input(w2, scroll)).await;
    let first = helper.next().await;
    assert!(
        !is_focus(&first),
        "a hover scroll on w2 moved the phone's focus"
    );
    assert_eq!(first, input(w2, scroll));
    send(&mut c1, &his_key(w1, KeyAction::Down)).await;
    let first = helper.next().await;
    assert!(
        !is_focus(&first),
        "his key on w1 after a hover scroll sent a focus"
    );
    assert_eq!(first, his_key(w1, KeyAction::Down));
    helper.assert_quiet(Duration::from_millis(300)).await;
    daemon.shutdown().await;
}

/// His mouse event on `win` with the button mask `buttons` (id 0 for every button, as the
/// window sends it).
fn his_buttons(win: u32, action: PointerAction, buttons: u32) -> Frame {
    input(
        win,
        InputEvent::Pointer {
            action,
            id: 0,
            x: 0.25,
            y: 0.25,
            buttons,
            pressure: 1.0,
        },
    )
}

/// R-B: with two buttons held, releasing one (an `Up` that still reports a button down) keeps
/// the phone paused; the last up ends it.
#[tokio::test]
async fn his_second_button_still_held_after_the_first_up() {
    let pause = Duration::from_millis(300);
    let limits = limits_with(|l| l.user_pause = pause);
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(limits).await;
    his_frame(
        &mut c1,
        &mut helper,
        his_buttons(w1, PointerAction::Down, 1),
    )
    .await;
    his_frame(
        &mut c1,
        &mut helper,
        his_buttons(w1, PointerAction::Down, 5),
    )
    .await;
    his_frame(&mut c1, &mut helper, his_buttons(w1, PointerAction::Up, 4)).await;
    tokio::time::sleep(pause * 2).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    match agent.ask(tap(w2, 1, 1)).await {
        Err(AgentError { code, .. }) => assert_eq!(code, code::USER_ACTIVE),
        Ok(_) => panic!("a tap went through while he held a button"),
    }
    helper.assert_quiet(Duration::from_millis(100)).await;
    his_frame(&mut c1, &mut helper, his_buttons(w1, PointerAction::Up, 0)).await;
    tokio::time::sleep(pause + Duration::from_millis(50)).await;
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    daemon.shutdown().await;
}

// --- Plan 8b, Task 3: unlock_phone -----------------------------------------------------------

mod unlock_phone {
    use super::*;
    use lantern::unlock::{AgentUnlock, LockEvent};
    use lantern_proto::{unlock_detail, LockRead, UnlockOutcome};

    /// The test plays the unlock prompt: it reads the hub's lock events and answers its asks.
    pub struct Prompt {
        pub events: mpsc::UnboundedReceiver<LockEvent>,
        pub answers: mpsc::UnboundedSender<AgentUnlock>,
    }

    impl Prompt {
        /// The next lock event that is not a session's `Connected`.
        pub async fn next(&mut self) -> LockEvent {
            loop {
                let event = timeout(STEP, self.events.recv())
                    .await
                    .expect("no lock event")
                    .expect("lock events closed");
                if !matches!(event, LockEvent::Connected { .. }) {
                    return event;
                }
            }
        }

        /// No lock event but `Connected` within `d`.
        pub async fn assert_quiet(&mut self, d: Duration) {
            let deadline = Instant::now() + d;
            while let Ok(Some(event)) = timeout(
                deadline.saturating_duration_since(Instant::now()),
                self.events.recv(),
            )
            .await
            {
                assert!(
                    matches!(event, LockEvent::Connected { .. }),
                    "the prompt got {event:?}"
                );
            }
        }

        pub fn answer(&self, ask: u64, outcome: UnlockOutcome, detail: Option<&'static str>) {
            self.answers
                .send(AgentUnlock {
                    ask,
                    outcome,
                    detail,
                })
                .unwrap();
        }
    }

    /// Parts with the lock events going to a test-held prompt and its answers coming back.
    pub fn with_prompt(parts: &mut Parts) -> Prompt {
        let (events_tx, events) = mpsc::unbounded_channel();
        let (answers, answers_rx) = mpsc::unbounded_channel();
        parts.lock_events = Some(events_tx);
        parts.agent_unlocks = Some(answers_rx);
        Prompt { events, answers }
    }

    pub async fn prompt_rig(limits: AgentLimits) -> (Daemon, FakeHelper, Prompt) {
        let mut prompt = None;
        let (daemon, helper, _) = rig_with(limits, |p| prompt = Some(with_prompt(p))).await;
        (daemon, helper, prompt.unwrap())
    }

    pub fn unlock(serial: &str) -> AgentCall {
        AgentCall::Unlock {
            serial: serial.into(),
        }
    }

    /// The `lock_query` the helper got next: its id (on stream 0).
    pub async fn lock_query_id(helper: &mut FakeHelper) -> u64 {
        let f = helper.next_not_bye().await;
        assert_eq!(f.stream, 0, "lock_query goes on stream 0");
        match decode(&f) {
            Control::LockQuery { id } => id,
            _ => panic!("helper got something else than lock_query"),
        }
    }

    pub fn lock_state(id: u64, state: LockRead) -> Frame {
        control(0, Control::LockState { id, state })
    }

    pub fn unlock_result(outcome: UnlockOutcome, detail: Option<&str>) -> Reply {
        Ok(AgentResult::Unlock {
            serial: "dev".into(),
            outcome,
            detail: detail.map(str::to_owned),
        })
    }

    /// The agent gets no reply within `d`.
    pub async fn assert_no_reply(agent: &mut FakeAgent, d: Duration) {
        if let Ok(frame) = timeout(d, read_frame_async(&mut agent.stream)).await {
            panic!(
                "the agent got a reply: {:?}",
                frame.map(|f| f.map(|f| f.stream))
            );
        }
    }

    /// The rest of what the helper got carries no `unlock` frame (the tool never makes an
    /// attempt of its own).
    pub async fn assert_no_unlock_frame(helper: &mut FakeHelper) {
        for f in helper.drain().await {
            if f.kind == Kind::Control {
                assert!(
                    !matches!(Control::decode(&f.payload), Ok(Control::Unlock { .. })),
                    "an unlock frame was sent"
                );
            }
        }
    }

    /// `Unlock` on phone `dev`, the helper reads it locked (opening the stretch first, as the
    /// helper does): the prompt gets `Locked{Agent}` then `AgentAsk{rid}`. Returns (id, rid).
    pub async fn asked(
        agent: &mut FakeAgent,
        helper: &mut FakeHelper,
        prompt: &mut Prompt,
        opens_stretch: bool,
    ) -> (u64, u64) {
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(helper).await;
        if opens_stretch {
            helper.send(control(
                0,
                Control::Locked {
                    reason: LockReason::Agent,
                },
            ));
        }
        helper.send(lock_state(rid, LockRead::Locked));
        if opens_stretch {
            assert_eq!(
                prompt.next().await,
                LockEvent::Locked {
                    serial: "dev".into(),
                    reason: LockReason::Agent
                }
            );
        }
        assert_eq!(
            prompt.next().await,
            LockEvent::AgentAsk {
                serial: "dev".into(),
                ask: rid
            }
        );
        (id, rid)
    }

    #[test]
    fn limits_8b() {
        let l = AgentLimits::default();
        assert_eq!(l.lock, Duration::from_secs(8));
        assert_eq!(l.unlock, Duration::from_secs(80));
        assert_eq!(l.clip, Duration::from_secs(8));
        assert_eq!(
            (ipc::LOCK_LIMIT, ipc::UNLOCK_LIMIT, ipc::CLIP_LIMIT),
            (l.lock, l.unlock, l.clip)
        );
    }

    #[tokio::test]
    async fn unlock_of_an_unlocked_phone() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut helper).await;
        helper.send(lock_state(rid, LockRead::Unlocked));
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::AlreadyUnlocked, None)
        );
        prompt.assert_quiet(Duration::from_millis(300)).await;
        // A serial the view does not list.
        let (code, _) = err_code(agent.ask(unlock("nope")).await);
        assert_eq!(code, code::NO_PHONE);
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_of_a_locked_phone_asks_the_prompt() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        assert_no_reply(&mut agent, Duration::from_millis(200)).await;
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::Unlocked, None)
        );
        // Again, the stretch still open: no second `Locked`, the prompt answers waiting.
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, false).await;
        prompt.answer(
            rid,
            UnlockOutcome::Waiting,
            Some(unlock_detail::NO_SAVED_PIN),
        );
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::Waiting, Some("no saved PIN"))
        );
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn lock_unknown_is_reported() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut helper).await;
        helper.send(lock_state(rid, LockRead::Unknown));
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::LOCK_UNKNOWN.into(),
                "the phone's lock state could not be read; try again".into()
            )
        );
        prompt.assert_quiet(Duration::from_millis(300)).await;
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn lock_reply_for_another_id_or_phone_is_dropped() {
        let mut parts = Parts::default();
        let mut prompt = with_prompt(&mut parts);
        let (daemon, mut dev, mut b) = two_phones(parts).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut dev).await;
        // Phone b answers with dev's id; dev answers another id.
        b.send(lock_state(rid, LockRead::Unlocked));
        dev.send(lock_state(rid + 1, LockRead::Unlocked));
        assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        // A locked read from b with dev's id opens nothing either.
        b.send(lock_state(rid, LockRead::Locked));
        assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        prompt.assert_quiet(Duration::from_millis(100)).await;
        dev.send(lock_state(rid, LockRead::Unlocked));
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::AlreadyUnlocked, None)
        );
        assert_no_unlock_frame(&mut dev).await;
        assert_no_unlock_frame(&mut b).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn lock_read_times_out_and_the_late_reply_is_dropped() {
        let limits = limits_with(|l| l.lock = Duration::from_millis(300));
        let (daemon, mut helper, mut prompt) = prompt_rig(limits).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut helper).await;
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::TIMEOUT.into(),
                "the phone did not answer the lock read".into()
            )
        );
        helper.send(lock_state(rid, LockRead::Locked));
        // The agent's next call gets its own reply; the late read asked the prompt nothing.
        assert!(matches!(
            agent.ask(AgentCall::ListPhones).await,
            Ok(AgentResult::Phones { .. })
        ));
        prompt.assert_quiet(Duration::from_millis(300)).await;
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_answer_for_another_ask_is_dropped() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        prompt.answer(rid + 1, UnlockOutcome::Unlocked, None);
        assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        prompt.answer(rid, UnlockOutcome::Waiting, Some("wrong PIN"));
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::Waiting, Some("wrong PIN"))
        );
        // A duplicate answers nothing more: the next reply is the next call's own.
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        assert!(matches!(
            agent.ask(AgentCall::ListPhones).await,
            Ok(AgentResult::Phones { .. })
        ));
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_times_out() {
        let limits = limits_with(|l| l.unlock = Duration::from_millis(300));
        let (daemon, mut helper, mut prompt) = prompt_rig(limits).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::TIMEOUT.into(),
                "the unlock did not finish within 300 ms".into()
            )
        );
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        assert!(matches!(
            agent.ask(AgentCall::ListPhones).await,
            Ok(AgentResult::Phones { .. })
        ));
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn session_end_answers_waiting_unlocks() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        // One waits on the lock read, one on the prompt.
        let first = agent.call(unlock("dev")).await;
        let _ = lock_query_id(&mut helper).await;
        let (second, _) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        let started = Instant::now();
        helper.die();
        let mut got = vec![agent.next_reply().await, agent.next_reply().await];
        assert!(started.elapsed() < STEP, "not answered at once");
        got.sort_by_key(|(id, _)| *id);
        assert_eq!(got[0].0, first);
        assert_eq!(got[1].0, second);
        for (_, reply) in got {
            assert_eq!(err_code(reply).0, code::SESSION_ENDED);
        }
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn no_prompt_is_unlock_unavailable() {
        let want = (
            code::UNLOCK_UNAVAILABLE.to_owned(),
            "Lantern's unlock prompt is not running".to_owned(),
        );
        // No prompt at all.
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        assert_eq!(err_code(agent.ask(unlock("dev")).await), want);
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;

        // A prompt that is gone: the session's `Connected` was refused.
        let (events, events_rx) = mpsc::unbounded_channel();
        drop(events_rx);
        let (daemon, mut helper, _) =
            rig_with(AgentLimits::default(), |p| p.lock_events = Some(events)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        assert_eq!(err_code(agent.ask(unlock("dev")).await), want);
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;

        // The prompt goes while the lock is read: the ask it can't take is answered at once.
        let (daemon, mut helper, prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut helper).await;
        drop(prompt);
        let started = Instant::now();
        helper.send(lock_state(rid, LockRead::Locked));
        assert_eq!(err_code(agent.reply(id).await), want);
        assert!(started.elapsed() < STEP);
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    /// G2 (fix round 1): the prompt ends (its task gone: both of its channels close) while
    /// asks wait on it: they are answered `unlock_unavailable` at once, never at the limit, and
    /// later calls are answered so without a `lock_query`.
    #[tokio::test]
    async fn prompt_gone_mid_ask_answers_unlock_unavailable_at_once() {
        let want = (
            code::UNLOCK_UNAVAILABLE.to_owned(),
            "Lantern's unlock prompt is not running".to_owned(),
        );
        // The default 80 s unlock limit: an answer within STEP is not the deadline's.
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let (first, _) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        let (second, _) = asked(&mut agent, &mut helper, &mut prompt, false).await;
        let started = Instant::now();
        drop(prompt);
        let mut got = vec![agent.next_reply().await, agent.next_reply().await];
        assert!(started.elapsed() < STEP, "waited for the limit");
        got.sort_by_key(|(id, _)| *id);
        assert_eq!((got[0].0, got[1].0), (first, second));
        for (_, reply) in got {
            assert_eq!(err_code(reply), want);
        }
        assert_eq!(err_code(agent.ask(unlock("dev")).await), want);
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    /// G5 (fix round 1): a `lock_state` whose id is another kind of waiting request (a tree
    /// read on the same phone) answers nothing; that request still takes its own answer.
    #[tokio::test]
    async fn lock_state_for_another_kind_of_request_is_dropped() {
        let (daemon, mut helper, _prompt) = prompt_rig(AgentLimits::default()).await;
        let (_c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(AgentCall::ReadTree { win: w }).await;
        let rid = ui_tree_id(&mut helper, w).await;
        helper.send(lock_state(rid, LockRead::Unlocked));
        helper.send(lock_state(rid, LockRead::Locked));
        assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        helper.send(golden_tree(rid, w));
        assert!(matches!(
            agent.reply(id).await,
            Ok(AgentResult::Tree { .. })
        ));
        daemon.shutdown().await;
    }

    /// G5 (fix round 1): an `AgentUnlock` for a request still waiting on its lock read (not yet
    /// asked of the prompt) answers nothing; the read's own `lock_state` still answers it.
    #[tokio::test]
    async fn unlock_answer_for_a_lock_read_is_dropped() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(unlock("dev")).await;
        let rid = lock_query_id(&mut helper).await;
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        prompt.answer(
            rid,
            UnlockOutcome::Waiting,
            Some(unlock_detail::NO_SAVED_PIN),
        );
        assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        helper.send(lock_state(rid, LockRead::Unlocked));
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::AlreadyUnlocked, None)
        );
        prompt.assert_quiet(Duration::from_millis(100)).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_is_not_paused() {
        let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
        let (daemon, mut helper, mut prompt) = prompt_rig(limits).await;
        let (mut c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        his_frame(&mut c1, &mut helper, his(w1, PointerAction::Down)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        // An action is paused ...
        assert_eq!(
            err_code(agent.ask(tap(w1, 1, 1)).await).0,
            code::USER_ACTIVE
        );
        // ... the unlock is not.
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, true).await;
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::Unlocked, None)
        );
        daemon.shutdown().await;
    }

    /// Task 2's review: a `lock_state{locked}` with no new `locked` frame (the helper's stretch
    /// was already open) asks the prompt about the open stretch and is answered by it.
    #[tokio::test]
    async fn locked_read_with_the_stretch_already_open() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        helper.send(control(
            0,
            Control::Locked {
                reason: LockReason::Open,
            },
        ));
        assert_eq!(
            prompt.next().await,
            LockEvent::Locked {
                serial: "dev".into(),
                reason: LockReason::Open
            }
        );
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, false).await;
        prompt.answer(
            rid,
            UnlockOutcome::Waiting,
            Some(unlock_detail::NO_SAVED_PIN),
        );
        assert_eq!(
            agent.reply(id).await,
            unlock_result(UnlockOutcome::Waiting, Some("no saved PIN"))
        );
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    /// Task 2's review: a stale `locked` read racing the helper's poll arrives just after its
    /// `unlocked`. The hub keeps the helper's order on the prompt's queue (`Unlocked` before the
    /// ask; a reopened stretch's `Locked{agent}` before it and its ending `Unlocked` after), so
    /// the prompt answers from the stretch as it stands and nothing waits for the limit.
    #[tokio::test]
    async fn stale_locked_read_just_after_the_unlock() {
        let limits = limits_with(|l| l.unlock = Duration::from_secs(60));
        let (daemon, mut helper, mut prompt) = prompt_rig(limits).await;
        let dev = || "dev".to_owned();
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        for reopens in [false, true] {
            helper.send(control(
                0,
                Control::Locked {
                    reason: LockReason::Open,
                },
            ));
            assert!(matches!(prompt.next().await, LockEvent::Locked { .. }));
            let id = agent.call(unlock("dev")).await;
            let rid = lock_query_id(&mut helper).await;
            helper.send(control(0, Control::Unlocked));
            if reopens {
                helper.send(control(
                    0,
                    Control::Locked {
                        reason: LockReason::Agent,
                    },
                ));
            }
            helper.send(lock_state(rid, LockRead::Locked));
            if reopens {
                // The helper's next poll ends the reopened stretch.
                helper.send(control(0, Control::Unlocked));
            }
            assert_eq!(prompt.next().await, LockEvent::Unlocked { serial: dev() });
            if reopens {
                assert_eq!(
                    prompt.next().await,
                    LockEvent::Locked {
                        serial: dev(),
                        reason: LockReason::Agent
                    }
                );
            }
            assert_eq!(
                prompt.next().await,
                LockEvent::AgentAsk {
                    serial: dev(),
                    ask: rid
                }
            );
            if reopens {
                assert_eq!(prompt.next().await, LockEvent::Unlocked { serial: dev() });
            }
            // The prompt's answer (tests/unlock.rs `stale_locked_read_after_the_unlock`).
            prompt.answer(rid, UnlockOutcome::Unlocked, None);
            assert_eq!(
                agent.reply(id).await,
                unlock_result(UnlockOutcome::Unlocked, None)
            );
            let Ok(AgentResult::Phones { phones }) = agent.ask(AgentCall::ListPhones).await else {
                panic!("list_phones failed");
            };
            assert!(!phones[0].locked, "the phone still reads locked");
        }
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_never_sends_an_unlock_frame() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        for n in 0..5 {
            let (id, rid) = asked(&mut agent, &mut helper, &mut prompt, n == 0).await;
            prompt.answer(
                rid,
                UnlockOutcome::Waiting,
                Some(unlock_detail::NO_SAVED_PIN),
            );
            assert_eq!(
                agent.reply(id).await,
                unlock_result(UnlockOutcome::Waiting, Some("no saved PIN"))
            );
        }
        assert_no_unlock_frame(&mut helper).await;
        daemon.shutdown().await;
    }
}

// --- Plan 8b, Task 4: clipboard and notification tools ----------------------------------------

mod clip_and_notifs {
    use super::unlock_phone::prompt_rig;
    use super::*;
    use lantern::clipboard::{ClipHandle, PcClipboard, PcOffer};
    use lantern::notifs::{NotifClick, NotifEvent};
    use lantern::settings::{Key, Settings, SettingsHandle};
    use lantern::unlock::LockEvent;
    use lantern_proto::{
        unlock_detail, AgentNotif, ClipText, NotifText, UnlockOutcome, MAX_CLIP, MAX_NOTIF_TITLE,
    };

    pub const K1: &str = "0123456789abcdef0123456789abcd01";
    pub const K2: &str = "0123456789abcdef0123456789abcd02";
    pub const K3: &str = "0123456789abcdef0123456789abcd03";
    const UNAVAILABLE: &str = "the phone's clipboard is unavailable";
    const TOO_BIG: &str = "the phone's clipboard holds more than 1 MiB of text";

    pub fn read_clip(serial: &str) -> AgentCall {
        AgentCall::ReadClip {
            serial: serial.into(),
        }
    }

    pub fn write_clip(serial: &str, text: &str) -> AgentCall {
        AgentCall::WriteClip {
            serial: serial.into(),
            text: ClipText::new(text.into()),
        }
    }

    pub fn list_notifs() -> AgentCall {
        AgentCall::ListNotifs {
            serial: "dev".into(),
        }
    }

    pub fn open_notif(key: &str) -> AgentCall {
        AgentCall::OpenNotif {
            serial: "dev".into(),
            key: key.into(),
        }
    }

    /// The `clip_read` the helper got next (on stream 0): its id.
    pub async fn clip_read_id(helper: &mut FakeHelper) -> u64 {
        let f = helper.next_not_bye().await;
        assert_eq!(f.stream, 0, "clip_read goes on stream 0");
        match decode(&f) {
            Control::ClipRead { id } => id,
            _ => panic!("helper got something else than clip_read"),
        }
    }

    /// The `clip_write` the helper got next (on stream 0): its id and text.
    pub async fn clip_write_of(helper: &mut FakeHelper) -> (u64, String) {
        let f = helper.next_not_bye().await;
        assert_eq!(f.stream, 0, "clip_write goes on stream 0");
        match decode(&f) {
            Control::ClipWrite { id, text } => (id, text.expose().to_owned()),
            _ => panic!("helper got something else than clip_write"),
        }
    }

    pub fn clip_result(
        id: u64,
        text: Option<&str>,
        sensitive: bool,
        failed: Option<(&str, &str)>,
    ) -> Frame {
        control(
            0,
            Control::ClipResult {
                id,
                text: text.map(|t| ClipText::new(t.into())),
                sensitive,
                code: failed.map(|(code, _)| code.to_owned()),
                error: failed.map(|(_, error)| error.to_owned()),
            },
        )
    }

    pub fn notif(key: &str, pkg: &str, title: &str, text: &str, when: u64) -> Frame {
        control(
            0,
            Control::Notif {
                key: key.into(),
                pkg: pkg.into(),
                user: 0,
                title: NotifText::new(title.into()),
                text: NotifText::new(text.into()),
                when,
                silent: false,
            },
        )
    }

    pub fn notif_removed(key: &str) -> Frame {
        control(0, Control::NotifRemoved { key: key.into() })
    }

    pub fn notif_state(state: CompanionState, msg: Option<&str>) -> Frame {
        control(
            0,
            Control::NotifState {
                state,
                msg: msg.map(str::to_owned),
            },
        )
    }

    /// Polls `list_notifications` on `dev` until `ok` accepts its list.
    pub async fn notifs_matching(
        agent: &mut FakeAgent,
        ok: impl Fn(&[AgentNotif]) -> bool,
    ) -> Vec<AgentNotif> {
        let deadline = Instant::now() + STEP;
        loop {
            if let Ok(AgentResult::Notifs { serial, notifs }) = agent.ask(list_notifs()).await {
                assert_eq!(serial, "dev");
                if ok(&notifs) {
                    return notifs;
                }
            }
            assert!(Instant::now() < deadline, "the list never matched");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub fn keys(list: &[AgentNotif]) -> Vec<&str> {
        list.iter().map(|n| n.key.as_str()).collect()
    }

    /// The next frame the helper got must be `notif_open{key, win}` on stream 0.
    pub async fn assert_notif_open(helper: &mut FakeHelper, key: &str, win: u32) {
        let f = helper.next_not_bye().await;
        assert_eq!(f.stream, 0, "notif_open goes on stream 0");
        assert_eq!(
            decode(&f),
            Control::NotifOpen {
                key: key.into(),
                win
            }
        );
    }

    fn opened_reply(win: u32, reused: bool) -> Reply {
        Ok(AgentResult::Opened { win, reused })
    }

    fn clip(text: Option<&str>, sensitive: bool) -> Reply {
        Ok(AgentResult::Clip {
            serial: "dev".into(),
            text: text.map(|t| ClipText::new(t.into())),
            sensitive,
        })
    }

    fn written() -> Reply {
        Ok(AgentResult::ClipWritten {
            serial: "dev".into(),
        })
    }

    fn pc_offer(text: &str) -> PcOffer {
        PcOffer {
            mimes: vec!["text/plain;charset=utf-8".into()],
            text: Some(text.into()),
            secret: false,
        }
    }

    /// Settings with no file behind them and autoconnect on (so `dev` connects).
    fn fixed_settings(f: impl FnOnce(&mut Settings)) -> SettingsHandle {
        let mut settings = Settings {
            autoconnect: true,
            ..Settings::default()
        };
        f(&mut settings);
        SettingsHandle::fixed(settings)
    }

    // --- Clipboard ---------------------------------------------------------------------------

    #[tokio::test]
    async fn read_clip_relays_by_id() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, Some("Lantern test clip"), true, None));
        assert_eq!(agent.reply(id).await, clip(Some("Lantern test clip"), true));
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, clip(None, false));
        // A phone the view does not list.
        assert_eq!(
            err_code(agent.ask(read_clip("nope")).await).0,
            code::NO_PHONE
        );
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn write_clip_relays_text_by_id() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(write_clip("dev", "Lantern test write")).await;
        let (rid, text) = clip_write_of(&mut helper).await;
        assert!(text == "Lantern test write", "the helper got another text");
        helper.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, written());
        daemon.shutdown().await;
    }

    /// Anti-goal: an agent's write changes that phone's clipboard only. The PC clipboard gets
    /// nothing, the other phone nothing, and a PC copy of the same text afterwards still
    /// reaches both phones (the clipboard sync's echo memory never saw the agent's text).
    #[tokio::test]
    async fn agent_write_touches_only_its_phone() {
        let (handle, pc_sets) = ClipHandle::test_pair();
        let (offers, offers_rx) = mpsc::channel(8);
        let parts = Parts {
            clipboard: Some(PcClipboard {
                handle,
                offers: offers_rx,
            }),
            ..Default::default()
        };
        let (daemon, mut dev, mut b) = two_phones(parts).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(write_clip("dev", "Lantern test only")).await;
        let (rid, _) = clip_write_of(&mut dev).await;
        dev.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, written());
        b.assert_quiet(Duration::from_millis(300)).await;
        assert!(pc_sets.try_recv().is_err(), "the PC clipboard was set");
        offers.send(pc_offer("Lantern test only")).await.unwrap();
        for helper in [&mut dev, &mut b] {
            assert_eq!(
                decode(&helper.next_not_bye().await),
                Control::Clip {
                    text: "Lantern test only".into()
                }
            );
        }
        assert!(pc_sets.try_recv().is_err(), "the PC clipboard was set");
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn agent_clip_works_with_sync_off() {
        let settings = fixed_settings(|s| s.clipboard_sync = false);
        let (daemon, mut helper, _) =
            rig_with(AgentLimits::default(), |p| p.settings = Some(settings)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, Some("Lantern test"), false, None));
        assert_eq!(agent.reply(id).await, clip(Some("Lantern test"), false));
        let id = agent.call(write_clip("dev", "Lantern test")).await;
        let (rid, _) = clip_write_of(&mut helper).await;
        helper.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, written());
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn clip_reply_for_another_id_or_phone_is_dropped() {
        let (daemon, mut dev, b) = two_phones(Parts::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut dev).await;
        b.send(clip_result(rid, Some("Lantern test b"), false, None));
        dev.send(clip_result(
            rid + 1,
            Some("Lantern test other"),
            false,
            None,
        ));
        unlock_phone::assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        dev.send(clip_result(rid, Some("Lantern test dev"), false, None));
        assert_eq!(agent.reply(id).await, clip(Some("Lantern test dev"), false));
        // A clip_result with a tree read's id answers nothing; the read still takes its own.
        let (_c, w) = open_window_on(&daemon.sock, &mut dev, SETTINGS, "dev").await;
        let id = agent.call(AgentCall::ReadTree { win: w }).await;
        let rid = ui_tree_id(&mut dev, w).await;
        dev.send(clip_result(rid, Some("Lantern test"), false, None));
        unlock_phone::assert_no_reply(&mut agent, Duration::from_millis(300)).await;
        dev.send(golden_tree(rid, w));
        assert!(matches!(
            agent.reply(id).await,
            Ok(AgentResult::Tree { .. })
        ));
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn clip_times_out_and_the_late_reply_is_dropped() {
        let limits = limits_with(|l| l.clip = Duration::from_millis(300));
        let (daemon, mut helper, _) = rig(limits).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        for write in [false, true] {
            let id = if write {
                agent.call(write_clip("dev", "Lantern test")).await
            } else {
                agent.call(read_clip("dev")).await
            };
            let rid = if write {
                clip_write_of(&mut helper).await.0
            } else {
                clip_read_id(&mut helper).await
            };
            assert_eq!(
                err_code(agent.reply(id).await),
                (
                    code::TIMEOUT.into(),
                    "the phone did not answer the clipboard request".into()
                )
            );
            helper.send(clip_result(rid, Some("Lantern test"), false, None));
            assert!(matches!(
                agent.ask(AgentCall::ListPhones).await,
                Ok(AgentResult::Phones { .. })
            ));
        }
        daemon.shutdown().await;
    }

    /// Known codes map to fixed messages; any other code (one holding the marker too) is
    /// `clip_unavailable`; the helper's `error` never reaches the reply.
    #[tokio::test]
    async fn clip_errors_use_fixed_messages() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let marker = format!("Lantern test {SECRET}");
        let cases = [
            (code::TOO_LARGE, code::TOO_LARGE, TOO_BIG),
            (code::CLIP_UNAVAILABLE, code::CLIP_UNAVAILABLE, UNAVAILABLE),
            ("no_such_code", code::CLIP_UNAVAILABLE, UNAVAILABLE),
            (marker.as_str(), code::CLIP_UNAVAILABLE, UNAVAILABLE),
        ];
        for (sent, want_code, want_msg) in cases {
            for write in [false, true] {
                let id = if write {
                    agent.call(write_clip("dev", "Lantern test")).await
                } else {
                    agent.call(read_clip("dev")).await
                };
                let rid = if write {
                    clip_write_of(&mut helper).await.0
                } else {
                    clip_read_id(&mut helper).await
                };
                helper.send(clip_result(rid, None, false, Some((sent, &marker))));
                let reply = agent.reply(id).await;
                let Err(e) = reply else {
                    panic!("not an error");
                };
                assert_eq!((e.code.as_str(), e.msg.as_str()), (want_code, want_msg));
                assert_eq!(e.retry_ms, None);
            }
        }
        daemon.shutdown().await;
    }

    /// P1: a write the helper found stale (it set nothing) is retryable, as 8a's stale type.
    #[tokio::test]
    async fn stale_clip_write_is_retryable() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(write_clip("dev", "Lantern test")).await;
        let (rid, _) = clip_write_of(&mut helper).await;
        let marker = format!("Lantern test {SECRET}");
        helper.send(clip_result(rid, None, false, Some((code::STALE, &marker))));
        let Err(e) = agent.reply(id).await else {
            panic!("not an error");
        };
        assert_eq!(e.code, code::STALE);
        assert_eq!(
            e.msg,
            "the write reached the phone too late and set nothing; try again"
        );
        assert_eq!(e.retry_ms, Some(500));
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn locked_clip_reports_the_unlock_outcome() {
        let (daemon, mut helper, mut prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let locked = Some((code::LOCKED, "locked"));
        // A read: the helper opens its stretch, then answers locked.
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(control(
            0,
            Control::Locked {
                reason: LockReason::Clipboard,
            },
        ));
        helper.send(clip_result(rid, None, false, locked));
        assert_eq!(
            prompt.next().await,
            LockEvent::Locked {
                serial: "dev".into(),
                reason: LockReason::Clipboard
            }
        );
        assert_eq!(
            prompt.next().await,
            LockEvent::AgentAsk {
                serial: "dev".into(),
                ask: rid
            }
        );
        prompt.answer(rid, UnlockOutcome::Unlocked, None);
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::LOCKED.into(),
                "phone locked; unlock attempted: unlocked".into()
            )
        );
        // A write, the stretch still open.
        let id = agent.call(write_clip("dev", "Lantern test")).await;
        let (rid, _) = clip_write_of(&mut helper).await;
        helper.send(clip_result(rid, None, false, locked));
        assert_eq!(
            prompt.next().await,
            LockEvent::AgentAsk {
                serial: "dev".into(),
                ask: rid
            }
        );
        prompt.answer(
            rid,
            UnlockOutcome::Waiting,
            Some(unlock_detail::NO_SAVED_PIN),
        );
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::LOCKED.into(),
                "phone locked; unlock attempted: waiting (no saved PIN)".into()
            )
        );
        daemon.shutdown().await;
        // Without a prompt: at once.
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        let started = Instant::now();
        helper.send(clip_result(rid, None, false, locked));
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::LOCKED.into(),
                "phone locked; Lantern's unlock prompt is not running".into()
            )
        );
        assert!(started.elapsed() < STEP);
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn write_refuses_empty_and_oversize() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        assert_eq!(
            err_code(agent.ask(write_clip("dev", "")).await),
            (code::BAD_REQUEST.into(), "text is empty".into())
        );
        let big = "x".repeat(MAX_CLIP + 1);
        assert_eq!(
            err_code(agent.ask(write_clip("dev", &big)).await),
            (code::TOO_LARGE.into(), "text is over 1 MiB".into())
        );
        helper.assert_quiet(Duration::from_millis(300)).await;
        // Exactly 1 MiB goes.
        let id = agent.call(write_clip("dev", &big[1..])).await;
        let (rid, text) = clip_write_of(&mut helper).await;
        assert_eq!(text.len(), MAX_CLIP);
        helper.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, written());
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn oversize_text_from_the_helper_is_refused() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        let big = "x".repeat(MAX_CLIP + 1);
        helper.send(clip_result(rid, Some(&big), false, None));
        assert_eq!(
            err_code(agent.reply(id).await),
            (code::CLIP_UNAVAILABLE.into(), UNAVAILABLE.into())
        );
        daemon.shutdown().await;
    }

    // --- Notifications -----------------------------------------------------------------------

    #[tokio::test]
    async fn list_holds_what_was_forwarded() {
        let (daemon, helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(app(SETTINGS, 0, "Lantern test Settings"));
        helper.send(apps_end(1));
        apps_until(&mut agent, 1).await;
        helper.send(notif(K1, SETTINGS, "Lantern test 1", "one", 1000));
        helper.send(notif(K2, TWO, "Lantern test 2", "two", 2000));
        helper.send(notif(K1, SETTINGS, "Lantern test 1b", "one b", 3000));
        let list = notifs_matching(&mut agent, |l| {
            l.len() == 2 && l[0].text.expose() == "one b"
        })
        .await;
        assert_eq!(keys(&list), [K1, K2]);
        let first = &list[0];
        assert_eq!(
            (first.pkg.as_str(), first.user, first.when),
            (SETTINGS, 0, 3000)
        );
        assert_eq!(first.title.expose(), "Lantern test 1b");
        assert_eq!(first.label.as_deref(), Some("Lantern test Settings"));
        let second = &list[1];
        assert_eq!((second.pkg.as_str(), second.when), (TWO, 2000));
        assert_eq!(second.label, None);
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn list_includes_the_focused_apps_notification() {
        let (events_tx, mut events) = mpsc::channel(16);
        let (daemon, mut helper, _) =
            rig_with(AgentLimits::default(), |p| p.notif_events = Some(events_tx)).await;
        let (mut c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let focus = Control::Focus {
            activation_token: None,
        };
        his_frame(&mut c, &mut helper, control(w, focus)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "focused", 1));
        let list = notifs_matching(&mut agent, |l| l.len() == 1).await;
        assert_eq!(keys(&list), [K1]);
        while let Ok(event) = events.try_recv() {
            assert!(
                !matches!(event, NotifEvent::Show(_)),
                "the focused app's notification was shown"
            );
        }
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn removed_and_ended_notifications_leave_the_list() {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif_state(CompanionState::Ready, None));
        helper.send(notif(K1, SETTINGS, "Lantern test 1", "one", 1));
        helper.send(notif(K2, TWO, "Lantern test 2", "two", 2));
        notifs_matching(&mut agent, |l| l.len() == 2).await;
        helper.send(notif_removed(K1));
        let list = notifs_matching(&mut agent, |l| l.len() == 1).await;
        assert_eq!(keys(&list), [K2]);
        // Ready -> unavailable empties it, and the tool says why.
        helper.send(notif_state(
            CompanionState::Unavailable,
            Some("Lantern test access off"),
        ));
        let deadline = Instant::now() + STEP;
        loop {
            match agent.ask(list_notifs()).await {
                Err(e) => {
                    assert_eq!(
                        (e.code.as_str(), e.msg.as_str()),
                        (code::NOTIFS_UNAVAILABLE, "Lantern test access off")
                    );
                    break;
                }
                Ok(_) => assert!(Instant::now() < deadline, "still listed"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        helper.send(notif_state(CompanionState::Ready, None));
        notifs_matching(&mut agent, |l| l.is_empty()).await;
        // A session end empties it: the next session's list starts empty.
        helper.send(notif(K3, SETTINGS, "Lantern test 3", "three", 3));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        helper.die();
        helper.next_session().await;
        let deadline = Instant::now() + STEP;
        loop {
            if let Ok(AgentResult::Notifs { notifs, .. }) = agent.ask(list_notifs()).await {
                // The old session's list is gone, or this is still the old session.
                if notifs.is_empty() {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "the old list survived");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn invalid_notifications_are_not_listed() {
        let (daemon, helper, _) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif("not-a-key", SETTINGS, "Lantern test", "bad key", 1));
        let long = "t".repeat(MAX_NOTIF_TITLE + 1);
        helper.send(notif(K1, SETTINGS, &long, "long title", 2));
        helper.send(notif(K2, SETTINGS, "Lantern test", "good", 3));
        let list = notifs_matching(&mut agent, |l| !l.is_empty()).await;
        assert_eq!(keys(&list), [K2]);
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn notifications_off_empties_and_refuses() {
        let settings = fixed_settings(|_| {});
        let handle = settings.clone();
        let (daemon, mut helper, _) =
            rig_with(AgentLimits::default(), |p| p.settings = Some(settings)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "one", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        handle.set(Key::Notifications, false).unwrap();
        let off = (
            code::NOTIFS_OFF.to_owned(),
            "notifications are off in Lantern settings".to_owned(),
        );
        assert_eq!(err_code(agent.ask(list_notifs()).await), off);
        assert_eq!(err_code(agent.ask(open_notif(K1)).await), off);
        // Sent while off: not listed.
        helper.send(notif(K2, SETTINGS, "Lantern test", "two", 2));
        assert_eq!(err_code(agent.ask(list_notifs()).await), off);
        handle.set(Key::Notifications, true).unwrap();
        assert!(notifs_matching(&mut agent, |_| true).await.is_empty());
        helper.send(notif(K3, SETTINGS, "Lantern test", "three", 3));
        let list = notifs_matching(&mut agent, |l| !l.is_empty()).await;
        assert_eq!(keys(&list), [K3]);
        helper.assert_quiet(Duration::from_millis(100)).await;
        daemon.shutdown().await;
    }

    /// Settings open as W, a notification of it listed, `open_notification` -> `notif_open`
    /// to the helper and `opened{W, reused}`. Returns W's client.
    async fn open_in_an_open_window() -> (Daemon, FakeHelper, UnixStream, u32) {
        let (daemon, mut helper, _) = rig(AgentLimits::default()).await;
        let (c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "open me", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        assert_eq!(agent.ask(open_notif(K1)).await, opened_reply(w, true));
        assert_notif_open(&mut helper, K1, w).await;
        (daemon, helper, c, w)
    }

    #[tokio::test]
    async fn open_notification_in_an_open_window() {
        let (daemon, mut helper, _c, _w) = open_in_an_open_window().await;
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    /// Anti-goal: no frame (no `focus`, no token) goes to the notification's window.
    #[tokio::test]
    async fn open_notification_sends_nothing_to_the_window() {
        let (daemon, _helper, mut c, _w) = open_in_an_open_window().await;
        assert_quiet_client(&mut c).await;
        daemon.shutdown().await;
    }

    /// P2: his window B holds the PC focus; the notification is window A's: after A's
    /// `notif_open`, B gets the phone's focus back (8a's focus-back to the helper on B's
    /// stream); neither window's client gets a frame.
    #[tokio::test]
    async fn open_notification_hands_focus_back_to_his_window() {
        let (daemon, mut helper, (mut ca, wa), (mut cb, wb)) =
            two_windows(AgentLimits::default()).await;
        let focus = Control::Focus {
            activation_token: None,
        };
        his_frame(&mut cb, &mut helper, control(wb, focus)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "for A", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        assert_eq!(agent.ask(open_notif(K1)).await, opened_reply(wa, true));
        assert_notif_open(&mut helper, K1, wa).await;
        let back = helper.next().await;
        assert!(
            is_focus(&back) && back.stream == wb,
            "his window's focus back"
        );
        helper.assert_quiet(Duration::from_millis(100)).await;
        assert_quiet_client(&mut ca).await;
        assert_quiet_client(&mut cb).await;
        // His typing in B goes straight on: the phone's focus is B's already.
        his_frame(&mut cb, &mut helper, his_key(wb, KeyAction::Down)).await;
        helper.assert_quiet(Duration::from_millis(100)).await;
        daemon.shutdown().await;
        // Without his PC-focused window: nothing after the notif_open.
        let (daemon, mut helper, (_ca, wa), _b) = two_windows(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "for A", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        assert_eq!(agent.ask(open_notif(K1)).await, opened_reply(wa, true));
        assert_notif_open(&mut helper, K1, wa).await;
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn open_notification_spawns_without_a_token() {
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "spawn", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let first = agent.call(open_notif(K1)).await;
        let got = opens_until(&opens, 1).await;
        assert_eq!(got[0], ("dev".into(), SETTINGS.into(), 0, None, true));
        // Before the window connects: a second open of the notification and an open_app.
        let second = agent.call(open_notif(K1)).await;
        let app = agent.call(open_app(SETTINGS, None)).await;
        let (_c, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
        helper.send(opened(win, 720, 1440));
        let mut replies = vec![
            agent.next_reply().await,
            agent.next_reply().await,
            agent.next_reply().await,
        ];
        replies.sort_by_key(|(id, _)| *id);
        assert_eq!(
            replies,
            vec![
                (first, opened_reply(win, false)),
                (second, opened_reply(win, false)),
                (app, opened_reply(win, false)),
            ]
        );
        assert_notif_open(&mut helper, K1, win).await;
        assert_notif_open(&mut helper, K1, win).await;
        helper.assert_quiet(Duration::from_millis(300)).await;
        assert_eq!(opens.lock().unwrap().len(), 1, "a second spawn");
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn open_of_a_removed_notification_opens_nothing() {
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "gone", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        helper.send(notif_removed(K1));
        notifs_matching(&mut agent, |l| l.is_empty()).await;
        assert_eq!(
            err_code(agent.ask(open_notif(K1)).await),
            (
                code::NO_NOTIFICATION.into(),
                "no current notification with that key; list them again".into()
            )
        );
        // Removed after the spawn, before the window's `opened`.
        helper.send(notif(K2, TWO, "Lantern test", "gone later", 2));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let id = agent.call(open_notif(K2)).await;
        let got = opens_until(&opens, 1).await;
        assert_eq!(got.len(), 1, "the removed notification spawned a window");
        assert_eq!(got[0].1, TWO);
        helper.send(notif_removed(K2));
        let (_c, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
        helper.send(opened(win, 720, 1440));
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::NO_NOTIFICATION.into(),
                format!("the notification was removed before its app opened; window {win} is open")
            )
        );
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn open_notification_bad_key_and_unknown_key() {
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        assert_eq!(
            err_code(agent.ask(open_notif("not-a-key")).await),
            (
                code::BAD_REQUEST.into(),
                "key is not a notification key".into()
            )
        );
        assert_eq!(
            err_code(agent.ask(open_notif(K1)).await).0,
            code::NO_NOTIFICATION
        );
        helper.assert_quiet(Duration::from_millis(300)).await;
        assert!(opens.lock().unwrap().is_empty());
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn open_notification_failures_answer_like_an_open() {
        // The helper's error.
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "fails", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let id = agent.call(open_notif(K1)).await;
        opens_until(&opens, 1).await;
        let (_c, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
        helper.send(control(win, Control::error("Lantern test failure")));
        assert_eq!(err_code(agent.reply(id).await).0, code::OPEN_FAILED);
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
        // The lock in the way.
        let (daemon, mut helper, _prompt) = prompt_rig(AgentLimits::default()).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "locked", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let id = agent.call(open_notif(K1)).await;
        let (_c, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
        helper.send(control(
            0,
            Control::Locked {
                reason: LockReason::Open,
            },
        ));
        helper.send(control(win, Control::error("Lantern test locked")));
        assert_eq!(err_code(agent.reply(id).await).0, code::LOCKED);
        daemon.shutdown().await;
        // No window within the open limit; one that opens later gets no notif_open.
        let limits = limits_with(|l| l.open = Duration::from_millis(300));
        let (daemon, mut helper, opens) = rig(limits).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "late", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let id = agent.call(open_notif(K1)).await;
        opens_until(&opens, 1).await;
        assert_eq!(
            err_code(agent.reply(id).await),
            (
                code::TIMEOUT.into(),
                "the window did not open within 300 ms".into()
            )
        );
        let (_c, win) = start_window(&daemon.sock, &mut helper, SETTINGS, 0).await;
        helper.send(opened(win, 720, 1440));
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn his_input_pauses_write_and_open_notification() {
        let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
        let (daemon, mut helper, opens) = rig(limits).await;
        let (mut c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "paused", 1));
        helper.send(notif(K2, TWO, "Lantern test", "paused", 2));
        notifs_matching(&mut agent, |l| l.len() == 2).await;
        his_frame(&mut c, &mut helper, his(w, PointerAction::Down)).await;
        for call in [
            write_clip("dev", "Lantern test"),
            open_notif(K1),
            open_notif(K2),
        ] {
            let Err(e) = agent.ask(call).await else {
                panic!("not paused");
            };
            assert_eq!(e.code, code::USER_ACTIVE);
            assert!(e.retry_ms.is_some_and(|ms| ms > 0));
        }
        helper.assert_quiet(Duration::from_millis(300)).await;
        assert!(opens.lock().unwrap().is_empty());
        daemon.shutdown().await;
    }

    /// His input between the spawn and the window's first `opened`: the deferred `notif_open`
    /// is checked again at the `opened`; nothing goes to the helper and the agent gets
    /// `user_active` with a `retry_ms`.
    #[tokio::test]
    async fn notif_open_deferred_to_opened_respects_his_input() {
        let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
        let (daemon, mut helper, opens) = rig(limits).await;
        let (mut c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K2, TWO, "Lantern test", "deferred", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        let id = agent.call(open_notif(K2)).await;
        let got = opens_until(&opens, 1).await;
        assert_eq!(got[0].1, TWO);
        his_frame(&mut c, &mut helper, his(w, PointerAction::Down)).await;
        let (_c2, win) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
        helper.send(opened(win, 720, 1440));
        let Err(e) = agent.reply(id).await else {
            panic!("the deferred open was not paused");
        };
        assert_eq!(e.code, code::USER_ACTIVE);
        assert!(e.retry_ms.is_some_and(|ms| ms > 0));
        helper.assert_quiet(Duration::from_millis(300)).await;
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn reads_and_unlock_work_while_paused() {
        use lantern_proto::LockRead;
        let limits = limits_with(|l| l.user_pause = Duration::from_secs(60));
        let (daemon, mut helper, _prompt) = prompt_rig(limits).await;
        let (mut c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "read", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        his_frame(&mut c, &mut helper, his(w, PointerAction::Down)).await;
        assert_eq!(err_code(agent.ask(tap(w, 1, 1)).await).0, code::USER_ACTIVE);
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, Some("Lantern test"), false, None));
        assert_eq!(agent.reply(id).await, clip(Some("Lantern test"), false));
        assert_eq!(keys(&notifs_matching(&mut agent, |_| true).await), [K1]);
        let id = agent.call(unlock_phone::unlock("dev")).await;
        let rid = unlock_phone::lock_query_id(&mut helper).await;
        helper.send(unlock_phone::lock_state(rid, LockRead::Unlocked));
        assert_eq!(
            agent.reply(id).await,
            unlock_phone::unlock_result(UnlockOutcome::AlreadyUnlocked, None)
        );
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn plan6_click_path_is_unchanged() {
        let (clicks_tx, clicks) = mpsc::channel(8);
        let (daemon, mut helper, _) =
            rig_with(AgentLimits::default(), |p| p.notif_clicks = Some(clicks)).await;
        let (mut c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        helper.send(notif(K1, SETTINGS, "Lantern test", "click", 1));
        notifs_matching(&mut agent, |l| l.len() == 1).await;
        clicks_tx
            .send(NotifClick {
                serial: "dev".into(),
                session: 1,
                key: K1.into(),
                pkg: SETTINGS.into(),
                user: 0,
                token: Some(TOKEN.into()),
            })
            .await
            .unwrap();
        let f = recv(&mut c).await.expect("window got EOF");
        assert_eq!(f.stream, w);
        assert_eq!(
            decode(&f),
            Control::Focus {
                activation_token: Some(TOKEN.into())
            }
        );
        assert_notif_open(&mut helper, K1, w).await;
        // The click leaves the list alone.
        assert_eq!(keys(&notifs_matching(&mut agent, |_| true).await), [K1]);
        daemon.shutdown().await;
    }

    /// Privacy: clipboard text (written and read), a notification's title and text, a helper
    /// error holding the marker and an open of the notification leave no text in any log line.
    #[tokio::test]
    async fn agent_clip_and_notif_paths_log_no_text() {
        let capture = capture::start();
        let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
        let (_c, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
        let mut agent = FakeAgent::connect(&daemon.sock).await;
        let marked = format!("Lantern test {SECRET}");
        let id = agent.call(write_clip("dev", SECRET)).await;
        let (rid, _) = clip_write_of(&mut helper).await;
        helper.send(clip_result(rid, None, false, None));
        assert_eq!(agent.reply(id).await, written());
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, Some(SECRET), true, None));
        assert_eq!(agent.reply(id).await, clip(Some(SECRET), true));
        let id = agent.call(read_clip("dev")).await;
        let rid = clip_read_id(&mut helper).await;
        helper.send(clip_result(rid, None, false, Some((&marked, &marked))));
        assert_eq!(err_code(agent.reply(id).await).0, code::CLIP_UNAVAILABLE);
        // A stray result holding the text.
        helper.send(clip_result(
            rid + 1000,
            Some(SECRET),
            false,
            Some((&marked, &marked)),
        ));
        helper.send(notif(K1, SETTINGS, &marked, &marked, 1));
        helper.send(notif(K2, TWO, &marked, &marked, 2));
        let list = notifs_matching(&mut agent, |l| l.len() == 2).await;
        assert_eq!(list[0].title.expose(), marked);
        assert_eq!(agent.ask(open_notif(K1)).await, opened_reply(w, true));
        assert_notif_open(&mut helper, K1, w).await;
        let id = agent.call(open_notif(K2)).await;
        opens_until(&opens, 1).await;
        let (_c2, w2) = start_window(&daemon.sock, &mut helper, TWO, 0).await;
        helper.send(opened(w2, 720, 1440));
        assert_eq!(agent.reply(id).await, opened_reply(w2, false));
        assert_notif_open(&mut helper, K2, w2).await;
        daemon.shutdown().await;
        let log = capture.log.without_timestamps();
        assert!(log.contains("agent notif_open"), "no notif_open line");
        assert!(log.contains("notifications listed"), "no list line");
        assert!(
            log.contains("clip result for no waiting request; dropped"),
            "the stray result's drop line did not run"
        );
        let leaks = log.lines().filter(|line| line.contains("5813")).count();
        // Not printing the lines: they would carry the text this test says is absent.
        assert_eq!(
            leaks, 0,
            "clipboard or notification text reached a log line"
        );
    }
}
