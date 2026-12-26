//! Fixtures shared by the agent test binaries (`tests/agent.rs`, `tests/mcp.rs`), plus
//! [`start_phones_in`] (a daemon on a given runtime dir, for a restart on the same one). No
//! phone, no adb, no desktop: the daemon runs in-process on a scratch runtime dir and its phones
//! are fake helpers on local TCP sockets.
//!
//! Declared with `#[path = "common/agent_fixture.rs"] mod agent_fixture;` (not through
//! `common/mod.rs`, so the other test binaries do not compile it).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use lantern::adb::{Adb, DeviceEvent};
use lantern::agent_focus::{AgentFocus, Connector, Listed};
use lantern::daemon::control::{OpenFor, Opener};
use lantern::daemon::ipc::{self, AgentLimits};
use lantern::daemon::session::{handshake, HelloOpts, SessionConn};
use lantern::daemon::{serve_with, Parts, RetryPolicy};
use lantern_proto::{
    read_frame_async, write_frame_async, AgentCall, AgentError, AgentResult, Control, Frame,
    InputEvent, Kind, PointerAction, StatusReport,
};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};

pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";
pub const STEP: Duration = Duration::from_secs(2);
pub const SETTINGS: &str = "com.android.settings";
/// The synthetic secret (never a real label).
pub const SECRET: &str = "zq7-agent-secret-5813";

pub static DIRS: AtomicUsize = AtomicUsize::new(0);

/// A fresh, private stand-in for `$XDG_RUNTIME_DIR` (short: socket paths stay under 108 bytes).
pub fn runtime_dir() -> PathBuf {
    let n = DIRS.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lantern-agent-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn control(stream: u32, c: Control) -> Frame {
    Frame {
        kind: Kind::Control,
        stream,
        payload: c.encode(),
    }
}

pub fn open(pkg: &str, user: u32, token: Option<&str>) -> Frame {
    open_frame(pkg, user, token, None)
}

pub fn open_on(pkg: &str, user: u32, phone: &str) -> Frame {
    open_frame(pkg, user, None, Some(phone))
}

pub fn open_frame(pkg: &str, user: u32, token: Option<&str>, phone: Option<&str>) -> Frame {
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
            sound: true,
            mic: true,
        },
    )
}

pub fn decode(f: &Frame) -> Control {
    assert_eq!(f.kind, Kind::Control, "expected a control frame");
    Control::decode(&f.payload).unwrap()
}

