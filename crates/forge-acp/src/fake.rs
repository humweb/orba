//! A stand-in agent for tests: it speaks the protocol over its input and
//! output and does a scripted thing for each message it is sent. A test
//! binary becomes it by calling [`serve_if_asked`] when started with
//! `FORGE_FAKE_ACP` set.

use std::collections::HashMap;
use std::io::{BufRead as _, Write as _};

use serde_json::{Value, json};

fn send(message: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn read(lines: &mut impl Iterator<Item = std::io::Result<String>>) -> Option<Value> {
    loop {
        let line = lines.next()?.ok()?;
        if let Ok(message) = serde_json::from_str(&line) {
            return Some(message);
        }
    }
}

fn update(session: &str, update: Value) {
    send(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": session, "update": update } }));
}

fn say(session: &str, text: &str) {
    update(session, json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }));
}

/// Becomes the stand-in agent, and never returns, if this process was
/// started to be one.
pub fn serve_if_asked() {
    let Ok(scenario) = std::env::var("FORGE_FAKE_ACP") else { return };
    serve(&scenario);
    std::process::exit(0);
}

fn serve(scenario: &str) {
    // What a real program might print before it gets going.
    println!("fake agent starting");
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut prompts: HashMap<String, usize> = HashMap::new();
    let (mut sessions, mut cancels, mut unanswered) = (0, 0, 0);
    // Messages that arrived while it was waiting for something else. A
    // real agent attends to several things at once; this one takes them
    // in turn, so it must not lose what comes in between.
    let mut later: std::collections::VecDeque<Value> = std::collections::VecDeque::new();
    loop {
        let Some(message) = later.pop_front().or_else(|| read(&mut lines)) else { break };
        let id = message["id"].clone();
        let params = &message["params"];
        let reply = |result: Value| send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => reply(json!({
                "protocolVersion": if scenario == "v2" { 2 } else { 1 },
                "agentCapabilities": { "promptCapabilities": { "image": scenario != "no-images" } },
                "authMethods": [{ "id": "login", "name": "Fake login" }],
                "echo": params,
            })),
            "session/new" if scenario == "auth" => send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "Authentication required" } })),
            "session/new" => {
                sessions += 1;
                reply(json!({ "sessionId": format!("s{sessions}") }));
            }
            "session/prompt" => {
                let session = params["sessionId"].as_str().unwrap_or_default().to_owned();
                let blocks = params["prompt"].as_array().cloned().unwrap_or_default();
                let seen = prompts.entry(session.clone()).or_default();
                *seen += 1;
                let seen = *seen;
                let asked = blocks.iter().rev().find_map(|block| block["text"].as_str()).unwrap_or_default().to_owned();
                let mut stop = "end_turn";
                match asked.as_str() {
                    "hello" => {
                        update(&session, json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "A greeting." } }));
                        say(&session, "Hi ");
                        say(&session, "there");
                    }
                    "count" => {
                        let first = blocks.first().and_then(|block| block["text"].as_str()).unwrap_or_default();
                        let images = blocks.iter().filter(|block| block["type"] == "image").count();
                        say(&session, &format!("session={session} prompts={seen} blocks={} images={images} cancels={cancels} unanswered={unanswered} recap={}", blocks.len(), first.contains("conversation so far")));
                    }
                    "edit" | "ask-then-wait" => {
                        say(&session, "I'll change it.");
                        let call = json!({ "toolCallId": "t1", "title": "Edit notes.txt", "kind": "edit", "status": "pending", "rawInput": { "path": "notes.txt" } });
                        let mut first = call.clone();
                        first["sessionUpdate"] = "tool_call".into();
                        update(&session, first);
                        send(json!({ "jsonrpc": "2.0", "id": 500, "method": "session/request_permission", "params": {
                            "sessionId": session, "toolCall": call,
                            "options": [
                                { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
                                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
                            ],
                        } }));
                        // Wait for the answer; a cancel may come first.
                        let mut cancelled = false;
                        let outcome = loop {
                            let Some(next) = read(&mut lines) else { return };
                            if next["method"] == "session/cancel" {
                                cancelled = true;
                                cancels += 1;
                            } else if next["id"] == 500 && next.get("method").is_none() {
                                break next["result"]["outcome"].clone();
                            } else {
                                later.push_back(next);
                            }
                        };
                        if cancelled {
                            stop = "cancelled";
                            if outcome["outcome"] != "cancelled" {
                                unanswered += 1;
                            }
                        } else if outcome["optionId"] == "yes" {
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress" }));
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{ "type": "diff", "path": "notes.txt", "oldText": "old line", "newText": "new line" }] }));
                            say(&session, "Changed.");
                        } else {
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "content": [{ "type": "content", "content": { "type": "text", "text": format!("Not allowed ({})", outcome["optionId"].as_str().or(outcome["outcome"].as_str()).unwrap_or("?")) } }] }));
                            say(&session, "Left as it was.");
                        }
                    }
                    "plan" => {
                        update(&session, json!({ "sessionUpdate": "plan", "entries": [{ "content": "Look", "priority": "high", "status": "completed" }, { "content": "Report", "priority": "low", "status": "pending" }] }));
                        say(&session, "Looking.");
                        update(&session, json!({ "sessionUpdate": "tool_call", "toolCallId": "r1", "title": "Read", "kind": "read", "status": "pending" }));
                        update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "title": "Read notes.txt", "rawInput": { "path": "notes.txt" }, "status": "in_progress" }));
                        update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "status": "completed", "rawOutput": "three lines" }));
                        update(&session, json!({ "sessionUpdate": "usage_update", "used": 10, "size": 100 }));
                        say(&session, "It has three lines.");
                    }
                    "slow" => {
                        say(&session, "working");
                        loop {
                            let Some(next) = read(&mut lines) else { return };
                            if next["method"] == "session/cancel" {
                                cancels += 1;
                                break;
                            }
                            later.push_back(next);
                        }
                        stop = "cancelled";
                    }
                    "files" => {
                        send(json!({ "jsonrpc": "2.0", "id": 900, "method": "fs/read_text_file", "params": { "sessionId": session, "path": "/etc/hosts" } }));
                        let answer = loop {
                            let Some(next) = read(&mut lines) else { return };
                            if next["id"] == 900 && next.get("method").is_none() {
                                break next;
                            }
                            later.push_back(next);
                        };
                        say(&session, &format!("fs error={}", answer["error"]["code"]));
                    }
                    "refuse" => stop = "refusal",
                    "die" => {
                        eprintln!("fatal: the fake agent fell over");
                        std::process::exit(3);
                    }
                    "pid" => say(&session, &format!("You said: pid {}", std::process::id())),
                    other => say(&session, &format!("You said: {other}")),
                }
                reply(json!({ "stopReason": stop }));
            }
            "session/cancel" => cancels += 1,
            _ if !id.is_null() => send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "unknown" } })),
            _ => {}
        }
    }
}
