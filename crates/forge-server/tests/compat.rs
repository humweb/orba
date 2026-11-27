//! The Anthropic Messages and OpenAI Responses endpoints, checked over HTTP
//! against a real server. Streams are rebuilt the way each vendor documents
//! a client should, and compared with the reply the model actually gave.

use std::sync::{Arc, Mutex};

use forge_ai::{
    ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, ToolResult, ToolSpec, Usage,
    runtime,
};
use forge_net::Client;
use forge_net::usage::{GetUsage, UsageQuery};
use forge_server::{Limits, Server, ServerHandle};
use futures::StreamExt as _;
use serde_json::{Value, json};

const TOKEN: &str = "s3cret";

/// Replays scripted turns and records the requests it was sent.
#[derive(Clone)]
struct Scripted {
    name: &'static str,
    turns: Arc<Mutex<Vec<Vec<anyhow::Result<Event>>>>>,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Scripted {
    fn new(turns: Vec<Vec<anyhow::Result<Event>>>) -> Self {
        Self { name: "claude-test", turns: Arc::new(Mutex::new(turns)), requests: Default::default() }
    }

    fn request(&self, index: usize) -> Request {
        self.requests.lock().unwrap()[index].clone()
    }
}

impl ChatModel for Scripted {
    fn name(&self) -> String {
        self.name.into()
    }

    fn stream(&self, request: Request) -> EventStream {
        self.requests.lock().unwrap().push(request);
        futures::stream::iter(self.turns.lock().unwrap().remove(0)).boxed()
    }
}

fn thinking() -> Value {
    json!({ "type": "thinking", "thinking": "The user wants weather.", "signature": "sig-1" })
}

fn weather_call() -> ToolCall {
    ToolCall { id: "toolu_1".into(), name: "get_weather".into(), input: json!({"city": "Paris"}), malformed_input: None }
}

fn usage() -> Usage {
    Usage { input_tokens: 20, output_tokens: 9, cache_read_tokens: 100, cache_write_tokens: 5 }
}

/// A turn that thinks, speaks, then calls a tool: every kind of block.
fn tool_turn() -> Vec<anyhow::Result<Event>> {
    let finish = Finish {
        message: ChatMessage {
            role: Role::Assistant,
            parts: vec![Part::Opaque(thinking()), Part::Text("Checking the caf\u{e9}.".into()), Part::ToolCall(weather_call())],
        },
        stop: StopReason::ToolUse,
    };
    vec![
        Ok(Event::Usage(Usage { output_tokens: 1, ..usage() })),
        Ok(Event::Opaque(thinking())),
        Ok(Event::Text("Checking ".into())),
        Ok(Event::Text("the caf\u{e9}.".into())),
        Ok(Event::ToolCallStarted { id: "toolu_1".into(), name: "get_weather".into() }),
        Ok(Event::Usage(usage())),
        Ok(Event::Finished(finish)),
    ]
}

fn text_turn(text: &str, stop: StopReason) -> Vec<anyhow::Result<Event>> {
    vec![
        Ok(Event::Text(text.into())),
        Ok(Event::Usage(usage())),
        Ok(Event::Finished(Finish { message: ChatMessage::assistant(text), stop })),
    ]
}

fn serve(model: Scripted) -> ServerHandle {
    Server::new().model(model).bearer_tokens([("alice", TOKEN)]).spawn("127.0.0.1:0").unwrap()
}

struct Reply {
    status: u16,
    content_type: String,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("not JSON ({error}): {}", self.body))
    }

    /// The stream's events as `(event name, data)`, skipping keep-alive comments.
    fn events(&self) -> Vec<(String, Value)> {
        assert!(self.content_type.starts_with("text/event-stream"), "{}: {}", self.content_type, self.body);
        self.body
            .split("\n\n")
            .filter_map(|chunk| {
                let name = chunk.lines().find_map(|line| line.strip_prefix("event: "))?;
                let data = chunk.lines().find_map(|line| line.strip_prefix("data: "))?;
                Some((name.to_owned(), serde_json::from_str(data).unwrap()))
            })
            .collect()
    }
}

