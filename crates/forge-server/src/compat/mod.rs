//! The same model proxy in other vendors' wire formats, so their SDKs and
//! tools built on them can point at a Forge server:
//!
//! - `POST /v1/messages`: Anthropic's Messages API ([`messages`]).
//! - `POST /v1/responses`: OpenAI's Responses API ([`responses`]).
//!
//! Requests are translated to a [`ChatRequest`] and take the same path as
//! Forge's own `/v1/chat`: the chat filter, limits and usage recording all
//! apply. A request can name its chat for usage with the
//! `x-forge-conversation` header.
//!
//! Only what Forge's model interface can express is carried: text, tool
//! calls and results, a system prompt and an output cap. Sampling settings
//! are accepted and ignored. Stored conversations and built-in tools are
//! refused.

pub(crate) mod messages;
pub(crate) mod responses;

use std::convert::Infallible;
use std::future::ready;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::HeaderMap;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use forge_ai::{Attachment, ChatMessage, Event, Finish, Part, StopReason, ToolCall, Usage};
use forge_net::ApiError;
use futures::{Stream, StreamExt as _, stream};
use serde_json::Value;

/// The chat a request says it belongs to, for per-chat usage.
pub(crate) fn conversation(headers: &HeaderMap) -> Option<String> {
    let name = headers.get("x-forge-conversation")?.to_str().ok()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// An id such as `msg_18c2a9f03e5b7d41`. Unique within this server, which is
/// all the formats ask of it.
pub(crate) fn new_id(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_nanos() as u64).unwrap_or(0);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{:016x}", nanos.rotate_left(20) ^ count.wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// The arguments of a tool call as the JSON text the model produced.
pub(crate) fn arguments(call: &ToolCall) -> String {
    call.malformed_input.clone().unwrap_or_else(|| call.input.to_string())
}

/// One piece of a reply, in the order the model produced it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    Text(String),
    Opaque(Value),
    Tool(ToolCall),
}

/// A reply as blocks: neighbouring text joined, empty text dropped.
pub(crate) fn blocks(message: &ChatMessage) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) if text.is_empty() => {}
            Part::Text(text) => match blocks.last_mut() {
                Some(Block::Text(previous)) => previous.push_str(text),
                _ => blocks.push(Block::Text(text.clone())),
            },
            Part::Opaque(value) => blocks.push(Block::Opaque(value.clone())),
            // Files go to a model, never come from one.
            Part::File(_) => {}
            Part::ToolCall(call) => blocks.push(Block::Tool(call.clone())),
            // A model does not answer its own tool calls.
            Part::ToolResult(_) => {}
        }
    }
    blocks
}

/// What to send next in a streamed reply.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    Opaque(Value),
    TextStart,
    TextDelta(String),
    /// The text block is complete; carries all of its text.
    TextEnd(String),
    Tool(ToolCall),
    Finished(StopReason),
    Failed(String),
}

enum Live {
    Text,
    Opaque(Value),
}

/// Turns a model's events into reply blocks in their true order.
///
/// Text is passed on as it arrives. A tool call's input only exists once the
/// turn is finished, so from the first tool call on, everything is held and
/// sent at the end, in the order of the finished message.
#[derive(Default)]
pub(crate) struct Sequencer {
    /// Blocks already sent, the last of which may be the open text block.
    live: Vec<Live>,
    /// The text sent so far in the open text block.
    open: Option<String>,
    holding: bool,
    done: bool,
    pub(crate) usage: Option<Usage>,
}

impl Sequencer {
    /// Feeds one model event, or `None` when the model's stream has ended.
    pub(crate) fn on(&mut self, event: Option<anyhow::Result<Event>>) -> Vec<Step> {
        if self.done {
            return Vec::new();
        }
        let mut steps = Vec::new();
        match event {
            Some(Ok(Event::Usage(usage))) => self.usage = Some(usage),
            // Reasoning text is for Forge's own apps; the finished block,
            // which these formats do carry, arrives as an opaque block.
            Some(Ok(Event::Thinking(_))) => {}
            Some(Ok(Event::Text(_) | Event::Opaque(_))) if self.holding => {}
            Some(Ok(Event::Text(delta))) => {
                if self.open.is_none() {
                    self.open = Some(String::new());
                    self.live.push(Live::Text);
                    steps.push(Step::TextStart);
                }
                self.open.as_mut().expect("just opened").push_str(&delta);
                steps.push(Step::TextDelta(delta));
            }
            Some(Ok(Event::Opaque(value))) => {
                self.close_text(&mut steps);
                self.live.push(Live::Opaque(value.clone()));
                steps.push(Step::Opaque(value));
            }
            Some(Ok(Event::ToolCallStarted { .. })) => {
                self.close_text(&mut steps);
                self.holding = true;
            }
            Some(Ok(Event::Finished(finish))) => {
                self.finish(finish, &mut steps);
                self.done = true;
            }
            Some(Err(error)) => {
                steps.push(Step::Failed(format!("{error:#}")));
                self.done = true;
            }
            None => {
                steps.push(Step::Failed("the model's reply ended without finishing".into()));
                self.done = true;
            }
        }
        steps
    }

