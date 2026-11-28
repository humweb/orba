//! Runs each HTTP provider against a local server that replays canned
//! streaming responses, and checks what requests the provider sent.

use std::sync::mpsc::{Receiver, channel};

use orba_ai::{
    Agent, AgentEvent, Anthropic, Attachment, CacheLifetime, ChatMessage, MockModel, ChatModel, Event, Finish, OpenAiCompatible, Part,
    Request, StopReason, Tool, ToolSpec, Usage, runtime,
};
use futures::StreamExt as _;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

struct Response {
    status: &'static str,
    content_type: &'static str,
    body: String,
}

fn sse(body: impl Into<String>) -> Response {
    Response { status: "200 OK", content_type: "text/event-stream", body: body.into() }
}

/// Serves `responses` to successive requests, returning the base URL and each raw request.
fn serve(responses: Vec<Response>) -> (String, Receiver<String>) {
    let (url_tx, url_rx) = channel();
    let (request_tx, request_rx) = channel();
    runtime().spawn(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        url_tx.send(format!("http://{}", listener.local_addr().unwrap())).unwrap();
        for response in responses {
            let (mut socket, _) = listener.accept().await.unwrap();

            // Read headers, then the body announced by content-length.
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = socket.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length || read == 0 {
                        break;
                    }
                }
            }
            let _ = request_tx.send(String::from_utf8_lossy(&request).into_owned());

            let head = format!(
                "HTTP/1.1 {}\r\ncontent-type: {}\r\nconnection: close\r\n\r\n",
                response.status, response.content_type
            );
            // A client that has seen enough, such as one about to retry
            // after an error status, hangs up before the body is all sent.
            // That must not stop the server from answering the next request.
            let _ = socket.write_all(head.as_bytes()).await;
            // Split the body mid-stream so events arrive across several chunks.
            let (first, second) = response.body.as_bytes().split_at(response.body.len() / 2);
            let _ = socket.write_all(first).await;
            let _ = socket.flush().await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let _ = socket.write_all(second).await;
            let _ = socket.shutdown().await;
        }
    });
    (url_rx.recv().unwrap(), request_rx)
}

/// Splits a raw request into its lowercased head and its JSON body.
fn parse(request: &str) -> (String, Value) {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    (head.to_ascii_lowercase(), serde_json::from_str(body).unwrap())
}

/// One event in Anthropic's stream format.
fn event(json: Value) -> String {
    format!("event: {}\ndata: {json}\n\n", json["type"].as_str().unwrap())
}

/// Drains a stream on a plain thread executor, as a UI thread without Tokio would.
fn drain<T>(mut stream: futures::stream::BoxStream<'static, anyhow::Result<T>>) -> (Vec<T>, Option<String>) {
    futures::executor::block_on(async {
        let mut items = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(item) => items.push(item),
                Err(error) => return (items, Some(error.to_string())),
            }
        }
        (items, None)
    })
}

fn text_of(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn finish_of(events: &[Event]) -> &Finish {
    match events.last() {
        Some(Event::Finished(finish)) => finish,
        other => panic!("expected the stream to end with Finished, got {other:?}"),
    }
}

fn hi() -> Request {
    Request::new(vec![ChatMessage::user("hi")])
}

fn thinking_block() -> Value {
    json!({ "type": "thinking", "thinking": "Need the weather.", "signature": "sig-abc123" })
}

/// A turn that thinks, says something, then calls `get_weather`, with every
/// piece streamed in fragments.
fn anthropic_tool_turn() -> String {
    [
        event(json!({"type": "message_start", "message": {"id": "msg_1"}})),
        event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Need the "}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "weather."}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig-abc123"}})),
        event(json!({"type": "content_block_stop", "index": 0})),
        event(json!({"type": "ping"})),
        event(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}})),
        event(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Checking "}})),
        event(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Paris."}})),
        event(json!({"type": "content_block_stop", "index": 1})),
        event(json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {}}})),
        event(json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"city\": \"Pa"}})),
        event(json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "ris\"}"}})),
        event(json!({"type": "content_block_stop", "index": 2})),
        event(json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}})),
        event(json!({"type": "message_stop"})),
    ]
    .concat()
}

fn anthropic_text_turn(text: &str) -> String {
    [
        event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}})),
        event(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}})),
        event(json!({"type": "message_stop"})),
    ]
    .concat()
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct WeatherArgs {
    /// City name.
    city: String,
}

fn weather_tool() -> Tool {
    Tool::new("get_weather", "Get the current weather for a city.", |args: WeatherArgs| async move {
        Ok(format!("18C and clear in {}", args.city))
    })
}