fn post(handle: &ServerHandle, path: &str, headers: &[(&str, &str)], body: Value) -> Reply {
    runtime().block_on(async {
        let mut request = reqwest::Client::new().post(format!("{}{path}", handle.url())).json(&body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        Reply {
            status: response.status().as_u16(),
            content_type: response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned(),
            body: response.text().await.unwrap(),
        }
    })
}

const ANTHROPIC_AUTH: &[(&str, &str)] = &[("x-api-key", TOKEN), ("anthropic-version", "2023-06-01")];
const OPENAI_AUTH: &[(&str, &str)] = &[("authorization", "Bearer s3cret")];

fn weather_spec() -> ToolSpec {
    ToolSpec {
        name: "get_weather".into(),
        description: "Look up the weather.".into(),
        input_schema: json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}),
    }
}

// ---------------------------------------------------------------- Anthropic

fn messages_request(stream: bool) -> Value {
    json!({
        "model": "claude-test",
        "max_tokens": 1024,
        "stream": stream,
        "temperature": 0.2,
        "system": [{"type": "text", "text": "Be brief."}, {"type": "text", "text": " Use tools."}],
        "tools": [{
            "name": "get_weather",
            "description": "Look up the weather.",
            "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
        }],
        "messages": [
            {"role": "user", "content": "Weather in Paris?"},
            {"role": "assistant", "content": [
                thinking(),
                {"type": "text", "text": "Checking."},
                {"type": "tool_use", "id": "toolu_0", "name": "get_weather", "input": {"city": "Paris"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_0", "content": [{"type": "text", "text": "18C"}], "is_error": false},
                {"type": "text", "text": "And tomorrow?", "cache_control": {"type": "ephemeral"}},
            ]},
        ],
    })
}

fn expected_content() -> Value {
    json!([
        thinking(),
        {"type": "text", "text": "Checking the caf\u{e9}."},
        {"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {"city": "Paris"}},
    ])
}

#[test]
fn messages_translates_the_request_and_returns_the_reply_in_anthropics_shape() {
    let model = Scripted::new(vec![tool_turn()]);
    let handle = serve(model.clone());

    let reply = post(&handle, "/v1/messages", ANTHROPIC_AUTH, messages_request(false));

    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert!(body["id"].as_str().unwrap().starts_with("msg_"));
    assert_eq!(body["type"], "message");
    assert_eq!(body["role"], "assistant");
    assert_eq!(body["model"], "claude-test");
    // Thinking comes back exactly as the model produced it, in its place.
    assert_eq!(body["content"], expected_content());
    assert_eq!(body["stop_reason"], "tool_use");
    assert_eq!(body["stop_sequence"], Value::Null);
    assert_eq!(
        body["usage"],
        json!({"input_tokens": 20, "output_tokens": 9, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 5})
    );

    let seen = model.request(0);
    assert_eq!(seen.system.as_deref(), Some("Be brief. Use tools."));
    assert_eq!(seen.max_output_tokens, Some(1024));
    assert_eq!(seen.tools, vec![weather_spec()]);
    assert_eq!(
        seen.messages,
        vec![
            ChatMessage::user("Weather in Paris?"),
            ChatMessage {
                role: Role::Assistant,
                parts: vec![
                    Part::Opaque(thinking()),
                    Part::Text("Checking.".into()),
                    Part::ToolCall(ToolCall { id: "toolu_0".into(), ..weather_call() }),
                ],
            },
            ChatMessage {
                role: Role::User,
                parts: vec![
                    Part::ToolResult(ToolResult { call_id: "toolu_0".into(), output: "18C".into(), is_error: false }),
                    Part::Text("And tomorrow?".into()),
                ],
            },
        ]
    );
}

/// Rebuilds a message from a Messages stream as Anthropic documents: start
/// each block from `content_block_start` and apply its deltas.
fn accumulate_messages(events: &[(String, Value)]) -> Value {
    let mut message = Value::Null;
    let mut partial_json: Vec<String> = Vec::new();
    let mut open: Option<usize> = None;
    for (name, data) in events {
        assert_eq!(name, data["type"].as_str().unwrap(), "the event name must match its type");
        match name.as_str() {
            "message_start" => {
                assert!(message.is_null(), "message_start must come once, first");
                message = data["message"].clone();
            }
            "content_block_start" => {
                let index = data["index"].as_u64().unwrap() as usize;
                assert!(open.is_none(), "a block started while another was open");
                assert_eq!(index, message["content"].as_array().unwrap().len(), "blocks must be numbered in order");
                message["content"].as_array_mut().unwrap().push(data["content_block"].clone());
                partial_json.push(String::new());
                open = Some(index);
            }
            "content_block_delta" => {
                let index = data["index"].as_u64().unwrap() as usize;
                assert_eq!(open, Some(index));
                let block = &mut message["content"][index];
                match data["delta"]["type"].as_str().unwrap() {
                    "text_delta" => {
                        let text = format!("{}{}", block["text"].as_str().unwrap(), data["delta"]["text"].as_str().unwrap());
                        block["text"] = json!(text);
                    }
                    "input_json_delta" => partial_json[index].push_str(data["delta"]["partial_json"].as_str().unwrap()),
                    other => panic!("unexpected delta {other}"),
                }
            }
            "content_block_stop" => {
                let index = data["index"].as_u64().unwrap() as usize;
                assert_eq!(open.take(), Some(index));
                if message["content"][index]["type"] == "tool_use" {
                    message["content"][index]["input"] = serde_json::from_str(&partial_json[index]).unwrap();
                }
            }
            "message_delta" => {
                assert!(open.is_none());
                message["stop_reason"] = data["delta"]["stop_reason"].clone();
                message["usage"] = data["usage"].clone();
            }
            "message_stop" => {}
            other => panic!("unexpected event {other}"),
        }
    }
    assert_eq!(events.last().unwrap().0, "message_stop");
    message
}

#[test]
fn a_messages_stream_rebuilds_into_the_same_reply() {
    let handle = serve(Scripted::new(vec![tool_turn()]));

    let reply = post(&handle, "/v1/messages", ANTHROPIC_AUTH, messages_request(true));

    assert_eq!(reply.status, 200, "{}", reply.body);
    let events = reply.events();
    // Input tokens are known from the first event.
    assert_eq!(events[0].1["message"]["usage"]["input_tokens"], 20);
    assert_eq!(events[0].1["message"]["usage"]["output_tokens"], 0);
    // Text arrives as it was produced, not in one piece at the end.
    let deltas: Vec<&str> = events.iter().filter_map(|(_, data)| data["delta"]["text"].as_str()).collect();
    assert_eq!(deltas, vec!["Checking ", "the caf\u{e9}."]);

    let message = accumulate_messages(&events);
    assert_eq!(message["content"], expected_content());
    assert_eq!(message["stop_reason"], "tool_use");
    assert_eq!(message["usage"]["output_tokens"], 9);
    assert_eq!(message["model"], "claude-test");
}

#[test]
fn messages_reports_problems_in_anthropics_error_shape() {
    let model = Scripted::new(vec![
        vec![Ok(Event::Text("Partial".into())), Err(anyhow::anyhow!("the provider is overloaded"))],
        vec![Err(anyhow::anyhow!("the provider is overloaded"))],
    ]);
    let handle = serve(model.clone());
    let simple = |extra: Value| {
        let mut body = json!({"model": "claude-test", "max_tokens": 10, "messages": [{"role": "user", "content": "hi"}]});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };
    let error = |reply: &Reply| {
        let body = reply.json();
        assert_eq!(body["type"], "error", "{body}");
        (reply.status, body["error"]["type"].as_str().unwrap().to_owned(), body["error"]["message"].as_str().unwrap().to_owned())
    };

    let no_key = error(&post(&handle, "/v1/messages", &[], simple(json!({}))));
    assert_eq!((no_key.0, no_key.1.as_str()), (401, "authentication_error"));
    let unknown = error(&post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(json!({"model": "claude-nope"}))));
    assert_eq!((unknown.0, unknown.1.as_str()), (404, "not_found_error"));
    assert!(unknown.2.contains("claude-nope"));
    let forced = error(&post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(json!({"tool_choice": {"type": "any"}}))));
    assert_eq!((forced.0, forced.1.as_str()), (400, "invalid_request_error"));
    let built_in = json!({"tools": [{"type": "web_search_20260209", "name": "web_search"}]});
    assert_eq!(error(&post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(built_in))).0, 400);
    let bad_role = json!({"messages": [{"role": "system", "content": "x"}]});
    assert!(error(&post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(bad_role))).2.contains("messages.0.role"));
    assert!(model.requests.lock().unwrap().is_empty(), "none of those should have reached the model");

    // A failure part-way through a stream arrives as an `error` event after the text.
    let events = post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(json!({"stream": true}))).events();
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["message_start", "content_block_start", "content_block_delta", "error"]);
    assert_eq!(events[3].1["error"]["message"], "the provider is overloaded");
    // Without streaming, the same failure is an error response.
    let failed = error(&post(&handle, "/v1/messages", ANTHROPIC_AUTH, simple(json!({}))));
    assert_eq!((failed.0, failed.2.as_str()), (502, "the provider is overloaded"));
}

