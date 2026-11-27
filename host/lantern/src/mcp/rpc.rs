//! JSON-RPC 2.0 framing for `lantern mcp` (one message per line, MCP's stdio transport).
//!
//! Pure: no I/O. Error messages are static texts, never serde_json's (which quotes the input).

use serde_json::{json, Value};

/// Invalid JSON.
pub const PARSE_ERROR: i64 = -32700;
/// Not a JSON-RPC 2.0 request object (also: a batch, which 2025-06-18 does not have).
pub const INVALID_REQUEST: i64 = -32600;
/// No such method.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// Bad `params` (an unknown tool, a `tools/call` without a name).
pub const INVALID_PARAMS: i64 = -32602;

/// One line from the client.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// A request: it gets exactly one answer with its `id`.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A notification (no `id`), or a response to a request we never sent: no answer.
    Notification { method: String },
    /// Answered with this error (`id` null when it could not be read).
    Invalid {
        id: Value,
        code: i64,
        msg: &'static str,
    },
}

fn invalid(id: Value, code: i64, msg: &'static str) -> Incoming {
    Incoming::Invalid { id, code, msg }
}

/// Reads one line (without its newline).
pub fn parse(line: &[u8]) -> Incoming {
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return invalid(Value::Null, PARSE_ERROR, "parse error");
    };
    let obj = match value {
        Value::Object(obj) => obj,
        Value::Array(_) => {
            return invalid(
                Value::Null,
                INVALID_REQUEST,
                "batches are not supported (MCP 2025-06-18)",
            )
        }
        _ => {
            return invalid(
                Value::Null,
                INVALID_REQUEST,
                "a message must be a JSON object",
            )
        }
    };
    // A usable id: a string or a number. Absent: a notification. Anything else: refused.
    let id = match obj.get("id") {
        None => None,
        Some(id @ (Value::String(_) | Value::Number(_))) => Some(id.clone()),
        Some(_) => {
            return invalid(
                Value::Null,
                INVALID_REQUEST,
                "id must be a string or a number",
            )
        }
    };
    let echo = id.clone().unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return invalid(echo, INVALID_REQUEST, "jsonrpc must be \"2.0\"");
    }
    let method = match obj.get("method") {
        Some(Value::String(m)) => m.clone(),
        None if obj.contains_key("result") || obj.contains_key("error") => {
            // A response from the client: we send no requests, so it answers nothing of ours.
            return Incoming::Notification {
                method: String::new(),
            };
        }
        _ => return invalid(echo, INVALID_REQUEST, "method must be a string"),
    };
    let params = match obj.get("params") {
        None => json!({}),
        Some(p @ (Value::Object(_) | Value::Array(_))) => p.clone(),
        Some(_) => return invalid(echo, INVALID_REQUEST, "params must be an object"),
    };
    match id {
        Some(id) => Incoming::Request { id, method, params },
        None => Incoming::Notification { method },
    }
}

/// The result line for request `id` (no newline inside, none at the end).
pub fn result(id: Value, value: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": value}).to_string()
}

/// The error line for request `id`.
pub fn error(id: Value, code: i64, msg: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_table() {
        // A valid request.
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
            Incoming::Request {
                id: json!(1),
                method: "ping".into(),
                params: json!({})
            }
        );
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"x"}}"#),
            Incoming::Request {
                id: json!("a"),
                method: "tools/call".into(),
                params: json!({"name": "x"})
            }
        );
        // A notification.
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Incoming::Notification {
                method: "notifications/initialized".into()
            }
        );
        // `jsonrpc` missing or wrong: -32600 with the id.
        for line in [
            &br#"{"id":4,"method":"ping"}"#[..],
            br#"{"jsonrpc":"1.0","id":4,"method":"ping"}"#,
        ] {
            assert_eq!(
                parse(line),
                Incoming::Invalid {
                    id: json!(4),
                    code: INVALID_REQUEST,
                    msg: "jsonrpc must be \"2.0\""
                }
            );
        }
        // An array (a batch) or a non-object: -32600, id null.
        for line in [
            &b"[]"[..],
            br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            b"7",
        ] {
            assert!(matches!(
                parse(line),
                Incoming::Invalid {
                    id: Value::Null,
                    code: INVALID_REQUEST,
                    ..
                }
            ));
        }
        // Bad JSON: -32700, id null.
        for line in [
            &b"{"[..],
            b"",
            b"\xff\xfe",
            b"{\"jsonrpc\":\"2.0\",\"id\":1",
        ] {
            assert!(matches!(
                parse(line),
                Incoming::Invalid {
                    id: Value::Null,
                    code: PARSE_ERROR,
                    ..
                }
            ));
        }
        // Odd ids and methods.
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#),
            Incoming::Invalid {
                id: Value::Null,
                code: INVALID_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":2,"method":5}"#),
            Incoming::Invalid {
                code: INVALID_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":2,"method":"x","params":3}"#),
            Incoming::Invalid {
                code: INVALID_REQUEST,
                ..
            }
        ));
        // A response from the client is answered with nothing.
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":2,"result":{}}"#),
            Incoming::Notification { .. }
        ));
    }

    #[test]
    fn parse_errors_never_quote_the_input() {
        let secret = "zq7-agent-secret-5813";
        for line in [
            format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{secret}"),
            format!("[\"{secret}\"]"),
            format!("{{\"jsonrpc\":\"{secret}\",\"id\":1,\"method\":\"x\"}}"),
            format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"x\",\"params\":\"{secret}\"}}"),
        ] {
            if let Incoming::Invalid { msg, .. } = parse(line.as_bytes()) {
                assert!(!msg.contains(secret));
            } else {
                panic!("expected an invalid message");
            }
        }
    }

    #[test]
    fn lines_are_one_line() {
        let r = result(json!(1), json!({"text": "a\nb"}));
        assert!(!r.contains('\n'));
        let v: Value = serde_json::from_str(&r).unwrap();
        assert_eq!(v["jsonrpc"], "2.0");
        assert_eq!(v["id"], 1);
        assert_eq!(v["result"]["text"], "a\nb");
        let e = error(json!("x"), METHOD_NOT_FOUND, "method not found");
        assert!(!e.contains('\n'));
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["error"]["code"], -32601);
        assert_eq!(v["id"], "x");
    }
}