#[test]
fn anthropic_streams_text_and_sends_the_expected_request() {
    let (url, requests) = serve(vec![sse(anthropic_text_turn("Hello, w\u{f6}rld \u{1F980}"))]);
    let model = Anthropic::new("test-key").base_url(url).system("be brief");

    let (events, error) = drain(model.stream(hi()));

    assert_eq!(error, None);
    assert_eq!(text_of(&events), "Hello, w\u{f6}rld \u{1F980}");
    let finish = finish_of(&events);
    assert_eq!(finish.stop, StopReason::EndTurn);
    assert_eq!(finish.message, ChatMessage::assistant("Hello, w\u{f6}rld \u{1F980}"));

    let (head, body) = parse(&requests.recv().unwrap());
    assert!(head.starts_with("post /v1/messages "), "{head}");
    assert!(head.contains("x-api-key: test-key"));
    assert!(head.contains("anthropic-version: 2026-10-21"));
    assert!(head.contains("anthropic-beta: server-side-fallback-2026-07-01"));
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["stream"], true);
    assert_eq!(body["thinking"]["type"], "adaptive");
    assert_eq!(body["output_config"]["effort"], "medium");
    assert_eq!(body["fallbacks"], "default");
    // The system prompt is marked for caching, and so is the conversation.
    assert_eq!(body["system"], json!([{"type": "text", "text": "be brief", "cache_control": {"type": "ephemeral"}}]));
    assert_eq!(body["cache_control"], json!({"type": "ephemeral"}));
    assert!(body.get("context_management").is_none());
    assert_eq!(body["messages"], json!([{"role": "user", "content": [{"type": "text", "text": "hi"}]}]));
    assert!(body.get("tools").is_none());
}

#[test]
fn anthropic_reports_http_errors_with_the_api_message() {
    let (url, _) = serve(vec![Response {
        status: "401 Unauthorized",
        content_type: "application/json",
        body: r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into(),
    }]);
    let (events, error) = drain(Anthropic::new("bad").base_url(url).stream(hi()));
    assert!(events.is_empty());
    assert_eq!(error.unwrap(), "401 Unauthorized: invalid x-api-key");
}

#[test]
fn anthropic_surfaces_a_refusal_after_partial_text() {
    let body = [
        event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Partial"}})),
        event(json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"type": "refusal", "category": "cyber", "explanation": "policy"}}})),
        event(json!({"type": "message_stop"})),
    ]
    .concat();
    let (url, _) = serve(vec![sse(body)]);
    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));
    assert_eq!(events, [Event::Text("Partial".into())]);
    assert_eq!(error.unwrap(), "the model declined this request: policy");
}

#[test]
fn anthropic_reports_a_connection_that_closes_mid_reply() {
    let body = event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}))
        + &event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Half"}}));
    let (url, _) = serve(vec![sse(body)]);
    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));
    assert_eq!(events, [Event::Text("Half".into())]);
    assert_eq!(error.unwrap(), "the connection closed before the reply finished");
}

#[test]
fn anthropic_rebuilds_thinking_text_and_tool_calls_from_fragments() {
    let (url, requests) = serve(vec![sse(anthropic_tool_turn())]);
    let model = Anthropic::new("k").base_url(url).eager_tool_input(true);
    let request = Request { tools: vec![weather_tool().spec().clone()], ..hi() };

    let (events, error) = drain(model.stream(request));

    assert_eq!(error, None);
    assert_eq!(text_of(&events), "Checking Paris.");
    assert!(events.contains(&Event::ToolCallStarted { id: "toolu_1".into(), name: "get_weather".into() }));
    let finish = finish_of(&events);
    assert_eq!(finish.stop, StopReason::ToolUse);
    assert_eq!(finish.message.parts.len(), 3);
    assert_eq!(finish.message.parts[0], Part::Opaque(thinking_block()));
    assert_eq!(finish.message.parts[1], Part::Text("Checking Paris.".into()));
    let call = finish.message.tool_calls().next().unwrap();
    assert_eq!((call.id.as_str(), call.name.as_str()), ("toolu_1", "get_weather"));
    assert_eq!(call.input, json!({"city": "Paris"}));
    assert_eq!(call.malformed_input, None);

    let (_, body) = parse(&requests.recv().unwrap());
    let tool = &body["tools"][0];
    assert_eq!(tool["name"], "get_weather");
    assert_eq!(tool["eager_input_streaming"], true);
    assert_eq!(tool["input_schema"]["type"], "object");
    assert_eq!(tool["input_schema"]["required"], json!(["city"]));
    assert_eq!(tool["input_schema"]["properties"]["city"]["type"], "string");
    assert!(tool["input_schema"].get("$schema").is_none());
}

#[test]
fn agent_runs_the_tool_and_replays_the_assistant_turn_unchanged() {
    let (url, requests) = serve(vec![sse(anthropic_tool_turn()), sse(anthropic_text_turn("It is 18C and clear."))]);
    let agent = Agent::new(std::sync::Arc::new(Anthropic::new("k").base_url(url))).tool(weather_tool());

    let (events, error) = drain(agent.run(vec![ChatMessage::user("Weather in Paris?")]));

    assert_eq!(error, None);
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| match event {
            AgentEvent::Text(_) => "text",
            AgentEvent::ToolCallStarted { .. } => "started",
            AgentEvent::ToolCall(_) => "call",
            AgentEvent::ToolResult(_) => "result",
            AgentEvent::Thinking(_) => "thinking",
            AgentEvent::Usage(_) => "usage",
            AgentEvent::Context(_) => "context",
            AgentEvent::Done { .. } => "done",
        })
        .filter(|kind| *kind != "thinking")
        .collect();
    assert_eq!(kinds, ["text", "text", "started", "call", "result", "text", "done"]);
    let result = events.iter().find_map(|event| match event {
        AgentEvent::ToolResult(result) => Some(result),
        _ => None,
    });
    let result = result.unwrap();
    assert_eq!((result.output.as_str(), result.is_error), ("18C and clear in Paris", false));
    let Some(AgentEvent::Done { messages }) = events.last() else { panic!("no Done event") };
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[3], ChatMessage::assistant("It is 18C and clear."));

    let (_, first) = parse(&requests.recv().unwrap());
    // A custom base URL may be a gateway that rejects the field.
    assert!(first["tools"][0].get("eager_input_streaming").is_none());

    // The second request must carry the assistant turn back exactly, signed
    // thinking included, followed by the tool result.
    let (_, second) = parse(&requests.recv().unwrap());
    assert_eq!(second["messages"].as_array().unwrap().len(), 3);
    assert_eq!(
        second["messages"][1],
        json!({"role": "assistant", "content": [
            thinking_block(),
            {"type": "text", "text": "Checking Paris."},
            {"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {"city": "Paris"}},
        ]})
    );
    assert_eq!(
        second["messages"][2],
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_1", "content": "18C and clear in Paris", "is_error": false},
        ]})
    );
}

