use std::collections::BTreeMap;

use anyhow::Context as _;
use serde_json::{Value, json};

use crate::http::Retry;
use crate::sse::stream_sse;
use crate::{ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, Usage};

/// Any server speaking the OpenAI chat-completions protocol: OpenAI itself,
/// Ollama, LM Studio, vLLM and most gateways.
#[derive(Clone)]
pub struct OpenAiCompatible {
    base_url: String,
    api_key: Option<String>,
    model: String,
    system: Option<String>,
    report_usage: bool,
    retry: Retry,
    client: reqwest::Client,
}

impl OpenAiCompatible {
    /// `base_url` includes the version path, e.g. `https://api.openai.com/v1`.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: None,
            model: model.into(),
            system: None,
            report_usage: true,
            retry: Retry::default(),
            client: crate::http::client(),
        }
    }

    /// OpenAI's own API. Set the key with [`Self::api_key`].
    pub fn openai(model: impl Into<String>) -> Self {
        Self::new("https://api.openai.com/v1", model)
    }

    /// A local Ollama server on its default port. Needs no API key.
    pub fn ollama(model: impl Into<String>) -> Self {
        Self::new("http://localhost:11434/v1", model)
    }

    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    /// How many times a request that failed before replying is tried
    /// again, 2 unless set. Covers rate limits, overload and lost connections.
    pub fn max_retries(mut self, retries: u32) -> Self {
        self.retry.max_retries = retries;
        self
    }

    /// Uses your own HTTP client, for example to change its timeouts.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    /// Whether to ask the server for token counts, on by default. Turn it
    /// off for a server that rejects the `stream_options` field.
    pub fn report_usage(mut self, report: bool) -> Self {
        self.report_usage = report;
        self
    }

    fn body(&self, request: &Request) -> Value {
        let mut messages: Vec<Value> = Vec::new();
        if let Some(system) = crate::join_system(self.system.as_deref(), request.system.as_deref()) {
            messages.push(json!({ "role": "system", "content": system }));
        }
        for message in &request.messages {
            wire_message(message, &mut messages);
        }
        let mut body = json!({ "model": self.model, "stream": true, "messages": messages });
        if let Some(schema) = &request.output_schema {
            body["response_format"] = json!({ "type": "json_schema", "json_schema": { "name": "output", "schema": schema } });
        }
        if let Some(limit) = request.max_output_tokens {
            body["max_completion_tokens"] = json!(limit);
        }
        if self.report_usage {
            body["stream_options"] = json!({ "include_usage": true });
        }
        if !request.tools.is_empty() {
            let tools: Vec<Value> = crate::in_stable_order(&request.tools)
                .into_iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.input_schema,
                        },
                    })
                })
                .collect();
            body["tools"] = json!(tools);
        }
        body
    }
}

/// Appends the protocol's messages for one of ours: each tool result is its
/// own `tool` message, and provider-specific blocks from other APIs are skipped.
fn wire_message(message: &ChatMessage, out: &mut Vec<Value>) {
    for part in &message.parts {
        if let Part::ToolResult(result) = part {
            out.push(json!({ "role": "tool", "tool_call_id": result.call_id, "content": result.output }));
        }
    }
    let text = message.text();
    let calls: Vec<Value> = message
        .tool_calls()
        .map(|call| {
            json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.input.to_string() },
            })
        })
        .collect();
    if text.is_empty() && calls.is_empty() && message.files().next().is_none() {
        return;
    }
    // Plain text stays a plain string, which every compatible server reads.
    // Attachments need the list form.
    let content = if message.files().next().is_none() {
        json!(text)
    } else {
        let parts: Vec<Value> = message
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) if !text.is_empty() => Some(json!({ "type": "text", "text": text })),
                Part::File(file) if file.is_image() => Some(json!({ "type": "image_url", "image_url": { "url": file.data_url() } })),
                Part::File(file) if file.media_type == "application/pdf" => Some(json!({
                    "type": "file",
                    "file": { "filename": file.name.as_deref().unwrap_or("document.pdf"), "file_data": file.data_url() },
                })),
                Part::File(file) => Some(json!({ "type": "text", "text": file.as_text_block() })),
                _ => None,
            })
            .collect();
        json!(parts)
    };
    let mut wire = json!({ "role": message.role.as_str(), "content": content });
    if !calls.is_empty() {
        wire["tool_calls"] = json!(calls);
    }
    out.push(wire);
}

