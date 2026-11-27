//! Runs each HTTP provider against a local server that replays a canned
//! streaming response, and checks what request the provider sent.

use forge_ai::{Anthropic, ChatMessage, ChatModel, OpenAiCompatible, runtime};
use futures::StreamExt as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// Serves one request with `status` and `body`, returning the base URL and the raw request.
fn serve(status: &'static str, content_type: &'static str, body: &'static str) -> (String, oneshot::Receiver<String>) {
    let (url_tx, url_rx) = std::sync::mpsc::channel();
    let (request_tx, request_rx) = oneshot::channel();
    runtime().spawn(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        url_tx.send(format!("http://{}", listener.local_addr().unwrap())).unwrap();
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
                    .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if request.len() >= end + 4 + length || read == 0 {
                    break;
                }
            }
        }
        let _ = request_tx.send(String::from_utf8_lossy(&request).into_owned());

        let head = format!("HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\nconnection: close\r\n\r\n");
        socket.write_all(head.as_bytes()).await.unwrap();
        // Split the body mid-stream so events arrive across several chunks.
        let (first, second) = body.as_bytes().split_at(body.len() / 2);
        socket.write_all(first).await.unwrap();
        socket.flush().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        socket.write_all(second).await.unwrap();
        socket.shutdown().await.unwrap();
    });
    (url_rx.recv().unwrap(), request_rx)
}

/// Drains a reply on a plain thread executor, as a UI thread without Tokio would.
fn collect(model: &dyn ChatModel) -> (String, Option<String>) {
    let mut stream = model.stream(vec![ChatMessage::user("hi")]);
    futures::executor::block_on(async {
        let mut text = String::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(delta) => text.push_str(&delta),
                Err(error) => return (text, Some(error.to_string())),
            }
        }
        (text, None)
    })
}

const ANTHROPIC_REPLY: &str = concat!(
    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hidden\"}}\n\n",
    "event: ping\ndata: {\"type\":\"ping\"}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello, \"}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"w\u{f6}rld \u{1F980}\"}}\n\n",
    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
);

#[test]
fn anthropic_streams_text_and_sends_the_expected_request() {
    let (url, request) = serve("200 OK", "text/event-stream", ANTHROPIC_REPLY);
    let model = Anthropic::new("test-key").base_url(url).system("be brief");

    assert_eq!(collect(&model), ("Hello, w\u{f6}rld \u{1F980}".to_owned(), None));

    let request = request.blocking_recv().unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/messages "), "{head}");
    assert!(head.contains("x-api-key: test-key"));
    assert!(head.contains("anthropic-version: 2026-10-21"));
    assert!(head.contains("anthropic-beta: server-side-fallback-2026-07-01"));
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["stream"], true);
    assert_eq!(body["thinking"]["type"], "adaptive");
    assert_eq!(body["output_config"]["effort"], "medium");
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["system"], "be brief");
    assert_eq!(body["messages"][0], serde_json::json!({"role": "user", "content": "hi"}));
}

#[test]
fn anthropic_reports_http_errors_with_the_api_message() {
    let (url, _) = serve(
        "401 Unauthorized",
        "application/json",
        r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
    );
    let (text, error) = collect(&Anthropic::new("bad").base_url(url));
    assert_eq!(text, "");
    assert_eq!(error.unwrap(), "401 Unauthorized: invalid x-api-key");
}

#[test]
fn anthropic_surfaces_a_refusal_after_partial_text() {
    let (url, _) = serve(
        "200 OK",
        "text/event-stream",
        concat!(
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Partial\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\",\"stop_details\":{\"type\":\"refusal\",\"category\":\"cyber\",\"explanation\":\"policy\"}}}\n\n",
        ),
    );
    let (text, error) = collect(&Anthropic::new("k").base_url(url));
    assert_eq!(text, "Partial");
    assert_eq!(error.unwrap(), "the model declined this request: policy");
}

#[test]
fn openai_compatible_streams_text() {
    let (url, request) = serve(
        "200 OK",
        "text/event-stream",
        concat!(
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ),
    );
    let model = OpenAiCompatible::new(format!("{url}/v1"), "local-model").api_key("sk").system("be brief");

    assert_eq!(collect(&model), ("Hello".to_owned(), None));

    let request = request.blocking_recv().unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(head.contains("authorization: bearer sk"));
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1], serde_json::json!({"role": "user", "content": "hi"}));
}