#[test]
fn openai_compatible_streams_text() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let (url, requests) = serve(vec![sse(body)]);
    let model = OpenAiCompatible::new(format!("{url}/v1"), "local-model").api_key("sk").system("be brief");

    let (events, error) = drain(model.stream(hi()));

    assert_eq!(error, None);
    assert_eq!(text_of(&events), "Hello");
    assert_eq!(finish_of(&events).stop, StopReason::EndTurn);
    assert_eq!(finish_of(&events).message, ChatMessage::assistant("Hello"));

    let (head, body) = parse(&requests.recv().unwrap());
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(head.contains("authorization: bearer sk"));
    assert_eq!(body["messages"][0], json!({"role": "system", "content": "be brief"}));
    assert_eq!(body["messages"][1], json!({"role": "user", "content": "hi"}));
}

#[test]
fn openai_compatible_agent_round_trips_a_tool_call() {
    let tool_turn = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_9\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"city\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Oslo\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let final_turn = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Clear in Oslo.\"}}]}\n\n",
        "data: [DONE]\n\n",
    );
    let (url, requests) = serve(vec![sse(tool_turn), sse(final_turn)]);
    let model = OpenAiCompatible::new(format!("{url}/v1"), "local-model");
    let agent = Agent::new(std::sync::Arc::new(model)).tool(weather_tool());

    let (events, error) = drain(agent.run(vec![ChatMessage::user("Weather in Oslo?")]));

    assert_eq!(error, None);
    assert!(events.contains(&AgentEvent::ToolCallStarted { id: "call_9".into(), name: "get_weather".into() }));
    assert!(events.contains(&AgentEvent::Text("Clear in Oslo.".into())));
    assert!(matches!(events.last(), Some(AgentEvent::Done { messages }) if messages.len() == 4));

    let (_, first) = parse(&requests.recv().unwrap());
    assert_eq!(first["tools"][0]["type"], "function");
    assert_eq!(first["tools"][0]["function"]["name"], "get_weather");
    assert_eq!(first["tools"][0]["function"]["parameters"]["required"], json!(["city"]));

    let (_, second) = parse(&requests.recv().unwrap());
    let messages = second["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["tool_calls"][0]["id"], "call_9");
    assert_eq!(messages[1]["tool_calls"][0]["function"]["name"], "get_weather");
    let arguments: Value = serde_json::from_str(messages[1]["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(arguments, json!({"city": "Oslo"}));
    assert_eq!(messages[2], json!({"role": "tool", "tool_call_id": "call_9", "content": "18C and clear in Oslo"}));
}

#[test]
fn tool_spec_for_a_tool_without_arguments_is_an_empty_object() {
    let tool = Tool::new("now", "The current time.", |_: orba_ai::NoArgs| async { Ok("noon".to_owned()) });
    let ToolSpec { input_schema, .. } = tool.spec();
    assert_eq!(input_schema["type"], "object");
    assert!(input_schema["required"].as_array().is_none_or(|required| required.is_empty()));
}

fn usage_of(events: &[Event]) -> Vec<Usage> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Usage(usage) => Some(*usage),
            _ => None,
        })
        .collect()
}

#[test]
fn anthropic_reports_usage_at_the_start_and_the_final_count_at_the_end() {
    let body = [
        event(json!({"type": "message_start", "message": {"id": "msg_1", "usage": {
            "input_tokens": 12, "cache_read_input_tokens": 300, "cache_creation_input_tokens": 40, "output_tokens": 1,
        }}})),
        anthropic_text_turn("Hello")
            .replace(r#""delta":{"stop_reason":"end_turn"}"#, r#""delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":25}"#),
    ]
    .concat();
    assert!(body.contains(r#""output_tokens":25"#), "the canned reply should carry final usage");
    let (url, _) = serve(vec![sse(body)]);

    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));

    assert_eq!(error, None);
    let start = Usage { input_tokens: 12, output_tokens: 1, cache_read_tokens: 300, cache_write_tokens: 40 };
    assert_eq!(usage_of(&events), vec![start, Usage { output_tokens: 25, ..start }]);
    // Known before any text, so a reply stopped early is still accounted for.
    assert!(matches!(events[0], Event::Usage(_)));
    assert!(matches!(events.last(), Some(Event::Finished(_))));
}

#[test]
fn openai_compatible_reports_usage_sent_after_the_reply_ends() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":7,\"prompt_tokens_details\":{\"cached_tokens\":60}}}\n\n",
        "data: [DONE]\n\n",
    );
    let (url, requests) = serve(vec![sse(body)]);

    let (events, error) = drain(OpenAiCompatible::new(format!("{url}/v1"), "m").stream(hi()));

    assert_eq!(error, None);
    let expected = Usage { input_tokens: 40, output_tokens: 7, cache_read_tokens: 60, cache_write_tokens: 0 };
    assert_eq!(usage_of(&events), vec![expected]);
    assert_eq!(finish_of(&events).message, ChatMessage::assistant("Hi"));
    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["stream_options"], json!({"include_usage": true}));
}

