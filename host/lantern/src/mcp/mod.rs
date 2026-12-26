//! `lantern mcp`: a local MCP server (protocol 2025-06-18, tools only) on stdin/stdout, over one
//! agent connection to lanternd ([`link::Link`]).
//!
//! stdout carries nothing but JSON-RPC, one message per line, written by one task; logs go to
//! stderr and name a call's tool, its JSON-RPC id, whether it succeeded and how long it took,
//! never its arguments or its result. Each `tools/call` runs as its own task, so calls overlap
//! and their answers may come out of order (matched by their ids).

pub mod link;
pub mod rpc;
pub mod tools;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use link::Link;
use rpc::Incoming;
use tools::{Snapshots, ToolError};

/// The longest line read from stdin; a longer one is discarded and answered `-32600`. It fits a
/// `write_clipboard` of [`MAX_CLIP`](lantern_proto::MAX_CLIP) bytes in the worst case (every
/// byte a control character, six bytes once JSON-escaped as `\u0001`) plus its envelope, so
/// lanternd's own `too_large` answers one byte more.
pub const MAX_MCP_LINE: usize = 6 * lantern_proto::MAX_CLIP + (64 << 10);
/// After stdin ends, how long running calls may still finish.
pub const EOF_GRACE: Duration = Duration::from_secs(2);
/// The protocol version this server speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// `lantern mcp`. Returns its exit code (0 once stdin has ended).
pub fn run() -> anyhow::Result<u8> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(serve(
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        Link::new(),
    ))?;
    rt.shutdown_timeout(Duration::from_secs(1));
    Ok(0)
}

/// One line of stdin, at most [`MAX_MCP_LINE`] bytes (without its newline).
enum Line {
    Text(Vec<u8>),
    TooLong,
    Eof,
}

async fn read_line(
    input: &mut (impl AsyncBufRead + Unpin),
    buf: &mut Vec<u8>,
) -> std::io::Result<Line> {
    buf.clear();
    let mut too_long = false;
    loop {
        let chunk = input.fill_buf().await?;
        if chunk.is_empty() {
            // EOF: a last line without a newline still counts.
            return Ok(if too_long {
                Line::TooLong
            } else if buf.is_empty() {
                Line::Eof
            } else {
                Line::Text(std::mem::take(buf))
            });
        }
        let (part, done) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (&chunk[..i], Some(i + 1)),
            None => (chunk, None),
        };
        if !too_long {
            if buf.len() + part.len() > MAX_MCP_LINE {
                too_long = true;
                buf.clear();
            } else {
                buf.extend_from_slice(part);
            }
        }
        let used = done.unwrap_or(chunk.len());
        input.consume(used);
        if done.is_some() {
            return Ok(if too_long {
                Line::TooLong
            } else {
                Line::Text(std::mem::take(buf))
            });
        }
    }
}

/// A JSON-RPC id as a log field: a number, or a short plain string; anything else as `?`.
fn id_field(id: &Value) -> String {
    match id {
        Value::Number(n) => n.to_string(),
        Value::String(s)
            if s.len() <= 32
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
        {
            s.clone()
        }
        _ => "?".into(),
    }
}

/// Serves MCP on `input`/`output` until `input` ends.
pub async fn serve(
    mut input: impl AsyncBufRead + Unpin,
    mut output: impl AsyncWrite + Unpin + Send + 'static,
    link: Link,
) -> anyhow::Result<()> {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(mut line) = out_rx.recv().await {
            line.push('\n');
            if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
                break;
            }
        }
    });
    let snaps = Arc::new(Mutex::new(Snapshots::default()));
    let mut calls = JoinSet::new();
    let mut buf = Vec::new();
    loop {
        while calls.try_join_next().is_some() {}
        let line = match read_line(&mut input, &mut buf).await {
            Ok(Line::Eof) | Err(_) => break,
            Ok(Line::TooLong) => {
                tracing::warn!(
                    max = MAX_MCP_LINE,
                    "mcp: a message over the line limit was dropped"
                );
                let _ = out_tx.send(rpc::error(
                    Value::Null,
                    rpc::INVALID_REQUEST,
                    "message too large",
                ));
                continue;
            }
            Ok(Line::Text(line)) => line,
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match rpc::parse(&line) {
            Incoming::Invalid { id, code, msg } => {
                let _ = out_tx.send(rpc::error(id, code, msg));
            }
            Incoming::Notification { .. } => {}
            Incoming::Request { id, method, params } => match method.as_str() {
                "initialize" => {
                    let _ = out_tx.send(rpc::result(id, initialize()));
                }
                "ping" => {
                    let _ = out_tx.send(rpc::result(id, json!({})));
                }
                "tools/list" => {
                    let _ = out_tx.send(rpc::result(id, json!({"tools": tools::list()})));
                }
                "tools/call" => {
                    let out = out_tx.clone();
                    let snaps = snaps.clone();
                    let link = link.clone();
                    calls.spawn(async move {
                        let line = tool_call(id, params, snaps, link).await;
                        let _ = out.send(line);
                    });
                }
                _ => {
                    let _ = out_tx.send(rpc::error(id, rpc::METHOD_NOT_FOUND, "method not found"));
                }
            },
        }
    }
    // stdin ended: running calls get a little time to answer, then the process ends.
    let _ = tokio::time::timeout(EOF_GRACE, async {
        while calls.join_next().await.is_some() {}
    })
    .await;
    calls.abort_all();
    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), writer).await;
    Ok(())
}

fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "lantern", "version": env!("CARGO_PKG_VERSION")},
        "instructions": tools::INSTRUCTIONS,
    })
}

/// One `tools/call`: its answer line.
async fn tool_call(
    id: Value,
    params: Value,
    snaps: Arc<Mutex<Snapshots>>,
    mut link: Link,
) -> String {
    let Some(name) = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return rpc::error(id, rpc::INVALID_PARAMS, "params.name must be a string");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let t0 = Instant::now();
    let (call, generation) = {
        let mut s = lock(&snaps);
        s.observe(link.generation());
        let generation = s.generation;
        match tools::call(&name, &args, &mut s) {
            Ok(call) => (call, generation),
            Err(ToolError::UnknownTool) => {
                return rpc::error(id, rpc::INVALID_PARAMS, "unknown tool");
            }
            Err(ToolError::Refused(err)) => {
                log_call(&name, &id, false, t0);
                return rpc::result(id, tools::render_error(&err));
            }
        }
    };
    let limit = tools::limit(&call);
    let only_on = tools::names_window(&call).then_some(generation);
    let (reply, answered_on) = link.call_on(call, limit, only_on).await;
    let ok = reply.is_ok();
    let value = {
        let mut s = lock(&snaps);
        if s.observe(answered_on) {
            tools::render(&name, reply, &mut s)
        } else {
            // An older connection's answer: it teaches this process no window or snapshot.
            let mut scratch = Snapshots {
                next: s.next,
                ..Snapshots::default()
            };
            let value = tools::render(&name, reply, &mut scratch);
            s.next = scratch.next;
            value
        }
    };
    log_call(&name, &id, ok, t0);
    rpc::result(id, value)
}

