//! Agent connections (`lantern mcp` <-> lanternd), against an in-process daemon (`serve_with`)
//! whose phone sessions are fake helpers on local TCP sockets. No phone, no adb, no desktop:
//! the opener is a recording fake and every runtime dir is a scratch one.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::capture;
use futures_util::stream::{self, StreamExt};
use lantern::adb::{Adb, DeviceEvent};
use lantern::daemon::control::Opener;
use lantern::daemon::ipc::{self, AgentLimits};
use lantern::daemon::session::{handshake, HelloOpts, SessionConn};
use lantern::daemon::{serve_with, Parts, RetryPolicy};
use lantern_proto::{
    code, read_frame_async, write_frame_async, AgentCall, AgentError, AgentPhone, AgentResult,
    AgentWindow, CloseReason, CompanionState, Control, DaemonCmd, Frame, ImeOp, InputEvent,
    KeyAction, Kind, LockReason, PhoneState, PointerAction, ShotPng, StatusReport, UiText,
    UiTreeJson, MAX_IME_TEXT,
};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const STEP: Duration = Duration::from_secs(2);
const SETTINGS: &str = "com.android.settings";
/// The synthetic secret (never a real label).
const SECRET: &str = "zq7-agent-secret-5813";

static DIRS: AtomicUsize = AtomicUsize::new(0);

/// A fresh, private stand-in for `$XDG_RUNTIME_DIR` (short: socket paths stay under 108 bytes).
fn runtime_dir() -> PathBuf {
    let n = DIRS.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lantern-agent-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn control(stream: u32, c: Control) -> Frame {
    Frame {
        kind: Kind::Control,
        stream,
        payload: c.encode(),
    }
}

fn open(pkg: &str, user: u32, token: Option<&str>) -> Frame {
    open_frame(pkg, user, token, None)
}

fn open_on(pkg: &str, user: u32, phone: &str) -> Frame {
    open_frame(pkg, user, None, Some(phone))
}

fn open_frame(pkg: &str, user: u32, token: Option<&str>, phone: Option<&str>) -> Frame {
    control(
        0,
        Control::Open {
            pkg: pkg.into(),
            user,
            w: 1280,
            h: 800,
            dpi: 160,
            activation_token: token.map(str::to_owned),
            phone: phone.map(str::to_owned),
        },
    )
}

fn decode(f: &Frame) -> Control {
    assert_eq!(f.kind, Kind::Control, "expected a control frame");
    Control::decode(&f.payload).unwrap()
}

fn opened(win: u32, w: u32, h: u32) -> Frame {
    control(
        win,
        Control::Opened {
            display: 7,
            task: 9,
            codec: "h264".into(),
            w,
            h,
            moved: false,
            label: None,
            work: false,
        },
    )
}

fn app(pkg: &str, user: u32, label: &str) -> Frame {
    control(
        0,
        Control::App {
            pkg: pkg.into(),
            user,
            label: label.into(),
            work: user != 0,
            icon: String::new(),
        },
    )
}

fn apps_end(count: u32) -> Frame {
    control(0, Control::AppsEnd { count })
}

enum HelperCmd {
    Send(Frame),
    Die,
}

/// The fake phone side: handshakes every connection the daemon makes, reports every frame the
/// daemon sends (Hello excluded), writes what the test asks, and can drop the connection.
struct FakeHelper {
    from_daemon: mpsc::UnboundedReceiver<Frame>,
    cmds: mpsc::UnboundedSender<HelperCmd>,
    sessions: mpsc::UnboundedReceiver<usize>,
}

impl FakeHelper {
    async fn spawn() -> (Self, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (frames_tx, from_daemon) = mpsc::unbounded_channel();
        let (cmds, mut cmd_rx) = mpsc::unbounded_channel::<HelperCmd>();
        let (sessions_tx, sessions) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut n = 0;
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let (mut rd, mut wr) = socket.into_split();
                let hello = read_frame_async(&mut rd).await.unwrap().unwrap();
                assert!(matches!(decode(&hello), Control::Hello { .. }));
                let reply = control(
                    0,
                    Control::Hello {
                        version: 1,
                        token: String::new(),
                        keyboard: true,
                        screen_off: true,
                        notifications: true,
                    },
                );
                write_frame_async(&mut wr, &reply).await.unwrap();
                let _ = sessions_tx.send(n);
                n += 1;
                let frames_tx = frames_tx.clone();
                let reader = tokio::spawn(async move {
                    while let Ok(Some(frame)) = read_frame_async(&mut rd).await {
                        let _ = frames_tx.send(frame);
                    }
                });
                loop {
                    match cmd_rx.recv().await {
                        Some(HelperCmd::Send(frame)) => {
                            if write_frame_async(&mut wr, &frame).await.is_err() {
                                break;
                            }
                        }
                        Some(HelperCmd::Die) => break,
                        None => return,
                    }
                }
                reader.abort();
                drop(wr);
            }
        });
        (
            Self {
                from_daemon,
                cmds,
                sessions,
            },
            port,
        )
    }

    fn send(&self, frame: Frame) {
        let _ = self.cmds.send(HelperCmd::Send(frame));
    }

    fn die(&self) {
        let _ = self.cmds.send(HelperCmd::Die);
    }

    /// The next frame the daemon sent to the helper.
    async fn next(&mut self) -> Frame {
        timeout(STEP, self.from_daemon.recv())
            .await
            .expect("helper received nothing from the daemon")
            .unwrap()
    }

    /// The next frame the daemon sent that is not a `bye`.
    async fn next_not_bye(&mut self) -> Frame {
        loop {
            let frame = self.next().await;
            if frame.stream != 0 || decode(&frame) != Control::Bye {
                return frame;
            }
        }
    }

    async fn next_session(&mut self) -> usize {
        timeout(STEP, self.sessions.recv())
            .await
            .expect("no helper session")
            .unwrap()
    }
}