pub fn opened(win: u32, w: u32, h: u32) -> Frame {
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

pub fn app(pkg: &str, user: u32, label: &str) -> Frame {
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

pub fn apps_end(count: u32) -> Frame {
    control(0, Control::AppsEnd { count })
}

pub enum HelperCmd {
    Send(Frame),
    Die,
}

/// The fake phone side: handshakes every connection the daemon makes, reports every frame the
/// daemon sends (Hello excluded), writes what the test asks, and can drop the connection.
pub struct FakeHelper {
    pub from_daemon: mpsc::UnboundedReceiver<Frame>,
    pub cmds: mpsc::UnboundedSender<HelperCmd>,
    pub sessions: mpsc::UnboundedReceiver<usize>,
}

impl FakeHelper {
    pub async fn spawn() -> (Self, u16) {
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

    pub fn send(&self, frame: Frame) {
        let _ = self.cmds.send(HelperCmd::Send(frame));
    }

    pub fn die(&self) {
        let _ = self.cmds.send(HelperCmd::Die);
    }

    /// The next frame the daemon sent to the helper.
    pub async fn next(&mut self) -> Frame {
        timeout(STEP, self.from_daemon.recv())
            .await
            .expect("helper received nothing from the daemon")
            .unwrap()
    }

    /// The next frame the daemon sent that is not a `bye`.
    pub async fn next_not_bye(&mut self) -> Frame {
        loop {
            let frame = self.next().await;
            if frame.stream != 0 || decode(&frame) != Control::Bye {
                return frame;
            }
        }
    }

    pub async fn next_session(&mut self) -> usize {
        timeout(STEP, self.sessions.recv())
            .await
            .expect("no helper session")
            .unwrap()
    }
}

pub fn fast_policy() -> RetryPolicy {
    RetryPolicy {
        initial: Duration::from_millis(50),
        max: Duration::from_millis(200),
        stable_after: Duration::from_secs(60),
    }
}

pub struct Daemon {
    pub sock: PathBuf,
    pub stop: Option<oneshot::Sender<()>>,
    pub task: JoinHandle<anyhow::Result<()>>,
    /// The agents' window pids the recording opener lists (set by [`rig_with`]).
    pub pids: Option<AgentPids>,
}

/// Starts `serve_with` on a private runtime dir. With `port`, phone `dev` is online and every
/// session goes to the fake helper on `port`; without, no device ever appears.
pub fn start_daemon_parts(port: Option<u16>, parts: Parts) -> Daemon {
    let ports: Vec<(&str, u16)> = port.map(|port| ("dev", port)).into_iter().collect();
    start_phones(&ports, parts)
}

/// The two-phone daemon: each `(serial, port)` is online from the start and its sessions go to
/// its own fake helper.
pub fn start_phones(ports: &[(&str, u16)], parts: Parts) -> Daemon {
    start_phones_in(&runtime_dir(), ports, parts)
}

/// [`start_phones`] on runtime dir `rt` (added here, not in `tests/agent.rs`): a second daemon
/// on the same dir after the first one's shutdown replaces its stale socket.
pub fn start_phones_in(rt: &Path, ports: &[(&str, u16)], parts: Parts) -> Daemon {
    let rt = rt.to_path_buf();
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
        pids: None,
    }
}

impl Daemon {
    /// The recording opener's pid listing (only a [`rig_with`] daemon has one).
    pub fn pids(&self) -> &AgentPids {
        self.pids.as_ref().expect("a rig daemon")
    }

    pub async fn shutdown(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

/// One open the opener was asked for: `(serial, pkg, user, token, for an agent)`.
pub type Open = (String, String, u32, Option<String>, bool);

/// Every open the opener was asked for.
pub type Opens = Arc<Mutex<Vec<Open>>>;

pub fn recording_opener() -> (Opener, Opens) {
    recording_opener_with(None)
}

/// lanternd's listing of the agents' window processes (the one Lantern's KWin script reads),
/// as the recording opener fills it: each agent open lists `pid` (by default this test
/// process, whose connections are the fake windows) as a real spawn lists its child, until
/// [`AgentPids::his_turn`] (the agent's window process has claimed its app: the windows that
/// connect next are his). The hub classifies a window by its connection's peer pid when it
/// claims its app.
#[derive(Clone)]
pub struct AgentPids {
    pub focus: AgentFocus,
    pid: Arc<AtomicU32>,
    listed: Arc<Mutex<Vec<Listed>>>,
}

impl AgentPids {
    pub fn new() -> Self {
        let never: Connector = Arc::new(|| Box::pin(async { Err(zbus::Error::Unsupported) }));
        Self {
            focus: AgentFocus::new(PathBuf::from("/nonexistent"), never),
            pid: Arc::new(AtomicU32::new(std::process::id())),
            listed: Arc::default(),
        }
    }

    /// The next agent opens list `pid` (one that is not this test process: the agent's spawn
    /// is another process than every fake window).
    pub fn spawning_as(&self, pid: u32) {
        self.pid.store(pid, Ordering::SeqCst);
    }

    /// The agents' spawns so far have exited: nothing is listed.
    pub fn his_turn(&self) {
        self.listed.lock().unwrap().clear();
    }

    fn spawned(&self) {
        let pid = self.pid.load(Ordering::SeqCst);
        self.listed.lock().unwrap().push(self.focus.register(pid));
    }
}

impl Default for AgentPids {
    fn default() -> Self {
        Self::new()
    }
}

/// The recording opener; with `pids`, an agent's open lists its pid there.
pub fn recording_opener_with(pids: Option<AgentPids>) -> (Opener, Opens) {
    let opens: Opens = Arc::default();
    let seen = opens.clone();
    let opener: Opener = Arc::new(
        move |serial: &str, pkg: &str, user: u32, open_for: OpenFor<'_>| {
            if let Some(pids) = pids.as_ref().filter(|_| open_for.is_agent()) {
                pids.spawned();
            }
            seen.lock().unwrap().push((
                serial.to_owned(),
                pkg.to_owned(),
                user,
                open_for.token().map(str::to_owned),
                open_for.is_agent(),
            ));
        },
    );
    (opener, opens)
}

/// Parts with the recording opener listing agents' pids in `pids` (and the hub reading them).
pub fn agent_parts(limits: AgentLimits, pids: &AgentPids) -> (Parts, Opens) {
    let (opener, opens) = recording_opener_with(Some(pids.clone()));
    let parts = Parts {
        opener: Some(opener),
        agent_limits: limits,
        agent_focus: Some(pids.focus.clone()),
        ..Default::default()
    };
    (parts, opens)
}

/// Waits until the opener has been asked `n` times; returns what it saw.
pub async fn opens_until(opens: &Opens, n: usize) -> Vec<Open> {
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
pub async fn rig(limits: AgentLimits) -> (Daemon, FakeHelper, Opens) {
    rig_with(limits, |_| {}).await
}

pub async fn rig_with(
    limits: AgentLimits,
    more: impl FnOnce(&mut Parts),
) -> (Daemon, FakeHelper, Opens) {
    let (mut helper, port) = FakeHelper::spawn().await;
    let pids = AgentPids::new();
    let (mut parts, opens) = agent_parts(limits, &pids);
    more(&mut parts);
    let mut daemon = start_daemon_parts(Some(port), parts);
    daemon.pids = Some(pids);
    helper.next_session().await;
    (daemon, helper, opens)
}

pub async fn send(client: &mut UnixStream, frame: &Frame) {
    write_frame_async(client, frame).await.unwrap();
}

/// The next frame the daemon sent this client; `None` is EOF.
pub async fn recv(client: &mut UnixStream) -> Option<Frame> {
    timeout(STEP, read_frame_async(client))
        .await
        .expect("client got neither a frame nor EOF")
        .unwrap_or(None)
}

pub async fn assert_eof(client: &mut UnixStream) {
    let got = recv(client).await;
    assert!(got.is_none(), "expected EOF, got a frame");
}

/// Reads (and drops) frames until EOF, within `STEP`.
pub async fn drain_to_eof(client: &mut UnixStream) -> usize {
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
pub async fn assert_quiet_client(client: &mut UnixStream) {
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
pub async fn start_window(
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
pub async fn open_window(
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
pub async fn open_window_on(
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

pub async fn status(sock: &Path) -> StatusReport {
    let mut client = UnixStream::connect(sock).await.unwrap();
    send(&mut client, &control(0, Control::Status)).await;
    match recv(&mut client).await.map(|f| decode(&f)) {
        Some(Control::StatusReport(report)) => report,
        _ => panic!("no status report"),
    }
}

/// `lantern mcp` as lanternd sees it: an `agent` first frame, then `agent_call`s numbered from
/// 1, each answered by the `agent_reply` with its id.
pub struct FakeAgent {
    pub stream: UnixStream,
    pub next_id: u64,
}

pub type Reply = Result<AgentResult, AgentError>;

impl FakeAgent {
    pub async fn connect(sock: &Path) -> Self {
        let mut stream = UnixStream::connect(sock).await.unwrap();
        send(&mut stream, &control(0, Control::Agent)).await;
        Self { stream, next_id: 1 }
    }

    /// Sends `call`; returns its id.
    pub async fn call(&mut self, call: AgentCall) -> u64 {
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
    pub async fn next_reply(&mut self) -> (u64, Reply) {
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
    pub async fn reply(&mut self, id: u64) -> Reply {
        let (got, reply) = self.next_reply().await;
        assert_eq!(got, id, "a reply for another id came first");
        reply
    }

    pub async fn ask(&mut self, call: AgentCall) -> Reply {
        let id = self.call(call).await;
        self.reply(id).await
    }
}

pub fn err_code(reply: Reply) -> (String, String) {
    match reply {
        Err(AgentError { code, msg, .. }) => (code, msg),
        Ok(_) => panic!("expected an error reply"),
    }
}

pub fn open_app(pkg: &str, user: Option<u32>) -> AgentCall {
    AgentCall::OpenApp {
        serial: "dev".into(),
        pkg: pkg.into(),
        user,
    }
}

pub fn list_windows() -> AgentCall {
    AgentCall::ListWindows { serial: None }
}

pub type App = (String, u32, String);

/// Polls `list_apps` on `dev` until it reports `synced` with `n` apps.
pub async fn apps_until(agent: &mut FakeAgent, n: usize) -> Vec<App> {
    apps_matching(agent, |apps| apps.len() == n).await
}

/// Polls `list_apps` on `dev` until it reports `synced` with apps that `ok` accepts.
pub async fn apps_matching(agent: &mut FakeAgent, ok: impl Fn(&[App]) -> bool) -> Vec<App> {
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

pub fn has(apps: &[App], pkg: &str, user: u32) -> bool {
    apps.iter().any(|(p, u, _)| p == pkg && *u == user)
}

/// Small limits for timing tests; the rest are the defaults.
pub fn limits_with(f: impl FnOnce(&mut AgentLimits)) -> AgentLimits {
    let mut limits = AgentLimits::default();
    f(&mut limits);
    limits
}

impl FakeHelper {
    /// The next frame within `d`, if any.
    pub async fn within(&mut self, d: Duration) -> Option<Frame> {
        timeout(d, self.from_daemon.recv()).await.ok().flatten()
    }

    /// The daemon sends this helper nothing for `d`.
    pub async fn assert_quiet(&mut self, d: Duration) {
        if let Some(f) = self.within(d).await {
            panic!("helper got a frame: {:?} on stream {}", f.kind, f.stream);
        }
    }

    /// Every frame until the daemon is quiet for 300 ms.
    pub async fn drain(&mut self) -> Vec<Frame> {
        let mut got = Vec::new();
        while let Some(f) = self.within(Duration::from_millis(300)).await {
            got.push(f);
        }
        got
    }
}

pub fn input(win: u32, event: InputEvent) -> Frame {
    Frame {
        kind: Kind::Input,
        stream: win,
        payload: event.encode(),
    }
}

/// His pointer event (a mouse: id 0, button 1) on window `win`.
pub fn his(win: u32, action: PointerAction) -> Frame {
    input(
        win,
        InputEvent::Pointer {
            action,
            id: 0,
            x: 0.25,
            y: 0.25,
            // As the window sends it: an up or cancel carries the buttons still down (none).
            buttons: u32::from(matches!(action, PointerAction::Down | PointerAction::Move)),
            pressure: 1.0,
        },
    )
}

/// The input event of `f`, if it is one.
pub fn event(f: &Frame) -> Option<InputEvent> {
    (f.kind == Kind::Input).then(|| InputEvent::decode(&f.payload).unwrap())
}

/// The pointer action, id and point of `f`, if it is a pointer event.
pub fn ptr(f: &Frame) -> Option<(PointerAction, u64, f32, f32)> {
    match event(f)? {
        InputEvent::Pointer {
            action, id, x, y, ..
        } => Some((action, id, x, y)),
        _ => None,
    }
}
