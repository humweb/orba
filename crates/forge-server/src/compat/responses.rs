//! OpenAI's Responses API: `POST /v1/responses`, stateless use only.
//!
//! Each request must carry the whole conversation in `input`; continuing
//! from `previous_response_id` is refused because the server stores nothing.

use axum::response::sse::Event as SseEvent;
use forge_ai::{ChatMessage, ChatRequest, Event, Finish, Part, Role, StopReason, ToolCall, ToolResult, ToolSpec, Usage};
use forge_net::ApiError;
use serde_json::{Value, json};

use super::{Block, Sequencer, Step, arguments, bad, blocks, data_url, inline_file, named, new_id, plain_text};
use crate::usage::now;

/// Marks a reasoning item's `encrypted_content` as a provider block this
/// server handed out, to be given back to the model unchanged.
const CARRIED: &str = "forge:";

/// Reads a Responses request. Returns the turn to run and whether to stream it.
pub(crate) fn parse(body: &Value) -> Result<(ChatRequest, bool), ApiError> {
    let model = body["model"].as_str().ok_or_else(|| bad("model: field required"))?;
    if !body["previous_response_id"].is_null() || !body["conversation"].is_null() {
        return Err(bad(
            "this server does not store responses: send the whole conversation in `input` \
             instead of `previous_response_id` or `conversation`",
        ));
    }

    let mut system: Vec<String> = body["instructions"].as_str().map(str::to_owned).into_iter().collect();
    let mut messages: Vec<ChatMessage> = Vec::new();
    // Neighbouring items from the same side are one message: a reply's
    // reasoning, text and tool calls, or several tool results at once.
    let mut add = |role: Role, part: Part| match messages.last_mut() {
        Some(last) if last.role == role => last.parts.push(part),
        _ => messages.push(ChatMessage { role, parts: vec![part] }),
    };
    match &body["input"] {
        Value::String(text) => add(Role::User, Part::Text(text.clone())),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let at = format!("input.{index}");
                match item["type"].as_str().unwrap_or("message") {
                    "message" => {
                        let (text, files) = message_content(&at, &item["content"])?;
                        match item["role"].as_str() {
                            Some("user") => {
                                files.into_iter().for_each(|file| add(Role::User, file));
                                if !text.is_empty() {
                                    add(Role::User, Part::Text(text));
                                }
                            }
                            Some("assistant") => add(Role::Assistant, Part::Text(text)),
                            Some("system" | "developer") => system.push(text),
                            _ => return Err(bad(format!("{at}.role: must be user, assistant, system or developer"))),
                        }
                    }
                    "function_call" => {
                        let raw = item["arguments"].as_str().unwrap_or("{}");
                        let (input, malformed_input) = match serde_json::from_str::<Value>(raw) {
                            Ok(input) if input.is_object() => (input, None),
                            _ => (json!({}), Some(raw.to_owned())),
                        };
                        let id = item["call_id"].as_str().ok_or_else(|| bad(format!("{at}.call_id: field required")))?;
                        let name = item["name"].as_str().unwrap_or_default();
                        add(Role::Assistant, Part::ToolCall(ToolCall { id: id.to_owned(), name: name.to_owned(), input, malformed_input }));
                    }
                    "function_call_output" => {
                        let id = item["call_id"].as_str().ok_or_else(|| bad(format!("{at}.call_id: field required")))?;
                        let output = plain_text(&item["output"]);
                        add(Role::User, Part::ToolResult(ToolResult { call_id: id.to_owned(), output, is_error: false }));
                    }
                    "reasoning" => {
                        // Reasoning from somewhere else means nothing to the
                        // models here and is left out.
                        let carried = item["encrypted_content"].as_str().and_then(|content| content.strip_prefix(CARRIED));
                        if let Some(block) = carried.and_then(|json| serde_json::from_str::<Value>(json).ok()) {
                            add(Role::Assistant, Part::Opaque(block));
                        }
                    }
                    other => return Err(bad(format!("{at}.type: `{other}` items are not supported by this server"))),
                }
            }
        }
        _ => return Err(bad("input: field required")),
    }
    if messages.is_empty() {
        return Err(bad("input: at least one user or assistant message is required"));
    }

    let mut tools = Vec::new();
    for (index, tool) in body["tools"].as_array().into_iter().flatten().enumerate() {
        if tool["type"] != "function" {
            return Err(bad(format!("tools.{index}: this server only supports `function` tools")));
        }
        tools.push(ToolSpec {
            name: tool["name"].as_str().ok_or_else(|| bad(format!("tools.{index}.name: field required")))?.to_owned(),
            description: tool["description"].as_str().unwrap_or_default().to_owned(),
            input_schema: match &tool["parameters"] {
                Value::Null => json!({ "type": "object", "properties": {} }),
                schema => schema.clone(),
            },
        });
    }
    match &body["tool_choice"] {
        Value::Null => {}
        Value::String(choice) if choice == "auto" => {}
        Value::String(choice) if choice == "none" => tools.clear(),
        _ => return Err(bad("tool_choice: this server only supports `auto` and `none`")),
    }

    let system = system.join("\n\n");
    let request = ChatRequest {
        model: Some(model.to_owned()),
        messages,
        tools,
        conversation: None,
        system: (!system.is_empty()).then_some(system),
        max_output_tokens: body["max_output_tokens"].as_u64().map(|limit| limit.min(u32::MAX as u64) as u32),
        output_schema: match &body["text"]["format"] {
            format if format["type"] == "json_schema" && !format["schema"].is_null() => Some(format["schema"].clone()),
            _ => None,
        },
    };
    Ok((request, body["stream"].as_bool().unwrap_or(false)))
}