#[test]
fn tool_choice_none_withholds_the_tools() {
    let model = Scripted::new(vec![text_turn("ok", StopReason::EndTurn), text_turn("ok", StopReason::EndTurn)]);
    let handle = serve(model.clone());

    let mut anthropic = messages_request(false);
    anthropic["tool_choice"] = json!({"type": "none"});
    assert_eq!(post(&handle, "/v1/messages", ANTHROPIC_AUTH, anthropic).status, 200);
    let mut openai = responses_request(false);
    openai["tool_choice"] = json!("none");
    assert_eq!(post(&handle, "/v1/responses", OPENAI_AUTH, openai).status, 200);

    assert!(model.request(0).tools.is_empty() && model.request(1).tools.is_empty());
}

// ------------------------------------------------------------------- OpenAI

fn responses_request(stream: bool) -> Value {
    json!({
        "model": "claude-test",
        "stream": stream,
        "instructions": "Be brief.",
        "max_output_tokens": 256,
        "temperature": 0.2,
        "metadata": {"trace": "t-1"},
        "tools": [{
            "type": "function",
            "name": "get_weather",
            "description": "Look up the weather.",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
            "strict": true,
        }],
        "input": [
            {"role": "developer", "content": "Use tools."},
            {"role": "user", "content": [{"type": "input_text", "text": "Weather in Paris?"}]},
        ],
    })
}

