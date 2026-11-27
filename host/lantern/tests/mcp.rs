//! `lantern mcp` as a client runs it: the real binary on pipes, talking to an in-process daemon
//! (`serve_with`) whose phone is a fake helper. Every `lantern mcp` gets a scratch 0700
//! `XDG_RUNTIME_DIR` (so it can only reach this test's daemon), scratch XDG dirs, a dead
//! `DBUS_SESSION_BUS_ADDRESS` and `LANTERN_ADB` pointing at a missing path, and is killed when
//! its guard drops.

#[path = "common/agent_fixture.rs"]
mod agent_fixture;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_fixture::*;
use lantern::daemon::Parts;
use lantern::unlock::{AgentUnlock, LockEvent};
use lantern_proto::{
    ClipText, CompanionState, Control, LockRead, NotifText, PointerAction, UiTreeJson, MAX_CLIP,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::mpsc;
use tokio::time::{timeout, Instant};

static SCRATCH: AtomicUsize = AtomicUsize::new(0);

/// A scratch home for one test: `run` (the 0700 runtime dir), the XDG dirs, `mcp.err`.
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let n = SCRATCH.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lantern-mcp-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["run", "data", "config", "state", "cache"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        Scratch { root }
    }

    fn run(&self) -> PathBuf {
        self.root.join("run")
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(self.root.join("mcp.err")).unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A running `lantern mcp`, killed on drop.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    /// Answers read while waiting for another id.
    early: HashMap<String, Value>,
    next_id: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl Mcp {
    fn spawn(scratch: &Scratch, log: &str) -> Mcp {
        let root = &scratch.root;
        let err = std::fs::File::create(root.join("mcp.err")).unwrap();
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_lantern"))
            .arg("mcp")
            .env("XDG_RUNTIME_DIR", scratch.run())
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", root.join("no-bus").display()),
            )
            .env("LANTERN_ADB", root.join("no-adb"))
            .env_remove("LANTERN_SERIAL")
            .env("LANTERN_LOG", log)
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(err))
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Mcp {
            child,
            stdin,
            lines,
            early: HashMap::new(),
            next_id: 1,
        }
    }

    async fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(line.as_bytes()).await.unwrap();
        stdin.write_all(b"\n").await.unwrap();
        stdin.flush().await.unwrap();
    }

    /// Sends request `method` with `params`; returns its id.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = json!(self.next_id);
        self.next_id += 1;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send_line(&line.to_string()).await;
        id
    }

    async fn notify(&mut self, method: &str) {
        let line = json!({"jsonrpc": "2.0", "method": method});
        self.send_line(&line.to_string()).await;
    }

    /// The next stdout line, parsed (every line must be one JSON-RPC 2.0 response).
    async fn next_line(&mut self, within: Duration) -> Value {
        let line = timeout(within, self.lines.next_line())
            .await
            .expect("lantern mcp answered nothing in time")
            .unwrap()
            .expect("lantern mcp closed stdout");
        let v: Value = serde_json::from_str(&line).expect("a stdout line is not JSON");
        assert_eq!(v["jsonrpc"], "2.0");
        assert!(v.get("result").is_some() != v.get("error").is_some());
        v
    }

    /// The answer to request `id`, within `within`.
    async fn answer_within(&mut self, id: &Value, within: Duration) -> Value {
        let key = id.to_string();
        if let Some(v) = self.early.remove(&key) {
            return v;
        }
        let deadline = Instant::now() + within;
        loop {
            let v = self
                .next_line(deadline.saturating_duration_since(Instant::now()))
                .await;
            let got = v["id"].to_string();
            if got == key {
                return v;
            }
            assert!(
                self.early.insert(got, v).is_none(),
                "two answers for one id"
            );
        }
    }

    async fn answer(&mut self, id: &Value) -> Value {
        self.answer_within(id, STEP).await
    }

    async fn initialize(&mut self) {
        let id = self
            .request(
                "initialize",
                json!({"protocolVersion": "2025-06-18", "capabilities": {},
                       "clientInfo": {"name": "test", "version": "0"}}),
            )
            .await;
        let v = self.answer(&id).await;
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        self.notify("notifications/initialized").await;
    }

    /// Sends `tools/call`; returns its id.
    async fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": args}))
            .await
    }

    /// The `CallToolResult` of tool call `id`.
    async fn result(&mut self, id: &Value) -> Value {
        let v = self.answer(id).await;
        v.get("result")
            .cloned()
            .expect("a protocol error, not a tool result")
    }

    async fn tool(&mut self, name: &str, args: Value) -> Value {
        let id = self.call(name, args).await;
        self.result(&id).await
    }

    async fn close_stdin(&mut self) {
        self.stdin = None;
    }
}