fn fast_policy() -> RetryPolicy {
    RetryPolicy {
        initial: Duration::from_millis(50),
        max: Duration::from_millis(200),
        stable_after: Duration::from_secs(60),
    }
}

struct Daemon {
    sock: PathBuf,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<anyhow::Result<()>>,
}

/// Starts `serve_with` on a private runtime dir. With `port`, phone `dev` is online and every
/// session goes to the fake helper on `port`; without, no device ever appears.
fn start_daemon_parts(port: Option<u16>, parts: Parts) -> Daemon {
    let ports: Vec<(&str, u16)> = port.map(|port| ("dev", port)).into_iter().collect();
    start_phones(&ports, parts)
}

/// The two-phone daemon: each `(serial, port)` is online from the start and its sessions go to
/// its own fake helper.
fn start_phones(ports: &[(&str, u16)], parts: Parts) -> Daemon {
    let rt = runtime_dir();
    let listener = ipc::bind(&rt).unwrap();
    let sock = ipc::socket_path_in(&rt);
    let online: Vec<DeviceEvent> = ports
        .iter()
        .map(|(serial, _)| DeviceEvent::Online((*serial).into()))
        .collect();
    let events = stream::iter(online).chain(stream::pending()).boxed();
    let ports: std::collections::HashMap<String, u16> = ports
        .iter()
        .map(|(serial, port)| ((*serial).to_owned(), *port))
        .collect();
    let starter = move |serial: String| {
        let port = ports.get(&serial).copied();
        async move {
            let port = port.ok_or_else(|| anyhow::anyhow!("no fake helper for {serial}"))?;
            let stream = TcpStream::connect(("127.0.0.1", port)).await?;
            let stream = handshake(stream, TOKEN, HelloOpts::default()).await?;
            Ok(SessionConn::attach(stream, Adb::new(serial), "sha"))
        }
    };
    let (stop, stop_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(serve_with(
        listener,
        parts,
        None,
        events,
        starter,
        async move {
            let _ = stop_rx.await;
            "test-stop"
        },
        fast_policy(),
    ));
    Daemon {
        sock,
        stop: Some(stop),
        task,
    }
}

impl Daemon {
    async fn shutdown(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

/// Every `(serial, pkg, user, token)` the opener was asked to open.
type Opens = Arc<Mutex<Vec<(String, String, u32, Option<String>)>>>;

fn recording_opener() -> (Opener, Opens) {
    let opens: Opens = Arc::default();
    let seen = opens.clone();
    let opener: Opener = Arc::new(
        move |serial: &str, pkg: &str, user: u32, token: Option<&str>| {
            seen.lock().unwrap().push((
                serial.to_owned(),
                pkg.to_owned(),
                user,
                token.map(str::to_owned),
            ));
        },
    );
    (opener, opens)
}

/// Waits until the opener has been asked `n` times; returns what it saw.
async fn opens_until(opens: &Opens, n: usize) -> Vec<(String, String, u32, Option<String>)> {
    let deadline = Instant::now() + STEP;
    loop {
        let got = opens.lock().unwrap().clone();
        if got.len() >= n {
            return got;
        }
        assert!(
            Instant::now() < deadline,
            "the opener saw {} opens",
            got.len()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A daemon with phone `dev` on a fresh fake helper, the recording opener and `limits`.
async fn rig(limits: AgentLimits) -> (Daemon, FakeHelper, Opens) {
    rig_with(limits, |_| {}).await
}

async fn rig_with(
    limits: AgentLimits,
    more: impl FnOnce(&mut Parts),
) -> (Daemon, FakeHelper, Opens) {
    let (mut helper, port) = FakeHelper::spawn().await;
    let (opener, opens) = recording_opener();
    let mut parts = Parts {
        opener: Some(opener),
        agent_limits: limits,
        ..Default::default()
    };
    more(&mut parts);
    let daemon = start_daemon_parts(Some(port), parts);
    helper.next_session().await;
    (daemon, helper, opens)
}

async fn send(client: &mut UnixStream, frame: &Frame) {
    write_frame_async(client, frame).await.unwrap();
}

/// The next frame the daemon sent this client; `None` is EOF.
async fn recv(client: &mut UnixStream) -> Option<Frame> {
    timeout(STEP, read_frame_async(client))
        .await
        .expect("client got neither a frame nor EOF")
        .unwrap_or(None)
}

async fn assert_eof(client: &mut UnixStream) {
    let got = recv(client).await;
    assert!(got.is_none(), "expected EOF, got a frame");
}

/// Reads (and drops) frames until EOF, within `STEP`.
async fn drain_to_eof(client: &mut UnixStream) -> usize {
    let deadline = Instant::now() + STEP;
    let mut frames = 0;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match timeout(left, read_frame_async(client)).await {
            Ok(Ok(Some(_))) => frames += 1,
            Ok(_) => return frames,
            Err(_) => panic!("no EOF after {frames} frames"),
        }
    }
}

/// The client receives nothing (and no EOF) for 300 ms.
async fn assert_quiet_client(client: &mut UnixStream) {
    if let Ok(read) = timeout(Duration::from_millis(300), read_frame_async(client)).await {
        panic!(
            "client got {:?}",
            read.map(|f| f.map(|f| (f.kind, f.stream)))
        );
    }
}

/// Connects a window client and sends `open` for `pkg` (with a token, as a desktop launch
/// would), retrying while the daemon has no phone session; the helper must get the Open on the
/// new window's stream. Returns (client, win) before any `opened`.
async fn start_window(
    sock: &Path,
    helper: &mut FakeHelper,
    pkg: &str,
    user: u32,
) -> (UnixStream, u32) {
    let client = {
        let deadline = Instant::now() + STEP;
        loop {
            let mut client = UnixStream::connect(sock).await.unwrap();
            send(&mut client, &open(pkg, user, Some("tok-first"))).await;
            match timeout(Duration::from_millis(200), read_frame_async(&mut client)).await {
                Err(_) => break client,
                Ok(Ok(Some(f))) if matches!(decode(&f), Control::Error { ref msg, .. } if msg == ipc::NOT_CONNECTED) =>
                {
                    assert!(
                        Instant::now() < deadline,
                        "phone session never became active"
                    );
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Ok(other) => panic!(
                    "unexpected reply to open: {:?}",
                    other.map(|f| f.map(|f| decode(&f)))
                ),
            }
        }
    };
    let fwd = helper.next_not_bye().await;
    let win = fwd.stream;
    assert!(win > 0);
    assert!(
        matches!(decode(&fwd), Control::Open { pkg: ref got, activation_token: None, phone: None, .. } if got == pkg),
        "helper must get the Open minus token and phone"
    );
    (client, win)
}

/// Opens a NEW window whose helper answers `opened` with display size `w`×`h`.
async fn open_window(
    sock: &Path,
    helper: &mut FakeHelper,
    pkg: &str,
    user: u32,
    (w, h): (u32, u32),
) -> (UnixStream, u32) {
    let (mut client, win) = start_window(sock, helper, pkg, user).await;
    let opened = opened(win, w, h);
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    (client, win)
}

/// Opens a NEW window on `phone` (open{phone}); its helper gets the Open with `phone` stripped
/// and answers Opened (1280×800). Returns (client, win).
async fn open_window_on(
    sock: &Path,
    helper: &mut FakeHelper,
    pkg: &str,
    phone: &str,
) -> (UnixStream, u32) {
    let mut client = UnixStream::connect(sock).await.unwrap();
    send(&mut client, &open_on(pkg, 0, phone)).await;
    let fwd = helper.next().await;
    let win = fwd.stream;
    assert!(win > 0);
    assert!(
        matches!(decode(&fwd), Control::Open { pkg: ref got, phone: None, .. } if got == pkg),
        "helper must get the Open minus phone"
    );
    let opened = opened(win, 1280, 800);
    helper.send(opened.clone());
    assert_eq!(recv(&mut client).await, Some(opened));
    (client, win)
}

async fn status(sock: &Path) -> StatusReport {
    let mut client = UnixStream::connect(sock).await.unwrap();
    send(&mut client, &control(0, Control::Status)).await;
    match recv(&mut client).await.map(|f| decode(&f)) {
        Some(Control::StatusReport(report)) => report,
        _ => panic!("no status report"),
    }
}

/// `lantern mcp` as lanternd sees it: an `agent` first frame, then `agent_call`s numbered from
/// 1, each answered by the `agent_reply` with its id.
struct FakeAgent {
    stream: UnixStream,
    next_id: u64,
}

type Reply = Result<AgentResult, AgentError>;

impl FakeAgent {
    async fn connect(sock: &Path) -> Self {
        let mut stream = UnixStream::connect(sock).await.unwrap();
        send(&mut stream, &control(0, Control::Agent)).await;
        Self { stream, next_id: 1 }
    }

    /// Sends `call`; returns its id.
    async fn call(&mut self, call: AgentCall) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        send(
            &mut self.stream,
            &control(0, Control::AgentCall { id, call }),
        )
        .await;
        id
    }

    /// The next `agent_reply`, within `STEP`: (id, ok or err).
    async fn next_reply(&mut self) -> (u64, Reply) {
        let frame = recv(&mut self.stream).await.expect("agent got EOF");
        assert_eq!((frame.kind, frame.stream), (Kind::Control, 0));
        match Control::decode(&frame.payload).unwrap() {
            Control::AgentReply {
                id,
                ok: Some(ok),
                err: None,
            } => (id, Ok(ok)),
            Control::AgentReply {
                id,
                ok: None,
                err: Some(err),
            } => (id, Err(err)),
            _ => panic!("agent got a frame that is not one agent_reply"),
        }
    }

    /// Waits (`STEP`) for the reply to `id`; it must be the next reply (no stray reply first).
    async fn reply(&mut self, id: u64) -> Reply {
        let (got, reply) = self.next_reply().await;
        assert_eq!(got, id, "a reply for another id came first");
        reply
    }

    async fn ask(&mut self, call: AgentCall) -> Reply {
        let id = self.call(call).await;
        self.reply(id).await
    }
}

fn err_code(reply: Reply) -> (String, String) {
    match reply {
        Err(AgentError { code, msg, .. }) => (code, msg),
        Ok(_) => panic!("expected an error reply"),
    }
}

fn open_app(pkg: &str, user: Option<u32>) -> AgentCall {
    AgentCall::OpenApp {
        serial: "dev".into(),
        pkg: pkg.into(),
        user,
    }
}

fn list_windows() -> AgentCall {
    AgentCall::ListWindows { serial: None }
}

type App = (String, u32, String);

/// Polls `list_apps` on `dev` until it reports `synced` with `n` apps.
async fn apps_until(agent: &mut FakeAgent, n: usize) -> Vec<App> {
    apps_matching(agent, |apps| apps.len() == n).await
}

/// Polls `list_apps` on `dev` until it reports `synced` with apps that `ok` accepts.
async fn apps_matching(agent: &mut FakeAgent, ok: impl Fn(&[App]) -> bool) -> Vec<App> {
    let deadline = Instant::now() + STEP;
    loop {
        let reply = agent
            .ask(AgentCall::ListApps {
                serial: "dev".into(),
            })
            .await;
        if let Ok(AgentResult::Apps {
            synced: true, apps, ..
        }) = reply
        {
            let apps: Vec<App> = apps.into_iter().map(|a| (a.pkg, a.user, a.label)).collect();
            if ok(&apps) {
                return apps;
            }
        }
        assert!(Instant::now() < deadline, "apps never matched");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn has(apps: &[App], pkg: &str, user: u32) -> bool {
    apps.iter().any(|(p, u, _)| p == pkg && *u == user)
}

/// Small limits for timing tests; the rest are the defaults.
fn limits_with(f: impl FnOnce(&mut AgentLimits)) -> AgentLimits {
    let mut limits = AgentLimits::default();
    f(&mut limits);
    limits
}

// ---------------------------------------------------------------------------------------------

#[test]
fn limits_are_decision_17s() {
    let l = AgentLimits::default();
    assert_eq!(l.tree, Duration::from_secs(10));
    assert_eq!(l.shot, Duration::from_secs(5));
    assert_eq!(l.open, Duration::from_secs(20));
    assert_eq!(l.close, Duration::from_secs(5));
    assert_eq!(l.user_pause, Duration::from_secs(3));
    assert_eq!(l.ime_settle, Duration::from_millis(300));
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
    assert_eq!(seen, [("dev".into(), SETTINGS.into(), 0, None)]);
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
        [("dev".into(), "com.example.none".into(), 0, None)]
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
    assert_eq!(
        agent.ask(type_text(win, SECRET)).await,
        done(win, 1280, 800)
    );
    assert!(helper
        .drain()
        .await
        .iter()
        .any(|f| f.stream == win && is_commit(f, SECRET)));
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
/// How far apart two frames sent by one task with a delay between them may arrive closer than
/// that delay (each is timestamped when the test reads it, not when lanternd sent it).
const JITTER: Duration = Duration::from_millis(30);
/// A 1×1 PNG, base64.
const PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

impl FakeHelper {
    /// The next frame within `d`, if any.
    async fn within(&mut self, d: Duration) -> Option<Frame> {
        timeout(d, self.from_daemon.recv()).await.ok().flatten()
    }

    /// The daemon sends this helper nothing for `d`.
    async fn assert_quiet(&mut self, d: Duration) {
        if let Some(f) = self.within(d).await {
            panic!("helper got a frame: {:?} on stream {}", f.kind, f.stream);
        }
    }

    /// Every frame until the daemon is quiet for 300 ms.
    async fn drain(&mut self) -> Vec<Frame> {
        let mut got = Vec::new();
        while let Some(f) = self.within(Duration::from_millis(300)).await {
            got.push(f);
        }
        got
    }
}

fn input(win: u32, event: InputEvent) -> Frame {
    Frame {
        kind: Kind::Input,
        stream: win,
        payload: event.encode(),
    }
}

/// His pointer event (a mouse: id 0, button 1) on window `win`.
fn his(win: u32, action: PointerAction) -> Frame {
    input(
        win,
        InputEvent::Pointer {
            action,
            id: 0,
            x: 0.25,
            y: 0.25,
            buttons: 1,
            pressure: 1.0,
        },
    )
}

/// The input event of `f`, if it is one.
fn event(f: &Frame) -> Option<InputEvent> {
    (f.kind == Kind::Input).then(|| InputEvent::decode(&f.payload).unwrap())
}

/// The pointer action, id and point of `f`, if it is a pointer event.
fn ptr(f: &Frame) -> Option<(PointerAction, u64, f32, f32)> {
    match event(f)? {
        InputEvent::Pointer {
            action, id, x, y, ..
        } => Some((action, id, x, y)),
        _ => None,
    }
}

fn is_focus(f: &Frame) -> bool {
    f.kind == Kind::Control && matches!(decode(f), Control::Focus { .. })
}

fn is_commit(f: &Frame, text: &str) -> bool {
    f.kind == Kind::Control
        && matches!(decode(f), Control::Ime { op: ImeOp::Commit, text: ref t } if t == text)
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

#[tokio::test]
async fn type_after_a_tap_waits_for_the_keyboard() {
    let (daemon, mut helper, (_c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let settle = AgentLimits::default().ime_settle;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(companion_ready(None));
    sync(&mut agent, &mut helper, w2).await;
    let id = agent.call(tap(w2, 1, 1)).await;
    assert_eq!(
        ptr(&helper.next().await).map(|p| p.0),
        Some(PointerAction::Down)
    );
    let down_at = Instant::now();
    helper.next().await;
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    let id = agent.call(type_text(w2, "x")).await;
    let commit = helper.next().await;
    assert!(
        is_commit(&commit, "x") && commit.stream == w2,
        "commit first, on w2"
    );
    assert!(
        down_at.elapsed() + JITTER >= settle,
        "the commit came {:?} after the tap's down",
        down_at.elapsed()
    );
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    // Typing in w1 after a tap in w2: focus w1 first, then the commit after the settle.
    assert_eq!(agent.ask(tap(w2, 1, 1)).await, done(w2, 720, 1440));
    helper.next().await;
    helper.next().await;
    let id = agent.call(type_text(w1, "y")).await;
    let focus = helper.next().await;
    assert!(is_focus(&focus) && focus.stream == w1, "focus on w1 first");
    let focused_at = Instant::now();
    let commit = helper.next().await;
    assert!(is_commit(&commit, "y") && commit.stream == w1);
    assert!(
        focused_at.elapsed() + JITTER >= settle,
        "commit before the settle"
    );
    assert_eq!(agent.reply(id).await, done(w1, 720, 1440));
    helper.assert_quiet(Duration::from_millis(100)).await;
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
async fn type_focuses_then_commits_and_restores_his_focus() {
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let settle = AgentLimits::default().ime_settle;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(companion_ready(None));
    sync(&mut agent, &mut helper, w2).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let id = agent.call(type_text(w2, "Lantern test")).await;
    let first = helper.next().await;
    assert!(is_focus(&first) && first.stream == w2, "focus on w2 first");
    let focused_at = Instant::now();
    let commit = helper.next().await;
    assert!(is_commit(&commit, "Lantern test") && commit.stream == w2);
    assert!(
        focused_at.elapsed() + JITTER >= settle,
        "commit before the settle"
    );
    let committed_at = Instant::now();
    let restore = helper.next().await;
    assert!(
        is_focus(&restore) && restore.stream == w1,
        "his window's focus back"
    );
    assert!(
        committed_at.elapsed() + JITTER >= settle,
        "restore {:?} after the commit",
        committed_at.elapsed()
    );
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    helper.assert_quiet(Duration::from_millis(100)).await;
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

#[tokio::test]
async fn type_is_refused_while_locked_or_without_the_keyboard() {
    let (daemon, mut helper, (_c1, w1), _two) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    // No companion state yet.
    assert_eq!(
        err_code(agent.ask(type_text(w1, "x")).await).0,
        code::KEYBOARD_UNAVAILABLE
    );
    helper.send(companion_ready(Some("keyboard off in Lantern settings")));
    sync(&mut agent, &mut helper, w1).await;
    assert_eq!(
        err_code(agent.ask(type_text(w1, "x")).await).0,
        code::KEYBOARD_UNAVAILABLE
    );
    helper.send(companion_ready(None));
    sync(&mut agent, &mut helper, w1).await;
    let long = "a".repeat(MAX_IME_TEXT + 1);
    assert_eq!(
        err_code(agent.ask(type_text(w1, &long)).await).0,
        code::BAD_REQUEST
    );
    helper.assert_quiet(Duration::from_millis(100)).await;
    assert_eq!(agent.ask(type_text(w1, "x")).await, done(w1, 720, 1440));
    helper.drain().await;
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
    let (daemon, mut helper, opens) = rig(AgentLimits::default()).await;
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
        seen.extend(helper.drain().await);
        // Each action is done (the close waits for a `closed` nobody sends).
        if let Ok(reply) = timeout(Duration::from_millis(100), agent.reply(id)).await {
            assert!(matches!(reply, Ok(AgentResult::Done { .. })));
        }
    }
    assert!(seen.len() > 8, "too few frames seen: {}", seen.len());
    for f in &seen {
        match f.kind {
            Kind::Input => {}
            Kind::Control => {
                let json: serde_json::Value = serde_json::from_slice(&f.payload).unwrap();
                let t = json["t"].as_str().unwrap().to_owned();
                assert!(
                    ["open", "focus", "close", "ime", "ui_tree"].contains(&t.as_str()),
                    "the helper got {t}"
                );
            }
            Kind::Video => panic!("the helper got video"),
        }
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

/// Fix round 3, A-N1 (I-C): a type is finished at its commit; his input during the settle before
/// the restore only drops the restore, and the agent gets `Done`.
#[tokio::test]
async fn his_input_during_the_restore_wait_after_a_commit_is_done_not_user_active() {
    let (daemon, mut helper, (mut c1, w1), (_c2, w2)) = two_windows(AgentLimits::default()).await;
    let mut agent = FakeAgent::connect(&daemon.sock).await;
    helper.send(companion_ready(None));
    sync(&mut agent, &mut helper, w2).await;
    let focus = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, focus)).await;
    let id = agent.call(type_text(w2, "Lantern test")).await;
    let first = helper.next().await;
    assert!(is_focus(&first) && first.stream == w2, "focus on w2 first");
    let commit = helper.next().await;
    assert!(is_commit(&commit, "Lantern test") && commit.stream == w2);
    // His key on w1 within the settle after the commit (before the restore is due).
    let key = input(
        w1,
        InputEvent::Key {
            action: KeyAction::Down,
            keycode: 29,
            meta: 0,
            repeat: 0,
        },
    );
    his_frame(&mut c1, &mut helper, key).await;
    // A PC-focus change after his input does not bring the dropped restore back.
    let again = Control::Focus {
        activation_token: None,
    };
    his_frame(&mut c1, &mut helper, control(w1, again)).await;
    assert_eq!(agent.reply(id).await, done(w2, 720, 1440));
    // No restore focus for that action afterwards.
    helper.assert_quiet(Duration::from_millis(600)).await;
    daemon.shutdown().await;
}