#[test]
fn openai_compatible_finishes_when_a_server_sends_neither_usage_nor_done() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    );
    let (url, _) = serve(vec![sse(body)]);

    let (events, error) = drain(OpenAiCompatible::new(format!("{url}/v1"), "m").stream(hi()));

    assert_eq!(error, None);
    assert_eq!(usage_of(&events), vec![]);
    assert_eq!(finish_of(&events).message, ChatMessage::assistant("Hi"));
}

#[test]
fn openai_compatible_can_leave_usage_out_of_the_request() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n";
    let (url, requests) = serve(vec![sse(body)]);

    let (events, error) = drain(OpenAiCompatible::new(format!("{url}/v1"), "m").report_usage(false).stream(hi()));

    assert_eq!(error, None);
    assert_eq!(finish_of(&events).message, ChatMessage::assistant("Hi"));
    let (_, body) = parse(&requests.recv().unwrap());
    assert!(body.get("stream_options").is_none());
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec { name: name.into(), description: format!("The {name} tool."), input_schema: json!({"type": "object", "properties": {}}) }
}

/// The JSON body Anthropic was sent for `request`.
fn anthropic_body(model: impl Fn(Anthropic) -> Anthropic, request: Request) -> (String, Value) {
    let (url, requests) = serve(vec![sse(anthropic_text_turn("ok"))]);
    let (_, error) = drain(model(Anthropic::new("k").base_url(url)).stream(request));
    assert_eq!(error, None);
    parse(&requests.recv().unwrap())
}

#[test]
fn anthropic_sends_the_same_bytes_for_the_same_tools_in_any_order() {
    let request = |names: &[&str]| Request { tools: names.iter().map(|name| spec(name)).collect(), ..hi() };
    let (_, first) = anthropic_body(|model| model, request(&["zeta", "alpha", "mid"]));
    let (_, second) = anthropic_body(|model| model, request(&["mid", "zeta", "alpha"]));

    let names: Vec<&str> = first["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alpha", "mid", "zeta"]);
    // The provider caches on the leading bytes of the request, tools first.
    assert_eq!(first["tools"].to_string(), second["tools"].to_string());
}

#[test]
fn anthropic_marks_the_tools_for_caching_when_there_is_no_system_prompt() {
    let (_, body) = anthropic_body(|model| model, Request { tools: vec![spec("b"), spec("a")], ..hi() });
    assert!(body.get("system").is_none());
    assert!(body["tools"][0].get("cache_control").is_none());
    assert_eq!(body["tools"][1]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(body["cache_control"], json!({"type": "ephemeral"}));
}

#[test]
fn anthropic_caching_can_be_longer_or_off_and_yields_to_a_callers_own_marks() {
    let (_, hour) = anthropic_body(|model| model.system("s").cache(CacheLifetime::OneHour), hi());
    let one_hour = json!({"type": "ephemeral", "ttl": "1h"});
    assert_eq!(hour["cache_control"], one_hour);
    // A longer-lived entry may not follow a shorter one, so both marks match.
    assert_eq!(hour["system"][0]["cache_control"], one_hour);

    let (_, off) = anthropic_body(|model| model.system("s").cache(CacheLifetime::Off), Request { tools: vec![spec("a")], ..hi() });
    assert!(!off.to_string().contains("cache_control"), "{off}");

    // Content that arrives already marked is managing its own caching.
    let marked = json!({"type": "text", "text": "big document", "cache_control": {"type": "ephemeral"}});
    let request = Request::new(vec![orba_ai::ChatMessage { role: orba_ai::Role::User, parts: vec![Part::Opaque(marked.clone())] }]);
    let (_, own) = anthropic_body(|model| model.system("s"), request);
    assert!(own.get("cache_control").is_none());
    assert!(own["system"][0].get("cache_control").is_none());
    assert_eq!(own["messages"][0]["content"][0], marked);
}

#[test]
fn anthropic_replays_tool_input_with_its_keys_in_the_models_order() {
    let call = orba_ai::ToolCall {
        id: "t1".into(),
        name: "get_weather".into(),
        input: serde_json::from_str(r#"{"zebra": 1, "city": "Paris", "apple": true}"#).unwrap(),
        malformed_input: None,
    };
    let history = vec![
        ChatMessage::user("hi"),
        orba_ai::ChatMessage { role: orba_ai::Role::Assistant, parts: vec![Part::ToolCall(call)] },
    ];
    let (url, requests) = serve(vec![sse(anthropic_text_turn("ok"))]);
    drain(Anthropic::new("k").base_url(url).stream(Request::new(history)));
    let raw = requests.recv().unwrap();
    assert!(raw.contains(r#""input":{"zebra":1,"city":"Paris","apple":true}"#), "{raw}");
}

#[test]
fn anthropic_compaction_is_opt_in_and_its_summary_block_is_kept_whole() {
    let body = [
        event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "compaction", "content": ""}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "compaction_delta", "content": "Earlier: the user "}})),
        event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "compaction_delta", "content": "asked about Paris."}})),
        event(json!({"type": "content_block_stop", "index": 0})),
        event(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}})),
        event(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Hello"}})),
        event(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}})),
        event(json!({"type": "message_stop"})),
    ]
    .concat();
    let (url, requests) = serve(vec![sse(body)]);

    let (events, error) = drain(Anthropic::new("k").base_url(url).compaction(true).stream(hi()));

    assert_eq!(error, None);
    // The summary must go back to the API unchanged on the next request.
    let summary = json!({"type": "compaction", "content": "Earlier: the user asked about Paris."});
    assert_eq!(finish_of(&events).message.parts, vec![Part::Opaque(summary), Part::Text("Hello".into())]);
    let (head, body) = parse(&requests.recv().unwrap());
    assert!(head.contains("anthropic-beta: server-side-fallback-2026-07-01,compact-2026-01-12"), "{head}");
    assert_eq!(body["context_management"], json!({"edits": [{"type": "compact_20260112"}]}));
}