/// A message's text and any files given inline with it. Files given by
/// URL or by an uploaded file's id are refused: this server fetches nothing
/// and stores nothing.
fn message_content(at: &str, content: &Value) -> Result<(String, Vec<Part>), ApiError> {
    let mut files = Vec::new();
    for (index, part) in content.as_array().into_iter().flatten().enumerate() {
        let here = format!("{at}.content.{index}");
        match part["type"].as_str().unwrap_or_default() {
            "input_text" | "output_text" | "text" | "refusal" => {}
            "input_image" => {
                let (media_type, data) = part["image_url"]
                    .as_str()
                    .and_then(data_url)
                    .ok_or_else(|| bad(format!("{here}: images must be given inline as a `data:` URL on this server")))?;
                files.push(Part::File(inline_file(media_type, data, None)));
            }
            "input_file" => {
                let (media_type, data) = part["file_data"]
                    .as_str()
                    .and_then(data_url)
                    .ok_or_else(|| bad(format!("{here}: files must be given inline as `file_data` on this server")))?;
                files.push(Part::File(inline_file(media_type, data, part["filename"].as_str())));
            }
            kind => return Err(bad(format!("{here}: `{kind}` content is not supported by this server"))),
        }
    }
    Ok((plain_text(content), files))
}

fn message_item(id: &str, text: &str, status: &str) -> Value {
    let content = if status == "in_progress" { json!([]) } else { json!([text_part(text)]) };
    json!({ "id": id, "type": "message", "status": status, "role": "assistant", "content": content })
}

fn text_part(text: &str) -> Value {
    json!({ "type": "output_text", "text": text, "annotations": [], "logprobs": [] })
}

fn reasoning_item(id: &str, block: &Value) -> Value {
    json!({
        "id": id,
        "type": "reasoning",
        "status": "completed",
        "summary": [],
        "encrypted_content": format!("{CARRIED}{block}"),
    })
}

fn function_item(id: &str, call: &ToolCall, status: &str) -> Value {
    let sent = if status == "in_progress" { String::new() } else { arguments(call) };
    json!({ "id": id, "type": "function_call", "status": status, "call_id": call.id, "name": call.name, "arguments": sent })
}

fn usage_json(usage: &Usage) -> Value {
    // This format counts cached tokens inside the input total.
    let input = usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    json!({
        "input_tokens": input,
        "input_tokens_details": { "cached_tokens": usage.cache_read_tokens, "cache_write_tokens": usage.cache_write_tokens },
        "output_tokens": usage.output_tokens,
        "output_tokens_details": { "reasoning_tokens": 0 },
        "total_tokens": input + usage.output_tokens,
    })
}

/// The parts of a request that a response repeats back.
#[derive(Clone)]
pub(crate) struct Echo {
    id: String,
    created_at: u64,
    model: String,
    instructions: Value,
    tools: Value,
    max_output_tokens: Value,
    metadata: Value,
}

impl Echo {
    pub(crate) fn new(model: &str, body: &Value) -> Self {
        Self {
            id: new_id("resp"),
            created_at: now(),
            model: model.to_owned(),
            instructions: body["instructions"].clone(),
            tools: if body["tools"].is_array() { body["tools"].clone() } else { json!([]) },
            max_output_tokens: body["max_output_tokens"].clone(),
            metadata: if body["metadata"].is_object() { body["metadata"].clone() } else { json!({}) },
        }
    }

    fn response(&self, status: &str, output: &[Value], usage: Option<&Usage>, problem: Option<&str>) -> Value {
        json!({
            "id": self.id,
            "object": "response",
            "created_at": self.created_at,
            "status": status,
            "error": match status {
                "failed" => json!({ "code": "server_error", "message": problem }),
                _ => Value::Null,
            },
            "incomplete_details": match status {
                "incomplete" => json!({ "reason": "max_output_tokens" }),
                _ => Value::Null,
            },
            "instructions": self.instructions,
            "max_output_tokens": self.max_output_tokens,
            "model": self.model,
            "output": output,
            "parallel_tool_calls": true,
            "previous_response_id": null,
            "store": false,
            "tool_choice": "auto",
            "tools": self.tools,
            "usage": usage.map(usage_json),
            "metadata": self.metadata,
        })
    }
}