/// The items of a response with their server-made ids removed.
fn without_ids(output: &Value) -> Value {
    let mut output = output.clone();
    for item in output.as_array_mut().unwrap() {
        assert!(item["id"].as_str().is_some_and(|id| id.contains('_')), "{item}");
        item.as_object_mut().unwrap().remove("id");
    }
    output
}

fn expected_output() -> Value {
    json!([
        {"type": "reasoning", "status": "completed", "summary": [], "encrypted_content": format!("forge:{}", thinking())},
        {"type": "message", "status": "completed", "role": "assistant", "content": [
            {"type": "output_text", "text": "Checking the caf\u{e9}.", "annotations": [], "logprobs": []},
        ]},
        {"type": "function_call", "status": "completed", "call_id": "toolu_1", "name": "get_weather", "arguments": "{\"city\":\"Paris\"}"},
    ])
}

#[test]
fn responses_translates_the_request_and_returns_the_reply_in_openais_shape() {
    let model = Scripted::new(vec![tool_turn()]);
    let handle = serve(model.clone());

    let reply = post(&handle, "/v1/responses", OPENAI_AUTH, responses_request(false));

    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert!(body["id"].as_str().unwrap().starts_with("resp_"));
    assert_eq!(body["object"], "response");
    assert_eq!(body["status"], "completed");
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["error"], Value::Null);
    assert_eq!(body["instructions"], "Be brief.");
    assert_eq!(body["metadata"], json!({"trace": "t-1"}));
    assert_eq!(body["tools"], responses_request(false)["tools"]);
    assert_eq!(without_ids(&body["output"]), expected_output());
    // Cached tokens count inside the input total in this format.
    assert_eq!(
        body["usage"],
        json!({
            "input_tokens": 125,
            "input_tokens_details": {"cached_tokens": 100, "cache_write_tokens": 5},
            "output_tokens": 9,
            "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": 134,
        })
    );

    let seen = model.request(0);
    assert_eq!(seen.system.as_deref(), Some("Be brief.\n\nUse tools."));
    assert_eq!(seen.max_output_tokens, Some(256));
    assert_eq!(seen.tools, vec![weather_spec()]);
    assert_eq!(seen.messages, vec![ChatMessage::user("Weather in Paris?")]);
}