fn failure(status: &'static str, message: &str) -> Response {
    Response {
        status,
        content_type: "application/json",
        body: json!({"type": "error", "error": {"type": "api_error", "message": message}}).to_string(),
    }
}

#[test]
fn a_request_that_fails_before_replying_is_retried() {
    // Overloaded, then rate limited with a time to wait, then fine.
    let (url, requests) = serve(vec![
        failure("529 Overloaded", "overloaded"),
        failure("429 Too Many Requests\r\nretry-after: 0", "slow down"),
        sse(anthropic_text_turn("Recovered")),
    ]);

    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));

    assert_eq!(error, None);
    assert_eq!(text_of(&events), "Recovered");
    // The same request each time.
    let bodies: Vec<Value> = (0..3).map(|_| parse(&requests.recv().unwrap()).1).collect();
    assert!(bodies[0] == bodies[1] && bodies[1] == bodies[2]);
}

#[test]
fn retries_stop_at_the_limit_and_skip_errors_that_would_only_repeat() {
    // Two retries by default: the third failure is reported.
    let overloaded = || failure("529 Overloaded\r\nretry-after: 0", "overloaded");
    let (url, requests) = serve(vec![overloaded(), overloaded(), overloaded(), sse(anthropic_text_turn("never sent"))]);
    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));
    assert!(events.is_empty());
    assert_eq!(error.unwrap(), "529 Overloaded: overloaded");
    assert_eq!(requests.try_iter().count(), 3);

    // A bad request is the caller's mistake, and waiting will not fix it.
    let (url, requests) = serve(vec![failure("400 Bad Request", "prompt is too long"), sse(anthropic_text_turn("never sent"))]);
    let (_, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));
    assert_eq!(error.unwrap(), "400 Bad Request: prompt is too long");
    assert_eq!(requests.try_iter().count(), 1);

    // Retries can be turned off.
    let (url, requests) = serve(vec![overloaded(), sse(anthropic_text_turn("never sent"))]);
    let (_, error) = drain(Anthropic::new("k").base_url(url).max_retries(0).stream(hi()));
    assert!(error.is_some());
    assert_eq!(requests.try_iter().count(), 1);

    // A wait longer than is reasonable is reported instead of sat through.
    let (url, requests) = serve(vec![failure("429 Too Many Requests\r\nretry-after: 600", "come back later"), sse("")]);
    let (_, error) = drain(OpenAiCompatible::new(format!("{url}/v1"), "m").stream(hi()));
    assert_eq!(error.unwrap(), "429 Too Many Requests: come back later");
    assert_eq!(requests.try_iter().count(), 1);
}

#[test]
fn a_reply_that_breaks_off_part_way_is_not_retried() {
    let partial = event(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}))
        + &event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Half an ans"}}));
    let (url, requests) = serve(vec![sse(partial), sse(anthropic_text_turn("a second, duplicate answer"))]);

    let (events, error) = drain(Anthropic::new("k").base_url(url).stream(hi()));

    // The caller has already seen the first half; starting over would repeat it.
    assert_eq!(text_of(&events), "Half an ans");
    assert!(error.is_some());
    assert_eq!(requests.try_iter().count(), 1);
}

fn attachments() -> Vec<Attachment> {
    vec![
        Attachment::from_bytes("image/png", &[1, 2, 3]).named("chart.png"),
        Attachment::from_bytes("application/pdf", b"%PDF-1.7").named("report.pdf"),
        Attachment::from_bytes("text/plain", "caf\u{e9} menu".as_bytes()).named("notes.txt"),
        Attachment::from_bytes("application/zip", &[0x50, 0x4b]).named("data.zip"),
    ]
}