/// The window id of a `done` tool result.
fn text_of_done(result: &Value) -> u32 {
    let body = text(result);
    assert_eq!(body["op"], "done", "{body}");
    body["win"].as_u64().unwrap() as u32
}

/// The first text item of a tool result, parsed.
fn text(result: &Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// A tool result's error code (it must be an error).
fn error_code(result: &Value) -> String {
    assert_eq!(result["isError"], true, "expected a refusal");
    text(result)["error"].as_str().unwrap().to_owned()
}

fn two_nodes(id: u64, win: u32) -> lantern_proto::Frame {
    tree_frame(
        id,
        win,
        r#"[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test","b":[24,96,696,160],"f":"cn"}]"#,
    )
}

fn tree_frame(id: u64, win: u32, nodes: &str) -> lantern_proto::Frame {
    control(
        0,
        Control::UiTreeResult {
            id,
            win,
            w: 720,
            h: 1440,
            nodes: Some(UiTreeJson::new(nodes.into())),
            truncated: false,
            error: None,
            code: None,
        },
    )
}

/// The `ui_tree` the helper got next: (its id, its window).
async fn ui_tree(helper: &mut FakeHelper) -> (u64, u32) {
    let f = helper.next_not_bye().await;
    assert_eq!(f.stream, 0);
    match decode(&f) {
        Control::UiTree { id, win } => (id, win),
        _ => panic!("the helper got something else than ui_tree"),
    }
}

/// A daemon on `scratch`'s runtime dir with phone `dev` on a fresh fake helper.
async fn daemon_in(scratch: &Scratch) -> (Daemon, FakeHelper) {
    daemon_with(scratch, |_| {}).await
}

/// [`daemon_in`] with `f` applied to its parts first.
async fn daemon_with(scratch: &Scratch, f: impl FnOnce(&mut Parts)) -> (Daemon, FakeHelper) {
    let (mut helper, port) = FakeHelper::spawn().await;
    let (opener, _) = recording_opener();
    let mut parts = Parts {
        opener: Some(opener),
        ..Default::default()
    };
    f(&mut parts);
    let daemon = start_phones_in(&scratch.run(), &[("dev", port)], parts);
    helper.next_session().await;
    (daemon, helper)
}

/// The test plays lanternd's unlock prompt (Plan 7): its lock events and answers' channels,
/// held so the prompt counts as running.
struct Prompt {
    _events: mpsc::UnboundedReceiver<LockEvent>,
    _answers: mpsc::UnboundedSender<AgentUnlock>,
}

fn with_prompt(parts: &mut Parts) -> Prompt {
    let (events_tx, events) = mpsc::unbounded_channel();
    let (answers, answers_rx) = mpsc::unbounded_channel();
    parts.lock_events = Some(events_tx);
    parts.agent_unlocks = Some(answers_rx);
    Prompt {
        _events: events,
        _answers: answers,
    }
}

/// The next frame the helper got, on stream 0, decoded (`bye`s skipped).
async fn helper_control(helper: &mut FakeHelper) -> Control {
    let f = helper.next_not_bye().await;
    assert_eq!(f.stream, 0, "8b's helper frames go on stream 0");
    decode(&f)
}

const NOTIF_KEY: &str = "0123456789abcdef0123456789abcd01";
const NOTIF_TITLE: &str = "Lantern test notif-title-4407";
const NOTIF_TEXT: &str = "Lantern test notif-text-9921";

fn notif_frame(key: &str) -> lantern_proto::Frame {
    control(
        0,
        Control::Notif {
            key: key.into(),
            pkg: SETTINGS.into(),
            user: 0,
            title: NotifText::new(NOTIF_TITLE.into()),
            text: NotifText::new(NOTIF_TEXT.into()),
            when: 1234,
            silent: false,
        },
    )
}

/// `list_notifications` on `dev` until it lists `n` notifications; the last answer's body.
async fn notifs_until(mcp: &mut Mcp, n: usize) -> Value {
    let deadline = Instant::now() + STEP;
    loop {
        let r = mcp
            .tool("list_notifications", json!({"serial": "dev"}))
            .await;
        if r["isError"] == false {
            let body = text(&r);
            if body["notifications"].as_array().unwrap().len() == n {
                return body;
            }
        }
        assert!(Instant::now() < deadline, "never {n} notifications listed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// `list_windows` until window `win` is listed (its id then counts on this connection).
async fn list_until(mcp: &mut Mcp, win: u32) {
    let deadline = Instant::now() + STEP;
    loop {
        let r = mcp.tool("list_windows", json!({})).await;
        if r["isError"] == false {
            let listed = text(&r)["windows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["win"] == win);
            if listed {
                return;
            }
        }
        assert!(Instant::now() < deadline, "window {win} never listed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn path_has_no_daemon(p: &Path) -> bool {
    !lantern::daemon::ipc::socket_path_in(p).exists()
}

// ---------------------------------------------------------------------------------------------

/// With no lanternd running, every stdout line is one JSON-RPC response and no argument (the
/// SECRET serial, text and key, also of Plan 8b's five tools) is echoed in an answer or in
/// stderr. Clipboard and notification text flowing from a phone is checked against stderr by
/// `end_to_end_clipboard` and `end_to_end_notifications`, which run with lanternd.
#[tokio::test]
async fn stdout_is_only_protocol() {
    let scratch = Scratch::new();
    assert!(path_has_no_daemon(&scratch.run()));
    let mut mcp = Mcp::spawn(&scratch, "debug");
    let mut ids = vec![];
    ids.push(
        mcp.request("initialize", json!({"protocolVersion": "2025-06-18"}))
            .await,
    );
    mcp.notify("notifications/initialized").await;
    ids.push(mcp.request("tools/list", json!({})).await);
    ids.push(mcp.call("list_phones", json!({})).await);
    // Arguments that must never reach a log line or a message.
    ids.push(mcp.call("connect_phone", json!({"serial": SECRET})).await);
    ids.push(
        mcp.call("open_app", json!({"serial": SECRET, "package": 5}))
            .await,
    );
    ids.push(
        mcp.call("type_text", json!({"window": 1, "text": SECRET}))
            .await,
    );
    // Plan 8b's five tools (lanternd is not running: each a not_connected tool error, which
    // shows only that their arguments are not echoed; see the doc comment).
    ids.push(mcp.call("unlock_phone", json!({"serial": SECRET})).await);
    ids.push(mcp.call("read_clipboard", json!({"serial": SECRET})).await);
    ids.push(
        mcp.call("write_clipboard", json!({"serial": SECRET, "text": SECRET}))
            .await,
    );
    ids.push(
        mcp.call("list_notifications", json!({"serial": SECRET}))
            .await,
    );
    ids.push(
        mcp.call(
            "open_notification",
            json!({"serial": SECRET, "key": SECRET}),
        )
        .await,
    );
    ids.push(mcp.request("ping", json!({})).await);
    ids.push(mcp.request("resources/list", json!({})).await);
    mcp.close_stdin().await;
    let status = timeout(Duration::from_secs(10), mcp.child.wait())
        .await
        .expect("lantern mcp did not exit after stdin ended")
        .unwrap();
    assert!(status.success());
    // Every stdout line is a JSON-RPC 2.0 response to one request, each answered once.
    let mut answered = HashMap::new();
    let mut all = String::new();
    while let Ok(Some(line)) = mcp.lines.next_line().await {
        all.push_str(&line);
        let v: Value = serde_json::from_str(&line).expect("stdout holds a non-JSON line");
        assert_eq!(v["jsonrpc"], "2.0");
        assert!(v.get("result").is_some() != v.get("error").is_some());
        assert!(
            answered.insert(v["id"].to_string(), v.clone()).is_none(),
            "two answers for one id"
        );
    }
    assert_eq!(answered.len(), ids.len());
    for id in &ids {
        assert!(answered.contains_key(&id.to_string()), "no answer for {id}");
    }
    let get = |id: &Value| answered[&id.to_string()].clone();
    assert_eq!(get(&ids[0])["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        get(&ids[1])["result"]["tools"].as_array().unwrap().len(),
        20
    );
    assert_eq!(error_code(&get(&ids[2])["result"]), "not_connected");
    assert_eq!(error_code(&get(&ids[3])["result"]), "not_connected");
    assert_eq!(error_code(&get(&ids[4])["result"]), "bad_request");
    assert_eq!(error_code(&get(&ids[5])["result"]), "no_window");
    for (i, tool) in [
        "unlock_phone",
        "read_clipboard",
        "write_clipboard",
        "list_notifications",
        "open_notification",
    ]
    .iter()
    .enumerate()
    {
        // They name no window: sent to lanternd (here: none) at once, never refused no_window.
        assert_eq!(
            error_code(&get(&ids[6 + i])["result"]),
            "not_connected",
            "{tool}"
        );
    }
    assert_eq!(get(&ids[11])["result"], json!({}));
    assert_eq!(get(&ids[12])["error"]["code"], -32601);
    // The logs are on stderr: the calls by tool and id, nothing of their arguments.
    let err = scratch.stderr();
    assert!(
        err.contains("mcp: call list_phones id=3 ok=false"),
        "stderr has no call log"
    );
    assert!(err.contains("mcp: call connect_phone id=4 ok=false"));
    assert!(
        err.contains("mcp: call write_clipboard id=")
            && err.contains("mcp: call open_notification id=")
    );
    assert!(!err.contains("5813"), "an argument reached the log");
    assert!(!all.contains("5813"), "an argument came back in an answer");
}

/// `write_clipboard` then `read_clipboard` through `lantern mcp` (at `LANTERN_LOG=debug`):
/// the write reaches the fake helper as one `clip_write` with the text, answered `{serial,
/// written: true}`; the read's `clip_result` text and `sensitive` come back in the text item's
/// JSON. Neither text reaches `lantern mcp`'s stderr.
#[tokio::test]
async fn end_to_end_clipboard() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let mut mcp = Mcp::spawn(&scratch, "debug");
    mcp.initialize().await;
    let id = mcp
        .call("write_clipboard", json!({"serial": "dev", "text": SECRET}))
        .await;
    let Control::ClipWrite { id: rid, text: got } = helper_control(&mut helper).await else {
        panic!("the helper got something else than clip_write");
    };
    assert!(got.expose() == SECRET, "the helper got another text");
    let written = Control::ClipResult {
        id: rid,
        text: None,
        sensitive: false,
        code: None,
        error: None,
    };
    helper.send(control(0, written));
    let r = mcp.result(&id).await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(text(&r), json!({"serial": "dev", "written": true}));

    let read = "Lantern test clip-7316";
    let id = mcp.call("read_clipboard", json!({"serial": "dev"})).await;
    let Control::ClipRead { id: rid } = helper_control(&mut helper).await else {
        panic!("the helper got something else than clip_read");
    };
    let clip = Control::ClipResult {
        id: rid,
        text: Some(ClipText::new(read.into())),
        sensitive: true,
        code: None,
        error: None,
    };
    helper.send(control(0, clip));
    let r = mcp.result(&id).await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(
        text(&r),
        json!({"serial": "dev", "text": read, "sensitive": true})
    );
    // An empty clipboard: text null.
    let id = mcp.call("read_clipboard", json!({"serial": "dev"})).await;
    let Control::ClipRead { id: rid } = helper_control(&mut helper).await else {
        panic!("the helper got something else than clip_read");
    };
    let empty = Control::ClipResult {
        id: rid,
        text: None,
        sensitive: false,
        code: None,
        error: None,
    };
    helper.send(control(0, empty));
    assert_eq!(
        text(&mcp.result(&id).await),
        json!({"serial": "dev", "text": null, "sensitive": false})
    );
    drop(mcp);
    let err = scratch.stderr();
    assert!(
        err.contains("mcp: call read_clipboard id=")
            && err.contains("mcp: call write_clipboard id="),
        "stderr has no call log"
    );
    assert!(
        !err.contains(SECRET) && !err.contains("5813"),
        "the written text reached stderr"
    );
    assert!(!err.contains("clip-7316"), "the read text reached stderr");
    daemon.shutdown().await;
}

/// How long a 6 MiB line may take through `lantern mcp` and lanternd (debug build, and the
/// workspace's tests running in parallel): parsing, encoding and framing it is not instant.
const BIG: Duration = Duration::from_secs(30);

/// The next helper frame that is not a `bye`, within [`BIG`].
async fn big_helper_control(helper: &mut FakeHelper) -> Control {
    loop {
        let f = timeout(BIG, helper.from_daemon.recv())
            .await
            .expect("helper received nothing from the daemon")
            .unwrap();
        if f.stream == 0 && decode(&f) == Control::Bye {
            continue;
        }
        assert_eq!(f.stream, 0, "8b's helper frames go on stream 0");
        return decode(&f);
    }
}

/// Fix round 1 F1: a `write_clipboard` of exactly `MAX_CLIP` bytes of worst-case text (each
/// byte a control character, six bytes once JSON-escaped) fits `lantern mcp`'s line and reaches
/// the helper whole; one byte more is answered `too_large` by lanternd, under the request's own
/// id (not a `message too large` with a null id).
#[tokio::test]
async fn write_clipboard_of_max_clip_reaches_lanternd() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    let max = "\u{1}".repeat(MAX_CLIP);
    let args = json!({"serial": "dev", "text": max});
    assert!(
        args.to_string().len() > 6 * MAX_CLIP,
        "the text is not worst-case escaped"
    );
    let id = mcp.call("write_clipboard", args).await;
    let Control::ClipWrite { id: rid, text: got } = big_helper_control(&mut helper).await else {
        panic!("the helper got something else than clip_write");
    };
    assert!(got.expose() == max, "the helper got another text");
    let written = Control::ClipResult {
        id: rid,
        text: None,
        sensitive: false,
        code: None,
        error: None,
    };
    helper.send(control(0, written));
    let r = mcp.answer_within(&id, BIG).await["result"].clone();
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(text(&r), json!({"serial": "dev", "written": true}));
    // One byte more: lanternd's too_large, under this request's id; nothing reaches the helper.
    let over = "\u{1}".repeat(MAX_CLIP + 1);
    let id = mcp
        .call("write_clipboard", json!({"serial": "dev", "text": over}))
        .await;
    let v = mcp.answer_within(&id, BIG).await;
    assert_eq!(v["id"], id);
    let r = v.get("result").cloned().expect("a protocol error");
    assert_eq!(error_code(&r), "too_large");
    assert_eq!(text(&r)["message"], "text is over 1 MiB");
    helper.assert_quiet(Duration::from_millis(200)).await;
    drop(mcp);
    daemon.shutdown().await;
}

/// `unlock_phone` of an unlocked phone: one `lock_query` to the helper, its `lock_state`
/// unlocked, answered `{serial, outcome: already_unlocked}` (no detail, no note).
#[tokio::test]
async fn end_to_end_unlock_already_unlocked() {
    let scratch = Scratch::new();
    let mut prompt = None;
    let (daemon, mut helper) = daemon_with(&scratch, |p| prompt = Some(with_prompt(p))).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    for _ in 0..2 {
        let id = mcp.call("unlock_phone", json!({"serial": "dev"})).await;
        let Control::LockQuery { id: rid } = helper_control(&mut helper).await else {
            panic!("the helper got something else than lock_query");
        };
        let state = Control::LockState {
            id: rid,
            state: LockRead::Unlocked,
        };
        helper.send(control(0, state));
        let r = mcp.result(&id).await;
        assert_eq!(r["isError"], false, "{r}");
        assert_eq!(
            text(&r),
            json!({"serial": "dev", "outcome": "already_unlocked"})
        );
    }
    helper.assert_quiet(Duration::from_millis(200)).await;
    drop(mcp);
    drop(prompt);
    daemon.shutdown().await;
}

/// A `notif` from the fake helper is listed by `list_notifications` (its key, package, user,
/// title, text and time); `open_notification` of that key with the app's window open sends the
/// helper `notif_open{key, win}` and answers open_app's result `{op: opened, win, reused:
/// true}` (P4); the window id then counts (a `tap` on it is sent). Neither the title nor the
/// text reaches `lantern mcp`'s stderr at debug.
#[tokio::test]
async fn end_to_end_notifications() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "debug");
    mcp.initialize().await;
    helper.send(notif_frame(NOTIF_KEY));
    let body = notifs_until(&mut mcp, 1).await;
    assert_eq!(
        body,
        json!({"serial": "dev", "notifications": [
            {"key": NOTIF_KEY, "package": SETTINGS, "user": 0, "title": NOTIF_TITLE,
             "text": NOTIF_TEXT, "when": 1234}]})
    );
    let key = body["notifications"][0]["key"].as_str().unwrap().to_owned();
    let r = mcp
        .tool("open_notification", json!({"serial": "dev", "key": key}))
        .await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(text(&r), json!({"op": "opened", "win": w, "reused": true}));
    assert_eq!(
        helper_control(&mut helper).await,
        Control::NotifOpen {
            key: NOTIF_KEY.into(),
            win: w
        }
    );
    // Not listed on this connection before: the open taught it.
    let r = mcp
        .tool("tap", json!({"window": w, "x": 10, "y": 10}))
        .await;
    assert_eq!(r["isError"], false, "{r}");
    drop(mcp);
    let err = scratch.stderr();
    assert!(
        err.contains("mcp: call list_notifications id=")
            && err.contains("mcp: call open_notification id="),
        "stderr has no call log"
    );
    assert!(
        !err.contains("notif-title-4407") && !err.contains("notif-text-9921"),
        "a notification text reached stderr"
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn no_lanternd_is_a_tool_error_not_a_crash() {
    let scratch = Scratch::new();
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    let r = mcp.tool("list_phones", json!({})).await;
    assert_eq!(error_code(&r), "not_connected");
    assert_eq!(text(&r)["message"], "lanternd is not running");
    // Still serving.
    let id = mcp.request("ping", json!({})).await;
    assert_eq!(mcp.answer(&id).await["result"], json!({}));
}

#[tokio::test]
async fn end_to_end_tree_tap_by_element() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (mut client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    list_until(&mut mcp, w).await;

    let id = mcp.call("read_tree", json!({"window": w})).await;
    let (rid, win) = ui_tree(&mut helper).await;
    assert_eq!(win, w);
    helper.send(two_nodes(rid, w));
    let tree = text(&mcp.result(&id).await);
    assert_eq!(tree["window"], w);
    assert_eq!(tree["snapshot"], 1);
    assert_eq!(
        (tree["width"].clone(), tree["height"].clone()),
        (json!(720), json!(1440))
    );
    let ids: Vec<&str> = tree["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["1:0", "1:1"]);
    assert_eq!(tree["elements"][1]["parent"], "1:0");

    let r = mcp
        .tool("tap", json!({"window": w, "element": "1:1"}))
        .await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(
        text(&r),
        json!({"op": "done", "win": w, "w": 720, "h": 1440})
    );
    let down = helper.next().await;
    let up = helper.next().await;
    assert_eq!((down.stream, up.stream), (w, w));
    // The node's centre (360, 128) of the 720x1440 video.
    let at = (PointerAction::Down, 1, 0.5, 128.0 / 1440.0);
    assert_eq!(ptr(&down), Some(at));
    assert_eq!(ptr(&up), Some((PointerAction::Up, 1, 0.5, 128.0 / 1440.0)));

    // Resized since the tree was read: the element's tap is refused, nothing sent.
    let resized = control(w, Control::Resized { w: 1000, h: 1000 });
    helper.send(resized.clone());
    assert_eq!(recv(&mut client).await, Some(resized));
    let r = mcp
        .tool("tap", json!({"window": w, "element": "1:1"}))
        .await;
    assert_eq!(error_code(&r), "stale_tree");
    helper.assert_quiet(Duration::from_millis(200)).await;
    drop(mcp);
    daemon.shutdown().await;
}

#[tokio::test]
async fn concurrent_calls_get_their_own_answers() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_c1, w1) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let (_c2, w2) = open_window(&daemon.sock, &mut helper, "com.example.two", 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    list_until(&mut mcp, w1).await;
    list_until(&mut mcp, w2).await;
    // Both asked before either is answered.
    let a = mcp.call("read_tree", json!({"window": w1})).await;
    let b = mcp.call("read_tree", json!({"window": w2})).await;
    let mut asked = HashMap::new();
    for _ in 0..2 {
        let (rid, win) = ui_tree(&mut helper).await;
        asked.insert(win, rid);
    }
    // Answered in reverse order: w2's tree has two nodes, w1's one.
    helper.send(two_nodes(asked[&w2], w2));
    helper.send(tree_frame(
        asked[&w1],
        w1,
        r#"[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"}]"#,
    ));
    let tb = text(&mcp.result(&b).await);
    let ta = text(&mcp.result(&a).await);
    assert_eq!(ta["window"], w1);
    assert_eq!(ta["elements"].as_array().unwrap().len(), 1);
    assert_eq!(tb["window"], w2);
    assert_eq!(tb["elements"].as_array().unwrap().len(), 2);
    drop(mcp);
    daemon.shutdown().await;
}

#[tokio::test]
async fn daemon_restart_fails_pending_and_reconnects() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    list_until(&mut mcp, w).await;
    // A read waits on the helper (which never answers) when lanternd dies. (A clean stop ends
    // the session first, and lanternd itself answers `session_ended`; a crash or a kill
    // answers nothing, and the connection's end must.)
    let pending = mcp.call("read_tree", json!({"window": w})).await;
    ui_tree(&mut helper).await;
    let stopped = Instant::now();
    daemon.task.abort();
    let _ = daemon.task.await;
    let r = mcp.result(&pending).await;
    assert!(stopped.elapsed() < STEP, "not answered at once");
    assert_eq!(error_code(&r), "not_connected");
    assert_eq!(text(&r)["message"], "lanternd closed the connection");

    // A new lanternd on the same runtime dir: the next call reconnects.
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let r = mcp.tool("list_phones", json!({})).await;
    assert_eq!(r["isError"], false, "{r}");
    // The new lanternd has a window with the old id, but this connection was never told of it.
    let (_client, w2) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    assert_eq!(w2, w, "lanternd's window ids restart with each run");
    let r = mcp
        .tool("tap", json!({"window": w, "x": 10, "y": 10}))
        .await;
    assert_eq!(error_code(&r), "no_window");
    assert!(text(&r)["message"]
        .as_str()
        .unwrap()
        .contains("list windows again"));
    helper.assert_quiet(Duration::from_millis(300)).await;
    // Listed on this connection, the id works again.
    list_until(&mut mcp, w).await;
    let r = mcp
        .tool("tap", json!({"window": w, "x": 10, "y": 10}))
        .await;
    assert_eq!(r["isError"], false, "{r}");
    drop(mcp);
    daemon.shutdown().await;
}

#[tokio::test]
async fn oversize_line_is_refused_and_the_server_goes_on() {
    let scratch = Scratch::new();
    let mut mcp = Mcp::spawn(&scratch, "info");
    let big = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}",
        "a".repeat(lantern::mcp::MAX_MCP_LINE + 1)
    );
    mcp.send_line(&big).await;
    let v = mcp.next_line(STEP).await;
    assert_eq!(v["id"], Value::Null);
    assert_eq!(v["error"]["code"], -32600);
    assert_eq!(v["error"]["message"], "message too large");
    mcp.next_id = 2;
    let id = mcp.request("ping", json!({})).await;
    assert_eq!(mcp.answer(&id).await["result"], json!({}));
}

#[tokio::test]
async fn stdin_eof_exits_0() {
    let scratch = Scratch::new();
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    mcp.close_stdin().await;
    let status = timeout(Duration::from_secs(5), mcp.child.wait())
        .await
        .expect("lantern mcp did not exit")
        .unwrap();
    assert_eq!(status.code(), Some(0));
}

/// H-M2: a successful `read_tree` and `type_text` round trip at `LANTERN_LOG=debug` leaves
/// neither the tree's text nor the typed text in `lantern mcp`'s stderr.
#[tokio::test]
async fn debug_log_has_no_tree_or_typed_text() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let ready = Control::Companion {
        state: CompanionState::Ready,
        msg: None,
    };
    helper.send(control(0, ready));
    let mut mcp = Mcp::spawn(&scratch, "debug");
    mcp.initialize().await;
    list_until(&mut mcp, w).await;
    // The tree (its text "Lantern test"); its answer also orders the companion state first.
    let id = mcp.call("read_tree", json!({"window": w})).await;
    let (rid, _) = ui_tree(&mut helper).await;
    helper.send(two_nodes(rid, w));
    let tree = text(&mcp.result(&id).await);
    assert_eq!(tree["elements"][1]["text"], "Lantern test");
    // The typed text reaches the helper as one `ui_type` (amendment 21): no focus, no ime.
    let id = mcp
        .call("type_text", json!({"window": w, "text": SECRET}))
        .await;
    let f = helper.next_not_bye().await;
    let Control::UiType { id: rid, win, text } = decode(&f) else {
        panic!("the helper got something else than ui_type");
    };
    assert!(
        win == w && text.expose() == SECRET,
        "the helper did not get the typed text"
    );
    let done = Control::UiTypeResult {
        id: rid,
        win: w,
        error: None,
        code: None,
    };
    helper.send(control(0, done));
    let r = mcp.result(&id).await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(text_of_done(&r), w);
    helper.assert_quiet(Duration::from_millis(300)).await;
    drop(mcp);
    let err = scratch.stderr();
    assert!(
        err.contains("mcp: call type_text id=") && err.contains("mcp: connected to lanternd"),
        "stderr has no call log"
    );
    assert!(!err.contains("Lantern test"), "tree text reached stderr");
    assert!(!err.contains(SECRET), "typed text reached stderr");
    daemon.shutdown().await;
}

/// Fix 6 round 2 (re-review Minor 1): the helper's `stale` for a type reaches the MCP client
/// through `lantern mcp` as a tool error `stale` with `retry_ms` 500 (nothing was set; try
/// again soon).
#[tokio::test]
async fn stale_type_reaches_the_client_with_retry_ms() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    list_until(&mut mcp, w).await;
    let id = mcp
        .call("type_text", json!({"window": w, "text": "x"}))
        .await;
    let f = helper.next_not_bye().await;
    let Control::UiType { id: rid, win, .. } = decode(&f) else {
        panic!("the helper got something else than ui_type");
    };
    assert_eq!(win, w);
    let msg = "the type waited too long behind other UI requests; nothing was set";
    let stale = Control::UiTypeResult {
        id: rid,
        win: w,
        error: Some(msg.into()),
        code: Some("stale".into()),
    };
    helper.send(control(0, stale));
    let r = mcp.result(&id).await;
    assert_eq!(error_code(&r), "stale");
    let body = text(&r);
    assert_eq!(body["retry_ms"], 500, "{body}");
    assert_eq!(body["message"], msg, "{body}");
    drop(mcp);
    daemon.shutdown().await;
}

/// H-M4: stdin ends while a call still waits (a tree read the helper never answers, limit
/// 15 s): `lantern mcp` exits 0 after the 2 s grace, not at the call's limit.
#[tokio::test]
async fn stdin_eof_with_a_call_running_exits_after_the_grace() {
    let scratch = Scratch::new();
    let (daemon, mut helper) = daemon_in(&scratch).await;
    let (_client, w) = open_window(&daemon.sock, &mut helper, SETTINGS, 0, (720, 1440)).await;
    let mut mcp = Mcp::spawn(&scratch, "info");
    mcp.initialize().await;
    list_until(&mut mcp, w).await;
    let _pending = mcp.call("read_tree", json!({"window": w})).await;
    ui_tree(&mut helper).await;
    let closed = Instant::now();
    mcp.close_stdin().await;
    let status = timeout(Duration::from_secs(10), mcp.child.wait())
        .await
        .expect("lantern mcp did not exit")
        .unwrap();
    let took = closed.elapsed();
    assert_eq!(status.code(), Some(0));
    assert!(
        took < lantern::mcp::EOF_GRACE + Duration::from_secs(1),
        "exited {took:?} after stdin ended"
    );
    daemon.shutdown().await;
}