/// Rebuilds a response's output from its stream, as OpenAI documents: take
/// each item from `response.output_item.done`, and check the deltas agree.
fn accumulate_responses(events: &[(String, Value)]) -> (Vec<Value>, Value) {
    let mut items: Vec<Value> = Vec::new();
    let mut text = String::new();
    let mut arguments = String::new();
    for (position, (name, data)) in events.iter().enumerate() {
        assert_eq!(name, data["type"].as_str().unwrap(), "the event name must match its type");
        assert_eq!(data["sequence_number"], position as u64, "sequence numbers must count up from zero");
        match name.as_str() {
            "response.created" => assert_eq!((position, &data["response"]["status"]), (0, &json!("in_progress"))),
            "response.in_progress" => assert_eq!(position, 1),
            "response.output_item.added" => {
                assert_eq!(data["output_index"], items.len() as u64);
                text.clear();
                arguments.clear();
            }
            "response.content_part.added" => assert_eq!(data["part"]["text"], ""),
            "response.output_text.delta" => text.push_str(data["delta"].as_str().unwrap()),
            "response.output_text.done" => assert_eq!(data["text"], text.as_str()),
            "response.content_part.done" => assert_eq!(data["part"]["text"], text.as_str()),
            "response.function_call_arguments.delta" => arguments.push_str(data["delta"].as_str().unwrap()),
            "response.function_call_arguments.done" => assert_eq!(data["arguments"], arguments.as_str()),
            "response.output_item.done" => {
                assert_eq!(data["output_index"], items.len() as u64);
                items.push(data["item"].clone());
            }
            "response.completed" | "response.incomplete" | "response.failed" => {
                assert_eq!(position, events.len() - 1, "nothing may follow the final event");
                return (items, data["response"].clone());
            }
            other => panic!("unexpected event {other}"),
        }
    }
    panic!("the stream ended without a final event");
}

#[test]
fn a_responses_stream_rebuilds_into_the_same_reply() {
    let handle = serve(Scripted::new(vec![tool_turn()]));

    let reply = post(&handle, "/v1/responses", OPENAI_AUTH, responses_request(true));

    assert_eq!(reply.status, 200, "{}", reply.body);
    let events = reply.events();
    let deltas: Vec<&str> = events
        .iter()
        .filter(|(name, _)| name == "response.output_text.delta")
        .map(|(_, data)| data["delta"].as_str().unwrap())
        .collect();
    assert_eq!(deltas, vec!["Checking ", "the caf\u{e9}."]);

    let (items, response) = accumulate_responses(&events);
    assert_eq!(events.last().unwrap().0, "response.completed");
    assert_eq!(without_ids(&json!(items)), expected_output());
    // The final event repeats the same items, ids included.
    assert_eq!(response["output"], json!(items));
    assert_eq!(response["status"], "completed");
    assert_eq!(response["usage"]["total_tokens"], 134);
}

#[test]
fn a_responses_conversation_can_be_continued_with_its_own_output() {
    let model = Scripted::new(vec![tool_turn(), text_turn("It is 18C.", StopReason::EndTurn)]);
    let handle = serve(model.clone());

    let first = post(&handle, "/v1/responses", OPENAI_AUTH, responses_request(false)).json();
    // What an OpenAI client does next: its input, plus the output items,
    // plus the result of the function call.
    let mut input = responses_request(false)["input"].as_array().unwrap().clone();
    input.extend(first["output"].as_array().unwrap().clone());
    input.push(json!({"type": "function_call_output", "call_id": "toolu_1", "output": "18C"}));
    input.push(json!({"type": "reasoning", "id": "rs_other", "summary": [], "encrypted_content": "gAAAA-from-another-vendor"}));
    let mut second = responses_request(false);
    second["input"] = json!(input);
    let reply = post(&handle, "/v1/responses", OPENAI_AUTH, second);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["output"][0]["content"][0]["text"], "It is 18C.");

    // The model is given back its own turn exactly, thinking included, as
    // one assistant message followed by the tool result.
    assert_eq!(
        model.request(1).messages,
        vec![
            ChatMessage::user("Weather in Paris?"),
            ChatMessage {
                role: Role::Assistant,
                parts: vec![Part::Opaque(thinking()), Part::Text("Checking the caf\u{e9}.".into()), Part::ToolCall(weather_call())],
            },
            ChatMessage {
                role: Role::User,
                parts: vec![Part::ToolResult(ToolResult { call_id: "toolu_1".into(), output: "18C".into(), is_error: false })],
            },
        ]
    );
}

