//! Anthropic's Messages API: `POST /v1/messages`.

use axum::response::sse::Event as SseEvent;
use forge_ai::{ChatMessage, ChatRequest, Event, Finish, Part, Role, StopReason, ToolCall, ToolResult, ToolSpec, Usage};
use forge_net::ApiError;
use serde_json::{Value, json};

use super::{Block, Sequencer, Step, arguments, bad, blocks, inline_file, named, new_id, plain_text};

/// Reads a Messages request. Returns the turn to run and whether to stream it.
pub(crate) fn parse(body: &Value) -> Result<(ChatRequest, bool), ApiError> {
    let model = body["model"].as_str().ok_or_else(|| bad("model: field required"))?;
    let listed = body["messages"].as_array().ok_or_else(|| bad("messages: field required"))?;
    if listed.is_empty() {
        return Err(bad("messages: at least one message is required"));
    }
    let messages = listed.iter().enumerate().map(|(index, message)| parse_message(index, message)).collect::<Result<_, _>>()?;

    let mut tools = Vec::new();
    for (index, tool) in body["tools"].as_array().into_iter().flatten().enumerate() {
        if tool["type"].as_str().is_some_and(|kind| kind != "custom") {
            return Err(bad(format!("tools.{index}: this server only supports tools you define, not built-in ones")));
        }
        tools.push(ToolSpec {
            name: tool["name"].as_str().ok_or_else(|| bad(format!("tools.{index}.name: field required")))?.to_owned(),
            description: tool["description"].as_str().unwrap_or_default().to_owned(),
            input_schema: match &tool["input_schema"] {
                Value::Null => json!({ "type": "object", "properties": {} }),
                schema => schema.clone(),
            },
        });
    }
    match body["tool_choice"]["type"].as_str() {
        None | Some("auto") => {}
        Some("none") => tools.clear(),
        Some(other) => return Err(bad(format!("tool_choice: `{other}` is not supported by this server; use `auto` or `none`"))),
    }

    let system = plain_text(&body["system"]);
    let request = ChatRequest {
        model: Some(model.to_owned()),
        messages,
        tools,
        conversation: None,
        system: (!system.is_empty()).then_some(system),
        max_output_tokens: body["max_tokens"].as_u64().map(|limit| limit.min(u32::MAX as u64) as u32),
        output_schema: match &body["output_config"]["format"]["schema"] {
            Value::Null => None,
            schema => Some(schema.clone()),
        },
    };
    Ok((request, body["stream"].as_bool().unwrap_or(false)))
}

fn parse_message(index: usize, message: &Value) -> Result<ChatMessage, ApiError> {
    let role = match message["role"].as_str() {
        Some("user") => Role::User,
        Some("assistant") => Role::Assistant,
        _ => return Err(bad(format!("messages.{index}.role: must be `user` or `assistant`"))),
    };
    let parts = match &message["content"] {
        Value::String(text) => vec![Part::Text(text.clone())],
        Value::Array(content) => content.iter().map(parse_block).collect(),
        _ => return Err(bad(format!("messages.{index}.content: field required"))),
    };
    Ok(ChatMessage { role, parts })
}

fn parse_block(block: &Value) -> Part {
    match block["type"].as_str() {
        Some("text") => Part::Text(block["text"].as_str().unwrap_or_default().to_owned()),
        Some("tool_use") => Part::ToolCall(ToolCall {
            id: block["id"].as_str().unwrap_or_default().to_owned(),
            name: block["name"].as_str().unwrap_or_default().to_owned(),
            input: if block["input"].is_object() { block["input"].clone() } else { json!({}) },
            malformed_input: None,
        }),
        Some("tool_result") => Part::ToolResult(ToolResult {
            call_id: block["tool_use_id"].as_str().unwrap_or_default().to_owned(),
            output: plain_text(&block["content"]),
            is_error: block["is_error"].as_bool().unwrap_or(false),
        }),
        // An image or document given inline is something every model can be
        // sent. One that carries its own cache mark is left as it came.
        Some("image" | "document") if block["source"]["type"] == "base64" && block["cache_control"].is_null() => {
            let source = &block["source"];
            Part::File(inline_file(
                source["media_type"].as_str().unwrap_or_default(),
                source["data"].as_str().unwrap_or_default(),
                block["title"].as_str(),
            ))
        }
        // Thinking, files given by URL and anything newer go to the model
        // untouched. A Claude model reads them; other models never see them.
        _ => Part::Opaque(block.clone()),
    }
}

