//! A stand-in agent for tests: it speaks the protocol over its input and
//! output and does a scripted thing for each message it is sent. A test
//! binary becomes it by calling [`serve_if_asked`] when started with
//! `FORGE_FAKE_ACP` set.
//!
//! It speaks version 1, and version 2 as well when the scenario's name
//! begins with `two`.

use std::collections::{HashMap, VecDeque};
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

/// Becomes the stand-in agent, and never returns, if this process was
/// started to be one.
pub fn serve_if_asked() {
    let Ok(scenario) = std::env::var("FORGE_FAKE_ACP") else { return };
    serve(&scenario);
    std::process::exit(0);
}

/// The settings it offers, in the words of the version being spoken.
fn settings(v2: bool, model: &str, fast: bool) -> Value {
    let id = if v2 { "configId" } else { "id" };
    json!([
        { id: "model", "name": "Model", "category": "model", "type": "select", "currentValue": model, "options": [
            { "value": "small", "name": "Small One" },
            { "groupId": "big", "name": "Big ones", "options": [{ "value": "large", "name": "Large One" }] },
        ] },
        { id: "fast", "name": "Fast", "category": "speed", "type": "boolean", "currentValue": fast },
    ])
}

fn serve(scenario: &str) {
    // What a real program might print before it gets going.
    println!("fake agent starting");
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut prompts: HashMap<String, usize> = HashMap::new();
    let (mut sessions, mut cancels, mut unanswered) = (0, 0, 0);
    let (mut model, mut mode, mut fast) = ("small".to_owned(), "build".to_owned(), false);
    let mut v2 = false;
    // Messages that arrived while it was waiting for something else. A
    // real agent attends to several things at once; this one takes them
    // in turn, so it must not lose what comes in between.
    let mut later: VecDeque<Value> = VecDeque::new();
    loop {
        let Some(message) = later.pop_front().or_else(|| read(&mut lines)) else { break };
        let id = message["id"].clone();
        let params = &message["params"];
        let reply = |result: Value| send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        let refuse = |code: i64, text: &str| send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }));
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => {
                let asked = params["protocolVersion"].as_u64().unwrap_or(1);
                if scenario == "two-only" && asked < 2 {
                    send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32022, "message": "Unsupported protocol version", "data": { "requested": asked, "supported": [2] } } }));
                    continue;
                }
                if scenario == "one-strict" && asked > 1 {
                    send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32022, "message": "Unsupported protocol version", "data": { "requested": asked, "supported": [1] } } }));
                    continue;
                }
                v2 = scenario.starts_with("two") && asked >= 2;
                if v2 {
                    // It was greeted in the newer words, or it would not know who is asking.
                    let greeted = params["info"]["name"] == "forge" && params["capabilities"].is_object();
                    reply(json!({ "protocolVersion": 2, "capabilities": { "session": { "prompt": { "image": {} } } }, "info": { "name": "fake", "version": "1" }, "authMethods": [], "greeted": greeted }));
                } else {
                    reply(json!({
                        "protocolVersion": if scenario == "v3" { 3 } else { 1 },
                        "agentCapabilities": { "promptCapabilities": { "image": scenario != "no-images" } },
                        "authMethods": [{ "id": "login", "name": "Fake login" }],
                    }));
                }
            }
            "session/new" if scenario == "auth" => refuse(-32000, "Authentication required"),
            "session/new" => {
                sessions += 1;
                let session = format!("s{sessions}");
                let commands = json!([
                    { "type": "command", "name": "review", "description": "Review the changes", "input": { "type": "text", "hint": "what to look at" } },
                    { "type": "command", "name": "compact", "description": "Shorten the conversation" },
                    { "type": "_widget", "name": "not-a-command", "description": "Something else" },
                ]);
                if v2 {
                    reply(json!({ "sessionId": session, "configOptions": settings(true, &model, fast), "availableCommands": commands }));
                } else {
                    reply(json!({ "sessionId": session, "configOptions": if scenario == "old-settings" { json!(null) } else { settings(false, &model, fast) },
                        "modes": { "currentModeId": mode, "availableModes": [{ "id": "build", "name": "Build" }, { "id": "plan", "name": "Plan" }] },
                        "models": { "currentModelId": model, "availableModels": [{ "modelId": "small", "name": "Small One" }, { "modelId": "large", "name": "Large One" }] } }));
                    // Version 1 says what commands it takes a moment after the session starts.
                    let mut plain = commands.clone();
                    for command in plain.as_array_mut().into_iter().flatten() {
                        command.as_object_mut().map(|fields| fields.remove("type"));
                    }
                    plain.as_array_mut().map(|list| list.pop());
                    update(&session, json!({ "sessionUpdate": "available_commands_update", "availableCommands": plain }));
                }
            }
            "session/set_config_option" => {
                // Version 2 says what kind of value it is sending.
                let typed = !v2 || params["type"] == "id" || params["type"] == "boolean";
                match (params["configId"].as_str(), &params["value"]) {
                    (Some("model"), Value::String(value)) if typed && ["small", "large"].contains(&value.as_str()) => model = value.clone(),
                    (Some("fast"), Value::Bool(on)) if typed => fast = *on,
                    _ => {
                        refuse(-32602, "no such setting or value");
                        continue;
                    }
                }
                reply(json!({ "configOptions": settings(v2, &model, fast) }));
            }
            "session/set_mode" => {
                mode = params["modeId"].as_str().unwrap_or_default().to_owned();
                reply(json!({}));
            }
            "session/set_model" => {
                model = params["modelId"].as_str().unwrap_or_default().to_owned();
                reply(json!({}));
            }
            "session/prompt" => {
                let session = params["sessionId"].as_str().unwrap_or_default().to_owned();
                let blocks = params["prompt"].as_array().cloned().unwrap_or_default();
                let seen = prompts.entry(session.clone()).or_default();
                *seen += 1;
                let seen = *seen;
                let asked = blocks.iter().rev().find_map(|block| block["text"].as_str()).unwrap_or_default().to_owned();
                // Version 2 answers at once that the prompt was taken, and
                // says when it starts and stops working.
                if v2 {
                    reply(json!({ "messageId": format!("u{seen}") }));
                    update(&session, json!({ "sessionUpdate": "user_message", "messageId": format!("u{seen}"), "content": blocks }));
                    update(&session, json!({ "sessionUpdate": "state_update", "state": "running" }));
                }
                let reply_id = format!("a{seen}");
                let say = |text: &str| {
                    let mut chunk = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } });
                    if v2 {
                        chunk["messageId"] = reply_id.clone().into();
                    }
                    update(&session, chunk);
                };
                let mut stop = "end_turn";
                let mut failure = Value::Null;
                match asked.as_str() {
                    "hello" => {
                        update(&session, json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "A greeting." } }));
                        say("Hi ");
                        say("there");
                        if v2 {
                            // The whole message again, with more on the end: only the end is new.
                            update(&session, json!({ "sessionUpdate": "agent_message", "messageId": reply_id, "content": [{ "type": "text", "text": "Hi there!" }] }));
                        }
                    }
                    "count" => {
                        let first = blocks.first().and_then(|block| block["text"].as_str()).unwrap_or_default();
                        let images = blocks.iter().filter(|block| block["type"] == "image").count();
                        say(&format!(
                            "session={session} prompts={seen} blocks={} images={images} cancels={cancels} unanswered={unanswered} recap={} model={model} mode={mode} fast={fast} version={}",
                            blocks.len(),
                            first.contains("conversation so far"),
                            if v2 { 2 } else { 1 }
                        ));
                    }
                    "edit" | "ask-then-wait" | "withdraw" => {
                        say("I'll change it.");
                        let call = json!({ "toolCallId": "t1", "title": "Edit notes.txt", "kind": "edit", "status": "pending", "rawInput": { "path": "notes.txt" } });
                        let mut first = call.clone();
                        first["sessionUpdate"] = if v2 { "tool_call_update" } else { "tool_call" }.into();
                        update(&session, first);
                        let options = json!([
                            { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
                            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                            { "optionId": "no", "name": "Reject", "kind": "reject_once" },
                        ]);
                        let question = if v2 {
                            update(&session, json!({ "sessionUpdate": "state_update", "state": "requires_action" }));
                            json!({ "sessionId": session, "title": "Edit notes.txt?", "subject": { "type": "tool_call", "toolCall": { "toolCallId": "t1" } }, "options": options })
                        } else {
                            json!({ "sessionId": session, "toolCall": call, "options": options })
                        };
                        send(json!({ "jsonrpc": "2.0", "id": 500, "method": "session/request_permission", "params": question }));
                        if asked == "withdraw" {
                            // It thinks better of asking.
                            std::thread::sleep(std::time::Duration::from_millis(150));
                            send(json!({ "jsonrpc": "2.0", "method": "$/cancel_request", "params": { "requestId": 500 } }));
                        }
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
                            let change = if v2 {
                                json!({ "type": "diff", "changes": [{ "operation": "modify", "path": "notes.txt" }], "patch": { "format": "git_patch", "text": "-old line\n+new line" } })
                            } else {
                                json!({ "type": "diff", "path": "notes.txt", "oldText": "old line", "newText": "new line" })
                            };
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [change] }));
                            say("Changed.");
                        } else {
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "content": [{ "type": "content", "content": { "type": "text", "text": format!("Not allowed ({})", outcome["optionId"].as_str().or(outcome["outcome"].as_str()).unwrap_or("?")) } }] }));
                            say("Left as it was.");
                        }
                    }
                    "plan" => {
                        let steps = json!([{ "content": "Look", "priority": "high", "status": "completed" }, { "content": "Report", "priority": "low", "status": "pending" }]);
                        if v2 {
                            update(&session, json!({ "sessionUpdate": "plan_update", "plan": { "type": "items", "planId": "p1", "entries": steps } }));
                        } else {
                            update(&session, json!({ "sessionUpdate": "plan", "entries": steps }));
                        }
                        say("Looking.");
                        update(&session, json!({ "sessionUpdate": if v2 { "tool_call_update" } else { "tool_call" }, "toolCallId": "r1", "title": "Read", "kind": "read", "status": "pending" }));
                        update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "title": "Read notes.txt", "rawInput": { "path": "notes.txt" }, "status": "in_progress" }));
                        if v2 {
                            // Its output arrives in pieces before it is done.
                            update(&session, json!({ "sessionUpdate": "tool_call_content_chunk", "toolCallId": "r1", "content": { "type": "content", "content": { "type": "text", "text": "three" } } }));
                            update(&session, json!({ "sessionUpdate": "tool_call_content_chunk", "toolCallId": "r1", "content": { "type": "content", "content": { "type": "text", "text": "lines" } } }));
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "status": "completed" }));
                        } else {
                            update(&session, json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r1", "status": "completed", "rawOutput": "three lines" }));
                        }
                        update(&session, json!({ "sessionUpdate": "usage_update", "used": 12000, "size": 200000, "cost": { "amount": 0.42, "currency": "USD" } }));
                        say("It has three lines.");
                    }
                    "slow" => {
                        say("working");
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
                        say(&format!("fs error={}", answer["error"]["code"]));
                    }
                    "refuse" => stop = "refusal",
                    "fail" => {
                        stop = "error";
                        failure = json!({ "code": -32603, "message": "the model is unavailable" });
                    }
                    "die" => {
                        eprintln!("fatal: the fake agent fell over");
                        std::process::exit(3);
                    }
                    "pid" => say(&format!("You said: pid {}", std::process::id())),
                    other => say(&format!("You said: {other}")),
                }
                if v2 {
                    let mut idle = json!({ "sessionUpdate": "state_update", "state": "idle", "stopReason": stop });
                    if !failure.is_null() {
                        idle["error"] = failure;
                    }
                    update(&session, idle);
                } else {
                    reply(json!({ "stopReason": stop }));
                }
            }
            "session/cancel" => cancels += 1,
            _ if !id.is_null() && message.get("method").is_some() => refuse(-32601, "unknown"),
            _ => {}
        }
    }
}