#[test]
fn responses_marks_cut_off_and_failed_replies_and_refuses_what_it_cannot_do() {
    let model = Scripted::new(vec![
        text_turn("Once upon a", StopReason::MaxTokens),
        text_turn("Once upon a", StopReason::MaxTokens),
        vec![Ok(Event::Text("Partial".into())), Err(anyhow::anyhow!("the provider is overloaded"))],
    ]);
    let handle = serve(model.clone());
    let simple = |extra: Value| {
        let mut body = json!({"model": "claude-test", "input": "Tell me a story"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };

    // A plain string is a user message.
    let cut_off = post(&handle, "/v1/responses", OPENAI_AUTH, simple(json!({}))).json();
    assert_eq!(model.request(0).messages, vec![ChatMessage::user("Tell me a story")]);
    assert_eq!(cut_off["status"], "incomplete");
    assert_eq!(cut_off["incomplete_details"], json!({"reason": "max_output_tokens"}));
    let events = post(&handle, "/v1/responses", OPENAI_AUTH, simple(json!({"stream": true}))).events();
    assert_eq!(accumulate_responses(&events).1["status"], "incomplete");
    assert_eq!(events.last().unwrap().0, "response.incomplete");

    let events = post(&handle, "/v1/responses", OPENAI_AUTH, simple(json!({"stream": true}))).events();
    let (_, failed) = accumulate_responses(&events);
    assert_eq!(events.last().unwrap().0, "response.failed");
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["error"], json!({"code": "server_error", "message": "the provider is overloaded"}));

    let refused = |extra: Value| {
        let reply = post(&handle, "/v1/responses", OPENAI_AUTH, simple(extra));
        (reply.status, reply.json()["error"]["message"].as_str().unwrap().to_owned())
    };
    let stored = refused(json!({"previous_response_id": "resp_123"}));
    assert!(stored.0 == 400 && stored.1.contains("does not store responses"), "{stored:?}");
    let image = refused(json!({"input": [{"role": "user", "content": [{"type": "input_image", "image_url": "https://x/y.png"}]}]}));
    // An image the server would have to fetch; one given inline is accepted.
    assert!(image.0 == 400 && image.1.contains("inline as a `data:` URL"), "{image:?}");
    assert_eq!(refused(json!({"tools": [{"type": "web_search"}]})).0, 400);
    assert_eq!(refused(json!({"tool_choice": "required"})).0, 400);
    assert_eq!(refused(json!({"input": [{"type": "computer_call", "call_id": "c"}]})).0, 400);
    assert_eq!(model.requests.lock().unwrap().len(), 3, "refused requests must not reach the model");
}

// ------------------------------------------------------------------- Shared

#[test]
fn both_formats_are_metered_limited_and_filtered_like_forges_own() {
    let turns = (0..4).map(|_| text_turn("ok", StopReason::EndTurn)).collect();
    let model = Scripted::new(turns);
    let handle = Server::new()
        .model(model.clone())
        .bearer_tokens([("alice", TOKEN)])
        // Each call uses 134 tokens.
        .limits(Limits { tokens_per_day: Some(250), ..Limits::default() })
        .chat_filter(|_, request| {
            request.system = Some("Set by the server.".into());
            Ok(())
        })
        .spawn("127.0.0.1:0")
        .unwrap();
    let anthropic = json!({"model": "claude-test", "max_tokens": 10, "messages": [{"role": "user", "content": "hi"}]});
    let openai = json!({"model": "claude-test", "input": "hi"});
    let with_chat = |auth: &[(&'static str, &'static str)], chat: &'static str| {
        let mut headers = auth.to_vec();
        headers.push(("x-forge-conversation", chat));
        headers
    };

    assert_eq!(post(&handle, "/v1/messages", &with_chat(ANTHROPIC_AUTH, "chat-a"), anthropic.clone()).status, 200);
    assert_eq!(post(&handle, "/v1/responses", &with_chat(OPENAI_AUTH, "chat-b"), openai.clone()).status, 200);
    assert_eq!(model.request(0).system.as_deref(), Some("Set by the server."));
    assert_eq!(model.request(1).system.as_deref(), Some("Set by the server."));

    let usage = futures::executor::block_on(Client::new(handle.url()).token(TOKEN).call::<GetUsage>(UsageQuery::default())).unwrap();
    assert_eq!((usage.total.calls, usage.total.tokens.total_tokens()), (2, 268));
    let mut chats: Vec<&str> = usage.conversations.iter().map(|chat| chat.conversation.as_str()).collect();
    chats.sort();
    assert_eq!(chats, ["chat-a", "chat-b"]);

    // Over the daily limit now: both formats refuse, each readable by its SDK.
    let refused = post(&handle, "/v1/messages", ANTHROPIC_AUTH, anthropic);
    assert_eq!((refused.status, refused.json()["error"]["type"].as_str()), (429, Some("rate_limit_error")));
    let refused = post(&handle, "/v1/responses", OPENAI_AUTH, openai);
    assert_eq!(refused.status, 429);
    assert_eq!(refused.json()["error"]["message"], "daily token limit reached");
    assert_eq!(model.requests.lock().unwrap().len(), 2);
}