    fn close_text(&mut self, steps: &mut Vec<Step>) {
        if let Some(text) = self.open.take() {
            steps.push(Step::TextEnd(text));
        }
    }

    /// Sends whatever of the finished message has not been sent yet.
    fn finish(&mut self, finish: Finish, steps: &mut Vec<Step>) {
        let last_live = self.live.len().saturating_sub(1);
        let mut sent = std::mem::take(&mut self.live).into_iter().enumerate().peekable();
        for block in blocks(&finish.message) {
            match (&block, sent.peek()) {
                (Block::Text(full), Some((index, Live::Text))) => {
                    // The open text block is always the last one sent. The
                    // finished text can run past what was streamed.
                    if *index == last_live && let Some(streamed) = self.open.take() {
                        if let Some(rest) = full.strip_prefix(streamed.as_str()).filter(|rest| !rest.is_empty()) {
                            steps.push(Step::TextDelta(rest.to_owned()));
                        }
                        steps.push(Step::TextEnd(full.clone()));
                    }
                    sent.next();
                }
                (Block::Opaque(value), Some((_, Live::Opaque(already)))) if already == value => {
                    sent.next();
                }
                _ => {
                    self.close_text(steps);
                    match block {
                        Block::Text(full) => {
                            steps.extend([Step::TextStart, Step::TextDelta(full.clone()), Step::TextEnd(full)]);
                        }
                        Block::Opaque(value) => steps.push(Step::Opaque(value)),
                        Block::Tool(call) => steps.push(Step::Tool(call)),
                    }
                }
            }
        }
        self.close_text(steps);
        steps.push(Step::Finished(finish.stop));
    }
}

/// Streams a model turn as server-sent events, using `format` to write each
/// model event in a vendor's format. `format` is called with `None` once
/// the model's stream has ended.
pub(crate) fn relay(
    events: impl Stream<Item = anyhow::Result<Event>> + Send + 'static,
    mut format: impl FnMut(Option<anyhow::Result<Event>>) -> Vec<SseEvent> + Send + 'static,
) -> Response {
    let frames = events
        .map(Some)
        .chain(stream::once(ready(None)))
        .flat_map(move |event| stream::iter(format(event)))
        .map(Ok::<_, Infallible>);
    Sse::new(frames).keep_alive(KeepAlive::default()).into_response()
}

/// Runs a model turn to its end for a caller who did not ask to stream.
pub(crate) async fn collect(
    events: impl Stream<Item = anyhow::Result<Event>> + Send + 'static,
) -> Result<(Finish, Usage), ApiError> {
    let mut events = Box::pin(events);
    let mut usage = Usage::default();
    while let Some(event) = events.next().await {
        match event {
            Ok(Event::Usage(latest)) => usage = latest,
            Ok(Event::Finished(finish)) => return Ok((finish, usage)),
            Ok(_) => {}
            Err(error) => return Err(ApiError::new(502, format!("{error:#}"))),
        }
    }
    Err(ApiError::new(502, "the model's reply ended without finishing"))
}

/// A named server-sent event whose data is `json`, as both formats send.
pub(crate) fn named(json: Value) -> SseEvent {
    let name = json["type"].as_str().unwrap_or("message").to_owned();
    SseEvent::default().event(name).data(json.to_string())
}

/// A file given inline as base64, as both formats allow.
pub(crate) fn inline_file(media_type: &str, data: &str, name: Option<&str>) -> Attachment {
    Attachment { media_type: media_type.to_owned(), data: data.to_owned(), name: name.map(str::to_owned) }
}

