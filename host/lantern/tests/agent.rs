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
    AgentWindow, CloseReason, Control, DaemonCmd, Frame, Kind, LockReason, PhoneState,
    StatusReport,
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
    let (_client, win) = start_window(&daemon.sock, &mut helper, "com.example.zq7secret", 0).await;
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
    daemon.shutdown().await;
    let log = capture.log.without_timestamps();
    assert!(log.contains("agent call"), "no agent call line");
    assert!(log.contains("com.example.zq7secret"), "packages are logged");
    let leaks = log
        .lines()
        .filter(|line| line.contains("5813") && !line.contains(": helper app pkg="))
        .count();
    // Not printing the lines: they would carry the text this test says is absent.
    assert_eq!(leaks, 0, "a label reached a log line");
}