#[test]
fn the_model_list_is_readable_by_both_sdks() {
    let handle = serve(Scripted::new(vec![]));
    let listed: Value = runtime().block_on(async {
        reqwest::Client::new().get(format!("{}/v1/models", handle.url())).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap()
    });
    assert_eq!(listed["data"][0]["id"], "claude-test");
    assert_eq!(listed["models"], json!(["claude-test"]));
}

#[test]
fn both_formats_accept_inline_files_and_a_schema_for_the_reply() {
    let model = Scripted::new(vec![text_turn("{}", StopReason::EndTurn), text_turn("{}", StopReason::EndTurn)]);
    let handle = serve(model.clone());
    let schema = json!({"type": "object", "properties": {"animal": {"type": "string"}}, "additionalProperties": false});
    let png = forge_ai::Attachment { media_type: "image/png".into(), data: "AQID".into(), name: None };
    let pdf = forge_ai::Attachment { media_type: "application/pdf".into(), data: "JVBERi0=".into(), name: Some("report.pdf".into()) };
    let expected = vec![ChatMessage {
        role: Role::User,
        parts: vec![Part::File(png), Part::File(pdf), Part::Text("What animal is this?".into())],
    }];

    let anthropic = json!({
        "model": "claude-test",
        "max_tokens": 100,
        "output_config": {"format": {"type": "json_schema", "schema": schema}},
        "messages": [{"role": "user", "content": [
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}},
            {"type": "document", "title": "report.pdf", "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0="}},
            {"type": "text", "text": "What animal is this?"},
        ]}],
    });
    assert_eq!(post(&handle, "/v1/messages", ANTHROPIC_AUTH, anthropic).status, 200);
    assert_eq!(model.request(0).messages, expected);
    assert_eq!(model.request(0).output_schema, Some(schema.clone()));

    let openai = json!({
        "model": "claude-test",
        "text": {"format": {"type": "json_schema", "name": "animal", "schema": schema, "strict": true}},
        "input": [{"role": "user", "content": [
            {"type": "input_image", "image_url": "data:image/png;base64,AQID"},
            {"type": "input_file", "filename": "report.pdf", "file_data": "data:application/pdf;base64,JVBERi0="},
            {"type": "input_text", "text": "What animal is this?"},
        ]}],
    });
    assert_eq!(post(&handle, "/v1/responses", OPENAI_AUTH, openai).status, 200);
    assert_eq!(model.request(1).messages, expected);
    assert_eq!(model.request(1).output_schema, Some(schema));

    // A file the server would have to go and fetch is refused, not dropped.
    let by_url = json!({"model": "claude-test", "input": [{"role": "user", "content": [{"type": "input_file", "file_id": "file_1"}]}]});
    let refused = post(&handle, "/v1/responses", OPENAI_AUTH, by_url);
    assert_eq!(refused.status, 400);
    assert!(refused.json()["error"]["message"].as_str().unwrap().contains("inline"));
}