/// Splits a `data:<type>;base64,<data>` URL into its type and data.
pub(crate) fn data_url(url: &str) -> Option<(&str, &str)> {
    url.strip_prefix("data:")?.split_once(";base64,")
}

pub(crate) fn bad(message: impl Into<String>) -> ApiError {
    ApiError::bad_request(message)
}

/// The text of a content value that is either a string or a list of blocks
/// carrying `text`.
pub(crate) fn plain_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use forge_ai::Role;
    use serde_json::json;

    use super::*;

    fn call(id: &str) -> ToolCall {
        ToolCall { id: id.into(), name: "t".into(), input: json!({"a": 1}), malformed_input: None }
    }

    fn finished(parts: Vec<Part>, stop: StopReason) -> Option<anyhow::Result<Event>> {
        Some(Ok(Event::Finished(Finish { message: ChatMessage { role: Role::Assistant, parts }, stop })))
    }

    fn run(events: Vec<Option<anyhow::Result<Event>>>) -> Vec<Step> {
        let mut sequencer = Sequencer::default();
        events.into_iter().flat_map(|event| sequencer.on(event)).collect()
    }

    fn text(delta: &str) -> Option<anyhow::Result<Event>> {
        Some(Ok(Event::Text(delta.into())))
    }

    #[test]
    fn blocks_stream_in_the_order_of_the_finished_message() {
        let thinking = json!({"type": "thinking", "thinking": "hm", "signature": "s"});
        let steps = run(vec![
            Some(Ok(Event::Opaque(thinking.clone()))),
            text("Hel"),
            text("lo"),
            Some(Ok(Event::ToolCallStarted { id: "1".into(), name: "t".into() })),
            Some(Ok(Event::ToolCallStarted { id: "2".into(), name: "t".into() })),
            finished(
                vec![
                    Part::Opaque(thinking.clone()),
                    Part::Text("Hello".into()),
                    Part::ToolCall(call("1")),
                    Part::ToolCall(call("2")),
                ],
                StopReason::ToolUse,
            ),
            None,
        ]);
        assert_eq!(
            steps,
            vec![
                Step::Opaque(thinking),
                Step::TextStart,
                Step::TextDelta("Hel".into()),
                Step::TextDelta("lo".into()),
                Step::TextEnd("Hello".into()),
                Step::Tool(call("1")),
                Step::Tool(call("2")),
                Step::Finished(StopReason::ToolUse),
            ]
        );
    }

    #[test]
    fn text_still_open_at_the_end_is_completed_and_closed() {
        let steps = run(vec![text("Hel"), finished(vec![Part::Text("Hello".into())], StopReason::EndTurn)]);
        assert_eq!(
            steps,
            vec![
                Step::TextStart,
                Step::TextDelta("Hel".into()),
                Step::TextDelta("lo".into()),
                Step::TextEnd("Hello".into()),
                Step::Finished(StopReason::EndTurn),
            ]
        );
    }

    #[test]
    fn a_model_that_only_reports_its_blocks_at_the_end_loses_nothing() {
        let thinking = json!({"type": "thinking", "thinking": "hm", "signature": "s"});
        // No events before the end, and text after a tool call.
        let steps = run(vec![finished(
            vec![Part::Opaque(thinking.clone()), Part::Text("a".into()), Part::ToolCall(call("1")), Part::Text("b".into())],
            StopReason::ToolUse,
        )]);
        assert_eq!(
            steps,
            vec![
                Step::Opaque(thinking),
                Step::TextStart,
                Step::TextDelta("a".into()),
                Step::TextEnd("a".into()),
                Step::Tool(call("1")),
                Step::TextStart,
                Step::TextDelta("b".into()),
                Step::TextEnd("b".into()),
                Step::Finished(StopReason::ToolUse),
            ]
        );
    }

    #[test]
    fn a_failure_or_a_stream_that_just_stops_ends_the_reply_once() {
        let failed = run(vec![text("Hi"), Some(Err(anyhow::anyhow!("boom"))), None]);
        assert_eq!(failed, vec![Step::TextStart, Step::TextDelta("Hi".into()), Step::Failed("boom".into())]);
        let cut_off = run(vec![text("Hi"), None, None]);
        assert_eq!(cut_off.last(), Some(&Step::Failed("the model's reply ended without finishing".into())));
        assert_eq!(cut_off.len(), 3);
    }
}
