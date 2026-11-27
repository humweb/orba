//! A minimal MCP server over stdio, written directly against the wire
//! protocol rather than with an SDK, so the client is tested against an
//! independent implementation. Used by the integration tests.

use std::io::{BufRead as _, Write as _};

use serde_json::{Value, json};

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if std::env::var_os("FAKE_MCP_TRACE").is_some() {
            eprintln!("<- {line}");
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        // Notifications carry no id and get no reply.
        let Some(id) = message.get("id").cloned() else { continue };
        // A server that never answers one request but keeps serving others.
        if message["method"] == "tools/call" && message["params"]["name"] == "slow" {
            continue;
        }
        let reply = match handle(&message) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }),
        };
        writeln!(stdout, "{reply}").unwrap();
        stdout.flush().unwrap();
    }
}

fn handle(message: &Value) -> Result<Value, (i64, String)> {
    let params = &message["params"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => Ok(json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "fake", "version": "1.0.0" },
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": [
            {
                "name": "add",
                "description": "Add two numbers.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "a": { "type": "number" }, "b": { "type": "number" } },
                    "required": ["a", "b"],
                },
            },
            {
                "name": "fail",
                "description": "Always reports a tool error.",
                "inputSchema": { "type": "object", "properties": {} },
            },
            {
                "name": "slow",
                "description": "Never answers.",
                "inputSchema": { "type": "object", "properties": {} },
            },
        ] })),
        "tools/call" => match params["name"].as_str().unwrap_or_default() {
            "add" => {
                let (a, b) = (&params["arguments"]["a"], &params["arguments"]["b"]);
                match (a.as_f64(), b.as_f64()) {
                    (Some(a), Some(b)) => Ok(json!({ "content": [{ "type": "text", "text": format!("{}", a + b) }] })),
                    _ => Err((-32602, "add needs numbers a and b".into())),
                }
            }
            "fail" => Ok(json!({ "content": [{ "type": "text", "text": "the disk is full" }], "isError": true })),
            other => Err((-32602, format!("unknown tool: {other}"))),
        },
        other => Err((-32601, format!("method not found: {other}"))),
    }
}