impl ChatModel for OpenAiCompatible {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn stream(&self, request: Request) -> EventStream {
        let mut http = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&self.body(&request));
        if let Some(key) = &self.api_key {
            http = http.bearer_auth(key);
        }
        let mut reply = Reply { await_usage: self.report_usage, ..Reply::default() };
        stream_sse(http, self.retry, move |data| match data {
            Some(data) => reply.on_event(data),
            None => Ok(reply.on_close()),
        })
    }
}

#[derive(Default)]
struct Reply {
    text: String,
    calls: BTreeMap<u64, PendingCall>,
    /// Usage arrives in its own chunk after the one that ends the reply, so
    /// when it was asked for the finished turn is held until the stream ends.
    await_usage: bool,
    finished: Option<Finish>,
    usage: Option<Usage>,
}

#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    arguments: String,
}

impl Reply {
    fn on_event(&mut self, data: &str) -> anyhow::Result<Vec<Event>> {
        if data == "[DONE]" {
            // Servers that omit `finish_reason` still end with this marker.
            let finish = self.finished.take().unwrap_or_else(|| self.finish(None));
            return Ok(self.end(finish));
        }
        let event: Value = serde_json::from_str(data).context("malformed event from the server")?;
        if let Some(message) = event["error"]["message"].as_str() {
            anyhow::bail!("{message}");
        }
        let choice = &event["choices"][0];
        let mut events = Vec::new();

        if let Some(usage) = event["usage"].as_object() {
            let count = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or(0);
            let cached = event["usage"]["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0);
            self.usage = Some(Usage {
                // The prompt count includes the cached part; keep them apart.
                input_tokens: count("prompt_tokens").saturating_sub(cached),
                output_tokens: count("completion_tokens"),
                cache_read_tokens: cached,
                cache_write_tokens: 0,
            });
            if let Some(finish) = self.finished.take() {
                return Ok(self.end(finish));
            }
        }

        if let Some(text) = choice["delta"]["content"].as_str().filter(|text| !text.is_empty()) {
            self.text.push_str(text);
            events.push(Event::Text(text.to_owned()));
        }
        for delta in choice["delta"]["tool_calls"].as_array().into_iter().flatten() {
            let index = delta["index"].as_u64().unwrap_or(0);
            let is_new = !self.calls.contains_key(&index);
            let call = self.calls.entry(index).or_default();
            if let Some(id) = delta["id"].as_str() {
                call.id = id.to_owned();
            }
            if let Some(name) = delta["function"]["name"].as_str() {
                call.name.push_str(name);
            }
            if let Some(arguments) = delta["function"]["arguments"].as_str() {
                call.arguments.push_str(arguments);
            }
            if is_new {
                events.push(Event::ToolCallStarted { id: call.id.clone(), name: call.name.clone() });
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            let finish = self.finish(Some(reason));
            if self.await_usage && self.usage.is_none() {
                self.finished = Some(finish);
            } else {
                events.extend(self.end(finish));
            }
        }
        Ok(events)
    }

    /// The connection closed. A server that ignored the request for usage
    /// and sent no `[DONE]` has still finished its reply.
    fn on_close(&mut self) -> Vec<Event> {
        match self.finished.take() {
            Some(finish) => self.end(finish),
            None => Vec::new(),
        }
    }

    fn end(&mut self, finish: Finish) -> Vec<Event> {
        let mut events: Vec<Event> = self.usage.take().map(Event::Usage).into_iter().collect();
        events.push(Event::Finished(finish));
        events
    }

    fn finish(&mut self, reason: Option<&str>) -> Finish {
        let mut parts = Vec::new();
        if !self.text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut self.text)));
        }
        for (index, call) in std::mem::take(&mut self.calls) {
            let raw = if call.arguments.trim().is_empty() { "{}" } else { call.arguments.as_str() };
            let (input, malformed_input) = match serde_json::from_str::<Value>(raw) {
                Ok(input) if input.is_object() => (input, None),
                _ => (json!({}), Some(raw.to_owned())),
            };
            parts.push(Part::ToolCall(ToolCall {
                // Some local servers leave the id out; results still need one to refer to.
                id: if call.id.is_empty() { format!("call_{index}") } else { call.id },
                name: call.name,
                input,
                malformed_input,
            }));
        }
        let has_calls = parts.iter().any(|part| matches!(part, Part::ToolCall(_)));
        let stop = match reason {
            Some("length") => StopReason::MaxTokens,
            _ if has_calls => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        };
        Finish { message: ChatMessage { role: Role::Assistant, parts }, stop }
    }
}
