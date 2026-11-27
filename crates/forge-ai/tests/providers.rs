//! Runs each HTTP provider against a local server that replays canned
//! streaming responses, and checks what requests the provider sent.

use std::sync::mpsc::{Receiver, channel};

use forge_ai::{
    Agent, AgentEvent, Anthropic, ChatMessage, ChatModel, Event, Finish, OpenAiCompatible, Part,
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
            socket.write_all(head.as_bytes()).await.unwrap();
            // Split the body mid-stream so events arrive across several chunks.
            let (first, second) = response.body.as_bytes().split_at(response.body.len() / 2);
            socket.write_all(first).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            socket.write_all(second).await.unwrap();
            socket.shutdown().await.unwrap();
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
    assert_eq!(body["system"], "be brief");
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
            AgentEvent::Usage(_) => "usage",
            AgentEvent::Done { .. } => "done",
        })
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
    let tool = Tool::new("now", "The current time.", |_: forge_ai::NoArgs| async { Ok("noon".to_owned()) });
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