#[test]
fn anthropic_sends_each_kind_of_attachment_in_a_form_the_model_can_read() {
    let request = Request::new(vec![ChatMessage::user_with("What is in these?", attachments())]);
    let (_, body) = anthropic_body(|model| model, request);

    assert_eq!(
        body["messages"][0]["content"],
        json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}},
            {"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0xLjc="}},
            {"type": "text", "text": "<file name=\"notes.txt\">\ncaf\u{e9} menu\n</file>"},
            {"type": "text", "text": "[The attached file data.zip (application/zip) is in a format this model cannot read.]"},
            {"type": "text", "text": "What is in these?"},
        ])
    );
}

#[test]
fn openai_compatible_sends_attachments_as_content_parts_and_plain_text_as_a_string() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let (url, requests) = serve(vec![sse(body)]);
    let request = Request::new(vec![ChatMessage::user("Earlier question"), ChatMessage::user_with("What is in these?", attachments())]);
    let (_, error) = drain(OpenAiCompatible::new(format!("{url}/v1"), "m").stream(request));
    assert_eq!(error, None);

    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["messages"][0]["content"], "Earlier question");
    assert_eq!(
        body["messages"][1]["content"],
        json!([
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQID"}},
            {"type": "file", "file": {"filename": "report.pdf", "file_data": "data:application/pdf;base64,JVBERi0xLjc="}},
            {"type": "text", "text": "<file name=\"notes.txt\">\ncaf\u{e9} menu\n</file>"},
            {"type": "text", "text": "[The attached file data.zip (application/zip) is in a format this model cannot read.]"},
            {"type": "text", "text": "What is in these?"},
        ])
    );
}

#[derive(Debug, PartialEq, serde::Deserialize, schemars::JsonSchema)]
struct Contact {
    name: String,
    wants_demo: bool,
    seats: Option<u32>,
}

#[test]
fn extract_asks_each_provider_for_the_schema_and_decodes_the_reply() {
    let reply = r#"{"name": "Jane Doe", "wants_demo": true, "seats": 12}"#;
    let expected = Contact { name: "Jane Doe".into(), wants_demo: true, seats: Some(12) };
    let schema = orba_ai::schema_for::<Contact>();
    assert_eq!(schema["additionalProperties"], false);

    let (url, requests) = serve(vec![sse(anthropic_text_turn(reply))]);
    let claude = Anthropic::new("k").base_url(url);
    let contact: Contact = futures::executor::block_on(orba_ai::extract(&claude, hi())).unwrap();
    assert_eq!(contact, expected);
    let (_, body) = parse(&requests.recv().unwrap());
    // Alongside the effort setting, not instead of it.
    assert_eq!(body["output_config"], json!({"effort": "medium", "format": {"type": "json_schema", "schema": schema}}));

    let chunk = json!({"choices": [{"delta": {"content": reply}, "finish_reason": "stop"}]});
    let (url, requests) = serve(vec![sse(format!("data: {chunk}\n\ndata: [DONE]\n\n"))]);
    let local = OpenAiCompatible::new(format!("{url}/v1"), "m");
    let contact: Contact = futures::executor::block_on(orba_ai::extract(&local, hi())).unwrap();
    assert_eq!(contact, expected);
    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["response_format"], json!({"type": "json_schema", "json_schema": {"name": "output", "schema": schema}}));
}

