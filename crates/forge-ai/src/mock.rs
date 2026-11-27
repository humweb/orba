use std::{thread, time::Duration};

use futures::{StreamExt as _, channel::mpsc};
use serde_json::json;

use crate::{ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, Usage};

/// An offline model that streams canned markdown. For demos and tests.
///
/// Given a tool that needs no input, it calls that tool once and then quotes
/// the result, which exercises the whole agent loop without a network.
pub struct MockModel {
    /// Delay between text deltas.
    pub delay: Duration,
}

impl Default for MockModel {
    fn default() -> Self {
        Self { delay: Duration::from_millis(15) }
    }
}

impl ChatModel for MockModel {
    fn name(&self) -> String {
        "mock".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        let last = request.messages.last();
        let tool_results: Vec<&str> = last
            .into_iter()
            .flat_map(|message| &message.parts)
            .filter_map(|part| match part {
                Part::ToolResult(result) => Some(result.output.as_str()),
                _ => None,
            })
            .collect();
        // Prefer a tool the user named, so a demo can pick which one runs.
        let prompt = last.map(ChatMessage::text).unwrap_or_default();
        let needs_no_input = |tool: &&crate::ToolSpec| {
            tool.input_schema["required"].as_array().is_none_or(|required| required.is_empty())
        };
        let callable = request
            .tools
            .iter()
            .filter(needs_no_input)
            .find(|tool| prompt.contains(&tool.name))
            .or_else(|| request.tools.iter().find(needs_no_input));

        let attached: Vec<String> = last
            .into_iter()
            .flat_map(ChatMessage::files)
            .map(|file| format!("{} ({}, {} bytes)", file.name.as_deref().unwrap_or("unnamed"), file.media_type, file.bytes().len()))
            .collect();

        let (text, call) = if let Some(schema) = &request.output_schema {
            // Structured output is JSON and nothing else.
            (crate::structured::placeholder(schema).to_string(), None)
        } else if !tool_results.is_empty() {
            (format!("The tool returned: **{}**\n\nThat came back through the agent loop.\n", tool_results.join(", ")), None)
        } else if !attached.is_empty() {
            (format!("You said: **{prompt}**\n\nYou attached: {}.\n", attached.join(", ")), None)
        } else if let Some(tool) = callable {
            let call = ToolCall {
                id: format!("mock_call_{}", request.messages.len()),
                name: tool.name.clone(),
                input: json!({}),
                malformed_input: None,
            };
            (format!("Let me use `{}` for that.\n", tool.name), Some(call))
        } else {
            let reply = format!(
                "You said: **{prompt}**\n\nThis reply comes from `MockModel`, so no network is involved.\n\n\
                 ```rust\nfn main() {{\n    println!(\"hello from forge\");\n}}\n```\n\n\
                 - Streaming goes through the same `ChatModel` trait real providers use.\n\
                 - Swap the model by registering a different one in a plugin.\n"
            );
            (reply, None)
        };

        // Made-up counts, about four characters a token, so apps that show
        // or limit usage have something to work with offline.
        let prompt_chars: usize = request.messages.iter().map(|message| message.text().chars().count()).sum();
        let usage = Usage {
            input_tokens: prompt_chars.div_ceil(4) as u64,
            output_tokens: text.chars().count().div_ceil(4) as u64,
            ..Usage::default()
        };

        let delay = self.delay;
        let (tx, rx) = mpsc::unbounded();
        let structured = request.output_schema.is_some();
        thread::spawn(move || {
            if !structured && tx.unbounded_send(Ok(Event::Thinking("Working out how to reply.".into()))).is_err() {
                return;
            }
            let chars: Vec<char> = text.chars().collect();
            for piece in chars.chunks(4) {
                // A send error means the receiver was dropped: the reply was cancelled.
                if tx.unbounded_send(Ok(Event::Text(piece.iter().collect()))).is_err() {
                    return;
                }
                thread::sleep(delay);
            }
            let mut parts = vec![Part::Text(text)];
            let stop = match call {
                Some(call) => {
                    let started = Event::ToolCallStarted { id: call.id.clone(), name: call.name.clone() };
                    let _ = tx.unbounded_send(Ok(started));
                    parts.push(Part::ToolCall(call));
                    StopReason::ToolUse
                }
                None => StopReason::EndTurn,
            };
            let message = ChatMessage { role: Role::Assistant, parts };
            let _ = tx.unbounded_send(Ok(Event::Usage(usage)));
            let _ = tx.unbounded_send(Ok(Event::Finished(Finish { message, stop })));
        });
        rx.boxed()
    }
}