fn status(stop: StopReason) -> &'static str {
    match stop {
        StopReason::MaxTokens => "incomplete",
        StopReason::EndTurn | StopReason::ToolUse | StopReason::Pause => "completed",
    }
}

/// The complete response to a request that did not ask to stream.
pub(crate) fn response(echo: &Echo, finish: &Finish, usage: &Usage) -> Value {
    let output: Vec<Value> = blocks(&finish.message)
        .into_iter()
        .map(|block| match block {
            Block::Text(text) => message_item(&new_id("msg"), &text, "completed"),
            Block::Opaque(value) => reasoning_item(&new_id("rs"), &value),
            Block::Tool(call) => function_item(&new_id("fc"), &call, "completed"),
        })
        .collect();
    echo.response(status(finish.stop), &output, Some(usage), None)
}

/// Writes a model's events as Responses streaming events.
pub(crate) struct Streamer {
    echo: Echo,
    started: bool,
    sequence: u64,
    /// Finished output items, which the final event repeats in full.
    output: Vec<Value>,
    /// The id of the message item whose text is streaming.
    text_item: String,
    sequencer: Sequencer,
}

impl Streamer {
    pub(crate) fn new(echo: Echo) -> Self {
        Self { echo, started: false, sequence: 0, output: Vec::new(), text_item: String::new(), sequencer: Sequencer::default() }
    }

    pub(crate) fn on(&mut self, event: Option<anyhow::Result<Event>>) -> Vec<SseEvent> {
        let steps = self.sequencer.on(event);
        let mut out: Vec<Value> = Vec::new();
        if !self.started && !steps.is_empty() {
            self.started = true;
            let response = self.echo.response("in_progress", &[], None, None);
            out.push(json!({ "type": "response.created", "response": response }));
            out.push(json!({ "type": "response.in_progress", "response": response }));
        }
        for step in steps {
            let at = self.output.len();
            match step {
                Step::TextStart => {
                    self.text_item = new_id("msg");
                    let id = &self.text_item;
                    out.push(json!({ "type": "response.output_item.added", "output_index": at, "item": message_item(id, "", "in_progress") }));
                    out.push(json!({
                        "type": "response.content_part.added", "item_id": id, "output_index": at, "content_index": 0, "part": text_part(""),
                    }));
                }
                Step::TextDelta(delta) => out.push(json!({
                    "type": "response.output_text.delta", "item_id": self.text_item, "output_index": at, "content_index": 0,
                    "delta": delta, "logprobs": [],
                })),
                Step::TextEnd(text) => {
                    let id = &self.text_item;
                    let item = message_item(id, &text, "completed");
                    out.push(json!({
                        "type": "response.output_text.done", "item_id": id, "output_index": at, "content_index": 0,
                        "text": text, "logprobs": [],
                    }));
                    out.push(json!({
                        "type": "response.content_part.done", "item_id": id, "output_index": at, "content_index": 0, "part": text_part(&text),
                    }));
                    out.push(json!({ "type": "response.output_item.done", "output_index": at, "item": item }));
                    self.output.push(item);
                }
                Step::Opaque(block) => {
                    let item = reasoning_item(&new_id("rs"), &block);
                    out.push(json!({ "type": "response.output_item.added", "output_index": at, "item": item }));
                    out.push(json!({ "type": "response.output_item.done", "output_index": at, "item": item }));
                    self.output.push(item);
                }
                Step::Tool(call) => {
                    let id = new_id("fc");
                    let item = function_item(&id, &call, "completed");
                    let sent = arguments(&call);
                    out.push(json!({ "type": "response.output_item.added", "output_index": at, "item": function_item(&id, &call, "in_progress") }));
                    out.push(json!({ "type": "response.function_call_arguments.delta", "item_id": id, "output_index": at, "delta": sent }));
                    out.push(json!({ "type": "response.function_call_arguments.done", "item_id": id, "output_index": at, "arguments": sent }));
                    out.push(json!({ "type": "response.output_item.done", "output_index": at, "item": item }));
                    self.output.push(item);
                }
                Step::Finished(stop) => {
                    let status = status(stop);
                    let usage = self.sequencer.usage.unwrap_or_default();
                    out.push(json!({
                        "type": format!("response.{status}"),
                        "response": self.echo.response(status, &self.output, Some(&usage), None),
                    }));
                }
                Step::Failed(message) => out.push(json!({
                    "type": "response.failed",
                    "response": self.echo.response("failed", &self.output, self.sequencer.usage.as_ref(), Some(&message)),
                })),
            }
        }
        out.into_iter()
            .map(|mut event| {
                event["sequence_number"] = json!(self.sequence);
                self.sequence += 1;
                named(event)
            })
            .collect()
    }
}