#[test]
fn extract_reports_replies_that_are_cut_off_or_the_wrong_shape() {
    let cut_off = anthropic_text_turn(r#"{"name": "Ja"#).replace("end_turn", "max_tokens");
    let wrong = anthropic_text_turn(r#"{"name": 7}"#);
    let (url, _) = serve(vec![sse(cut_off), sse(wrong)]);
    let claude = Anthropic::new("k").base_url(url);

    let error = futures::executor::block_on(orba_ai::extract::<Contact>(&claude, hi())).unwrap_err();
    assert_eq!(error.to_string(), "the reply was cut off at the output limit before it was complete");
    let error = futures::executor::block_on(orba_ai::extract::<Contact>(&claude, hi())).unwrap_err();
    assert!(error.to_string().contains("did not match the expected shape"), "{error}");
}

#[test]
fn the_offline_model_answers_structured_requests_and_notices_attachments() {
    let model = MockModel { delay: std::time::Duration::ZERO };
    let contact: Contact = futures::executor::block_on(orba_ai::extract(&model, hi())).unwrap();
    assert_eq!(contact, Contact { name: String::new(), wants_demo: false, seats: Some(0) });

    let request = Request::new(vec![ChatMessage::user_with("look", attachments().into_iter().take(1))]);
    let (events, error) = drain(model.stream(request));
    assert_eq!(error, None);
    assert!(text_of(&events).contains("You attached: chart.png (image/png, 3 bytes)."), "{}", text_of(&events));
}

#[test]
fn anthropic_asks_for_thinking_summaries_and_streams_them() {
    let (url, requests) = serve(vec![sse(anthropic_tool_turn()), sse(anthropic_text_turn("ok"))]);

    let (events, error) = drain(Anthropic::new("k").base_url(url.clone()).stream(hi()));

    assert_eq!(error, None);
    let thought: String = events
        .iter()
        .filter_map(|event| match event {
            Event::Thinking(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thought, "Need the weather.");
    // Shown as it happens: before the reply's first text.
    let first_thought = events.iter().position(|event| matches!(event, Event::Thinking(_))).unwrap();
    let first_text = events.iter().position(|event| matches!(event, Event::Text(_))).unwrap();
    assert!(first_thought < first_text);
    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["thinking"], json!({"type": "adaptive", "display": "summarized"}));

    drain(Anthropic::new("k").base_url(url).show_thinking(false).stream(hi()));
    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["thinking"], json!({"type": "adaptive"}));
}

fn json_reply(body: Value) -> Response {
    Response { status: "200 OK", content_type: "application/json", body: body.to_string() }
}

fn batch_json(status: &str, processing: u64, succeeded: u64) -> Value {
    json!({
        "id": "msgbatch_1",
        "type": "message_batch",
        "processing_status": status,
        "request_counts": {"processing": processing, "succeeded": succeeded, "errored": 1, "canceled": 0, "expired": 1},
    })
}

#[test]
fn a_batch_is_submitted_without_the_settings_only_live_requests_use() {
    use orba_ai::BatchItem;
    let (url, requests) = serve(vec![json_reply(batch_json("in_progress", 2, 0))]);
    let claude = Anthropic::new("test-key").base_url(url).system("Summarize briefly.").eager_tool_input(true);
    let items = vec![
        BatchItem { id: "doc-1".into(), request: Request { tools: vec![spec("lookup")], ..Request::new(vec![ChatMessage::user("First")]) } },
        BatchItem { id: "doc-2".into(), request: Request::new(vec![ChatMessage::user("Second")]) },
    ];

    let status = futures::executor::block_on(claude.submit_batch(items)).unwrap();

    assert_eq!((status.id.as_str(), status.ended, status.processing), ("msgbatch_1", false, 2));
    let (head, body) = parse(&requests.recv().unwrap());
    assert!(head.starts_with("post /v1/messages/batches "), "{head}");
    assert!(head.contains("x-api-key: test-key"));
    assert!(!head.contains("server-side-fallback"), "batches cannot use fallbacks: {head}");
    let sent = body["requests"].as_array().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["custom_id"], "doc-1");
    let params = &sent[0]["params"];
    assert_eq!(params["model"], "claude-opus-5-5");
    assert_eq!(params["messages"][0]["content"][0]["text"], "First");
    for absent in ["stream", "fallbacks"] {
        assert!(params.get(absent).is_none(), "{absent} must not be sent in a batch");
    }
    assert!(params["tools"][0].get("eager_input_streaming").is_none());
    // The shared system prompt is still marked, so the requests share its cache.
    assert_eq!(params["system"][0]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(sent[1]["params"]["system"], params["system"]);
}

#[test]
fn batch_ids_are_checked_before_anything_is_sent() {
    use orba_ai::BatchItem;
    let claude = Anthropic::new("k").base_url("http://127.0.0.1:1");
    let item = |id: &str| BatchItem { id: id.into(), request: hi() };
    let submit = |items| futures::executor::block_on(claude.submit_batch(items)).unwrap_err().to_string();

    assert_eq!(submit(vec![]), "a batch needs at least one request");
    assert!(submit(vec![item("has space")]).contains("cannot be a batch request id"));
    assert!(submit(vec![item(&"x".repeat(65))]).contains("cannot be a batch request id"));
    assert_eq!(submit(vec![item("a"), item("b"), item("a")]), "the batch request id `a` is used more than once");
}

#[test]
fn waiting_for_a_batch_polls_until_it_ends_and_reads_every_kind_of_result() {
    use orba_ai::{BatchOutcome, BatchResult};
    let lines = [
        json!({"custom_id": "ok", "result": {"type": "succeeded", "message": {
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                {"type": "text", "text": "Looking it up."},
                {"type": "tool_use", "id": "t1", "name": "lookup", "input": {"q": "caf\u{e9}"}},
            ],
            "usage": {"input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 300, "cache_creation_input_tokens": 4},
        }}}),
        json!({"custom_id": "bad", "result": {"type": "errored", "error": {"type": "error", "error": {"type": "invalid_request_error", "message": "prompt is too long"}}}}),
        json!({"custom_id": "late", "result": {"type": "expired"}}),
        json!({"custom_id": "stopped", "result": {"type": "canceled"}}),
        json!({"custom_id": "declined", "result": {"type": "succeeded", "message": {"stop_reason": "refusal", "content": [], "stop_details": {"explanation": "not allowed"}}}}),
    ];
    let results_body = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n") + "\n";
    let (url, requests) = serve(vec![
        json_reply(batch_json("in_progress", 3, 0)),
        json_reply(batch_json("ended", 0, 2)),
        Response { status: "200 OK", content_type: "application/x-jsonl", body: results_body },
    ]);
    let claude = Anthropic::new("k").base_url(url);

    let results = futures::executor::block_on(claude.wait_for_batch("msgbatch_1", std::time::Duration::from_millis(10))).unwrap();

    let paths: Vec<String> = requests.try_iter().map(|request| request.lines().next().unwrap().to_owned()).collect();
    assert_eq!(
        paths,
        ["GET /v1/messages/batches/msgbatch_1 HTTP/1.1", "GET /v1/messages/batches/msgbatch_1 HTTP/1.1", "GET /v1/messages/batches/msgbatch_1/results HTTP/1.1"]
    );
    assert_eq!(results.len(), 5);
    let BatchResult { id, outcome: BatchOutcome::Succeeded { message, stop, usage } } = &results[0] else {
        panic!("expected a success: {:?}", results[0]);
    };
    assert_eq!((id.as_str(), *stop), ("ok", StopReason::ToolUse));
    assert_eq!(message.text(), "Looking it up.");
    assert_eq!(message.tool_calls().next().unwrap().input, json!({"q": "caf\u{e9}"}));
    // The thinking block is kept, so the conversation can be continued live.
    assert!(matches!(&message.parts[0], Part::Opaque(block) if block["signature"] == "sig"));
    assert_eq!(*usage, Usage { input_tokens: 10, output_tokens: 20, cache_read_tokens: 300, cache_write_tokens: 4 });
    let rest: Vec<(&str, &BatchOutcome)> = results[1..].iter().map(|result| (result.id.as_str(), &result.outcome)).collect();
    assert_eq!(
        rest,
        vec![
            ("bad", &BatchOutcome::Failed("prompt is too long".into())),
            ("late", &BatchOutcome::Expired),
            ("stopped", &BatchOutcome::Canceled),
            ("declined", &BatchOutcome::Failed("the model declined this request: not allowed".into())),
        ]
    );
}

#[test]
fn a_batch_can_be_cancelled_and_failures_carry_the_providers_message() {
    let (url, requests) = serve(vec![
        json_reply(batch_json("canceling", 1, 1)),
        Response { status: "404 Not Found", content_type: "application/json", body: json!({"type": "error", "error": {"type": "not_found_error", "message": "no such batch"}}).to_string() },
    ]);
    let claude = Anthropic::new("k").base_url(url);

    let status = futures::executor::block_on(claude.cancel_batch("msgbatch_1")).unwrap();
    assert!(!status.ended);
    assert!(requests.recv().unwrap().starts_with("POST /v1/messages/batches/msgbatch_1/cancel "));
    let error = futures::executor::block_on(claude.batch_status("msgbatch_404")).unwrap_err();
    assert_eq!(error.to_string(), "404 Not Found: no such batch");
}

#[test]
fn openai_embeddings_are_requested_in_batches_and_returned_in_the_order_asked() {
    use orba_ai::{Embedder as _, OpenAiEmbeddings};
    // 70 texts make two requests. The first reply lists its vectors backwards.
    let first: Vec<Value> = (0..64).rev().map(|index| json!({"index": index, "embedding": [index as f64, 0.5]})).collect();
    let second: Vec<Value> = (0..6).map(|index| json!({"index": index, "embedding": [(64 + index) as f64, 0.5]})).collect();
    let (url, requests) = serve(vec![json_reply(json!({"data": first})), json_reply(json!({"data": second}))]);
    let embedder = OpenAiEmbeddings::new(format!("{url}/v1"), "text-embedding-test").api_key("sk");
    assert_eq!(embedder.name(), "text-embedding-test");

    let texts: Vec<String> = (0..70).map(|index| format!("text {index}")).collect();
    let vectors = futures::executor::block_on(embedder.embed(texts)).unwrap();

    assert_eq!(vectors.len(), 70);
    for (index, vector) in vectors.iter().enumerate() {
        assert_eq!(*vector, vec![index as f32, 0.5]);
    }
    let (head, body) = parse(&requests.recv().unwrap());
    assert!(head.starts_with("post /v1/embeddings "), "{head}");
    assert!(head.contains("authorization: bearer sk"));
    assert_eq!(body["model"], "text-embedding-test");
    assert_eq!(body["input"].as_array().unwrap().len(), 64);
    assert_eq!(body["input"][0], "text 0");
    let (_, body) = parse(&requests.recv().unwrap());
    assert_eq!(body["input"], json!(["text 64", "text 65", "text 66", "text 67", "text 68", "text 69"]));
}

#[test]
fn openai_embeddings_report_a_short_or_failed_reply() {
    use orba_ai::{Embedder as _, OpenAiEmbeddings};
    let (url, _) = serve(vec![
        json_reply(json!({"data": [{"index": 0, "embedding": [1.0]}]})),
        failure("401 Unauthorized", "bad key"),
    ]);
    let embedder = OpenAiEmbeddings::new(format!("{url}/v1"), "m");
    let short = futures::executor::block_on(embedder.embed(vec!["a".into(), "b".into()])).unwrap_err();
    assert_eq!(short.to_string(), "asked for 2 embeddings and got 1");
    let refused = futures::executor::block_on(embedder.embed(vec!["a".into()])).unwrap_err();
    assert_eq!(refused.to_string(), "401 Unauthorized: bad key");
}

/// A real HTTPS server answers through the system's TLS: a wrong key comes
/// back as the provider's refusal, not as a failed handshake.
#[test]
#[ignore = "reaches api.openai.com over the network"]
fn https_reaches_a_real_provider_through_the_system_tls() {
    let model = orba_ai::OpenAiCompatible::new("https://api.openai.com/v1", "gpt-4o-mini").api_key("not-a-real-key");
    let request = orba_ai::Request::new(vec![orba_ai::ChatMessage::user("hello")]);
    let outcome = futures::executor::block_on(async {
        let mut events = orba_ai::ChatModel::stream(&model, request);
        while let Some(event) = events.next().await {
            if let Err(error) = event {
                return format!("{error:#}");
            }
        }
        String::from("no error")
    });
    assert!(outcome.contains("401") || outcome.to_lowercase().contains("api key"), "expected the provider to refuse the key, got: {outcome}");
}