fn stop_reason(stop: StopReason) -> &'static str {
    match stop {
        StopReason::EndTurn => "end_turn",
        StopReason::ToolUse => "tool_use",
        StopReason::MaxTokens => "max_tokens",
        StopReason::Pause => "pause_turn",
    }
}

fn usage_json(usage: &Usage) -> Value {
    json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "cache_read_input_tokens": usage.cache_read_tokens,
        "cache_creation_input_tokens": usage.cache_write_tokens,
    })
}

/// The complete response to a request that did not ask to stream.
pub(crate) fn response(model: &str, finish: &Finish, usage: &Usage) -> Value {
    let content: Vec<Value> = blocks(&finish.message)
        .into_iter()
        .map(|block| match block {
            Block::Text(text) => json!({ "type": "text", "text": text }),
            Block::Opaque(value) => value,
            Block::Tool(call) => json!({ "type": "tool_use", "id": call.id, "name": call.name, "input": call.input }),
        })
        .collect();
    json!({
        "id": new_id("msg"),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content,
        "stop_reason": stop_reason(finish.stop),
        "stop_sequence": null,
        "usage": usage_json(usage),
    })
}

/// Writes a model's events as Messages streaming events.
pub(crate) struct Streamer {
    model: String,
    started: bool,
    index: usize,
    sequencer: Sequencer,
}

impl Streamer {
    pub(crate) fn new(model: String) -> Self {
        Self { model, started: false, index: 0, sequencer: Sequencer::default() }
    }

    pub(crate) fn on(&mut self, event: Option<anyhow::Result<Event>>) -> Vec<SseEvent> {
        let steps = self.sequencer.on(event);
        let mut out = Vec::new();
        // Sent with the first thing there is to say, by which time a model
        // that counts its input up front has reported it.
        if !self.started && !steps.is_empty() {
            self.started = true;
            out.push(json!({
                "type": "message_start",
                "message": {
                    "id": new_id("msg"),
                    "type": "message",
                    "role": "assistant",
                    "model": self.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": usage_json(&Usage { output_tokens: 0, ..self.sequencer.usage.unwrap_or_default() }),
                },
            }));
        }
        let index = &mut self.index;
        fn whole_block(out: &mut Vec<Value>, index: &mut usize, block: Value, delta: Option<Value>) {
            out.push(json!({ "type": "content_block_start", "index": *index, "content_block": block }));
            if let Some(delta) = delta {
                out.push(json!({ "type": "content_block_delta", "index": *index, "delta": delta }));
            }
            out.push(json!({ "type": "content_block_stop", "index": *index }));
            *index += 1;
        }
        for step in steps {
            match step {
                Step::TextStart => out.push(json!({
                    "type": "content_block_start", "index": *index, "content_block": { "type": "text", "text": "" },
                })),
                Step::TextDelta(text) => out.push(json!({
                    "type": "content_block_delta", "index": *index, "delta": { "type": "text_delta", "text": text },
                })),
                Step::TextEnd(_) => {
                    out.push(json!({ "type": "content_block_stop", "index": *index }));
                    *index += 1;
                }
                Step::Opaque(block) => whole_block(&mut out, index, block, None),
                Step::Tool(call) => whole_block(
                    &mut out,
                    index,
                    json!({ "type": "tool_use", "id": call.id, "name": call.name, "input": {} }),
                    Some(json!({ "type": "input_json_delta", "partial_json": arguments(&call) })),
                ),
                Step::Finished(stop) => {
                    out.push(json!({
                        "type": "message_delta",
                        "delta": { "stop_reason": stop_reason(stop), "stop_sequence": null },
                        "usage": usage_json(&self.sequencer.usage.unwrap_or_default()),
                    }));
                    out.push(json!({ "type": "message_stop" }));
                }
                Step::Failed(message) => out.push(ApiError::new(502, message).to_body()),
            }
        }
        out.into_iter().map(named).collect()
    }
}