fn lock(s: &Mutex<Snapshots>) -> std::sync::MutexGuard<'_, Snapshots> {
    s.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn log_call(tool: &str, id: &Value, ok: bool, t0: Instant) {
    // `tool` is one of tools::KNOWN (an unknown name never gets here).
    tracing::info!(
        "mcp: call {tool} id={} ok={ok} ms={}",
        id_field(id),
        t0.elapsed().as_millis()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_answers_2025_06_18() {
        let v = initialize();
        assert_eq!(v["protocolVersion"], "2025-06-18");
        assert_eq!(v["capabilities"], json!({"tools": {"listChanged": false}}));
        assert_eq!(v["serverInfo"]["name"], "lantern");
        assert_eq!(v["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        let text = v["instructions"].as_str().unwrap();
        for want in ["read_tree", "screenshot", "window pixels", "user_active"] {
            assert!(text.contains(want), "instructions lack {want}");
        }
    }

    async fn served(input: &[u8]) -> Vec<Value> {
        let (out, mut back) = tokio::io::duplex(1 << 16);
        let sock = std::env::temp_dir().join(format!("lantern-mcp-none-{}", std::process::id()));
        serve(input, out, Link::at(sock)).await.unwrap();
        let mut text = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut back, &mut text)
            .await
            .unwrap();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn every_request_gets_one_answer_with_its_id() {
        let mut input = Vec::new();
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        input.extend_from_slice(b"\n\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#);
        input.extend_from_slice(b"\n");
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nope"}}"#,
        );
        input.extend_from_slice(b"\n");
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"read_tree","arguments":{"window":1}}}"#);
        input.extend_from_slice(b"\n{bad\n");
        let got = served(&input).await;
        assert_eq!(got.len(), 6);
        let by_id = |id: Value| got.iter().find(|v| v["id"] == id).unwrap().clone();
        assert_eq!(by_id(json!(1))["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(by_id(json!("p"))["result"], json!({}));
        assert_eq!(by_id(json!(3))["error"]["code"], -32601);
        assert_eq!(by_id(json!(4))["error"]["code"], -32602);
        let five = by_id(json!(5));
        assert_eq!(five["result"]["isError"], true);
        assert!(five["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no_window"));
        assert_eq!(by_id(Value::Null)["error"]["code"], -32700);
        for v in &got {
            assert_eq!(v["jsonrpc"], "2.0");
        }
    }

    #[tokio::test]
    async fn an_oversize_line_is_refused_and_the_next_one_read() {
        let mut input = vec![b'x'; MAX_MCP_LINE + 10];
        input.push(b'\n');
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
        input.push(b'\n');
        let got = served(&input).await;
        assert_eq!(got.len(), 2);
        assert_eq!(got[0]["error"]["code"], -32600);
        assert_eq!(got[0]["error"]["message"], "message too large");
        assert_eq!(got[1]["id"], 9);
        // Exactly the limit is still read.
        let mut input = br#"{"jsonrpc":"2.0","id":8,"method":"ping","pad":""#.to_vec();
        let pad = MAX_MCP_LINE - input.len() - 2;
        input.extend(std::iter::repeat_n(b'a', pad));
        input.extend_from_slice(b"\"}");
        assert_eq!(input.len(), MAX_MCP_LINE);
        input.push(b'\n');
        let got = served(&input).await;
        assert_eq!(got[0]["id"], 8);
    }

    /// H-M3: an answer that comes back from a connection older than one this process has
    /// seen since (another call reconnected meanwhile) teaches no window: on the newer
    /// connection the window stays `no_window`, though the answer itself is still rendered.
    #[tokio::test]
    async fn an_older_connections_answer_teaches_no_window() {
        use lantern_proto::{
            read_frame_async, write_frame_async, AgentCall, AgentResult, AgentWindow, Control,
            Frame, Kind,
        };
        let dir = std::env::temp_dir().join(format!("lantern-mcp-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let link = Link::at(path);
        let snaps = Arc::new(Mutex::new(Snapshots::default()));
        let params = json!({"name": "list_windows", "arguments": {}});
        let call = tokio::spawn(tool_call(json!(1), params, snaps.clone(), link.clone()));
        let step = Duration::from_secs(2);
        let (mut s, _) = tokio::time::timeout(step, listener.accept())
            .await
            .unwrap()
            .unwrap();
        let first = read_frame_async(&mut s).await.unwrap().unwrap();
        assert_eq!(Control::decode(&first.payload).unwrap(), Control::Agent);
        let f = read_frame_async(&mut s).await.unwrap().unwrap();
        let id = match Control::decode(&f.payload).unwrap() {
            Control::AgentCall {
                id,
                call: AgentCall::ListWindows { .. },
            } => id,
            _ => panic!("not list_windows"),
        };
        // Meanwhile another call of this process has seen connection 2.
        assert!(lock(&snaps).observe(2));
        let window = AgentWindow {
            win: 5,
            serial: "dev".into(),
            pkg: "com.android.settings".into(),
            user: 0,
            label: None,
            w: 720,
            h: 1440,
            opened: true,
        };
        let reply = Control::AgentReply {
            id,
            ok: Some(AgentResult::Windows {
                windows: vec![window],
            }),
            err: None,
        };
        let frame = Frame {
            kind: Kind::Control,
            stream: 0,
            payload: reply.encode(),
        };
        write_frame_async(&mut s, &frame).await.unwrap();
        let line: Value =
            serde_json::from_str(&tokio::time::timeout(step, call).await.unwrap().unwrap())
                .unwrap();
        assert_eq!(line["result"]["isError"], false, "{line}");
        let mut s = lock(&snaps);
        assert_eq!(s.generation, 2);
        assert!(
            !s.known.contains(&5),
            "an older connection's window was learnt"
        );
        let tap = tools::call("tap", &json!({"window": 5, "x": 1, "y": 1}), &mut s);
        match tap {
            Err(ToolError::Refused(e)) => assert_eq!(e.code, lantern_proto::code::NO_WINDOW),
            _ => panic!("window 5 is known on connection 2"),
        }
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn id_fields_are_short() {
        assert_eq!(id_field(&json!(7)), "7");
        assert_eq!(id_field(&json!("abc-1")), "abc-1");
        assert_eq!(id_field(&json!("zq7 agent secret")), "?");
        assert_eq!(id_field(&json!("x".repeat(40))), "?");
    }
}
