use std::collections::BTreeMap;

use anyhow::{Context as _, anyhow, bail};
use serde_json::{Value, json};

use crate::http::Retry;
use crate::sse::stream_sse;
use crate::{ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, Usage};

const API_VERSION: &str = "2026-10-21";
/// Enables `fallbacks`: on a safety decline the API re-runs the request on a
/// fallback model inside the same call instead of stopping.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Enables server-side compaction of long conversations.
const COMPACTION_BETA: &str = "compact-2026-01-12";

/// How long the provider keeps a conversation's cached prefix between
/// requests. Reading from the cache costs a small fraction of normal input,
/// and each read restarts the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheLifetime {
    /// Nothing is cached. Only for prompts that differ from their first
    /// words on every request, where caching would cost extra for no gain.
    Off,
    /// The default. Right when requests follow each other within five
    /// minutes, as the turns of an agent run do.
    FiveMinutes,
    /// Costs more to write, so it pays only when a person typically takes
    /// between five minutes and an hour to reply.
    OneHour,
}

/// Claude through the Anthropic Messages API, streamed.
#[derive(Clone)]
pub struct Anthropic {
    api_key: String,
    base_url: String,
    model: String,
    max_tokens: u32,
    effort: String,
    system: Option<String>,
    fallbacks: bool,
    eager_tool_input: bool,
    cache: CacheLifetime,
    compaction: bool,
    show_thinking: bool,
    retry: Retry,
    client: reqwest::Client,
}

impl Anthropic {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: "https://api.anthropic.com".into(),
            model: "claude-opus-5-5".into(),
            max_tokens: 64_000,
            effort: "medium".into(),
            system: None,
            fallbacks: true,
            eager_tool_input: true,
            cache: CacheLifetime::FiveMinutes,
            compaction: false,
            show_thinking: true,
            retry: Retry::default(),
            client: crate::http::client(),
        }
    }

    /// Reads the key from `ANTHROPIC_API_KEY` and, if set, the host from `ANTHROPIC_BASE_URL`.
    pub fn from_env() -> anyhow::Result<Self> {
        let key = std::env::var("ANTHROPIC_API_KEY").context("ANTHROPIC_API_KEY is not set")?;
        let model = Self::new(key);
        Ok(match std::env::var("ANTHROPIC_BASE_URL") {
            Ok(url) if !url.is_empty() => model.base_url(url),
            _ => model,
        })
    }

    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    pub fn max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    /// Thinking depth and overall token spend: `low`, `medium`, `high`, `xhigh` or `max`.
    pub fn effort(mut self, effort: impl Into<String>) -> Self {
        self.effort = effort.into();
        self
    }

    /// Whether a safety decline is retried on a fallback model. On by default.
    /// Turn it off for platforms that reject the parameter.
    pub fn fallbacks(mut self, fallbacks: bool) -> Self {
        self.fallbacks = fallbacks;
        self
    }

    /// Whether tool input streams as it is generated rather than arriving in
    /// one burst once complete. On by default against the Anthropic API.
    pub fn eager_tool_input(mut self, eager: bool) -> Self {
        self.eager_tool_input = eager;
        self
    }

    /// How long the conversation so far stays cached between requests. On
    /// by default at five minutes: every turn of a conversation resends all
    /// of it, and caching reprices what was already sent to a fraction of
    /// its cost.
    ///
    /// Caching matches on the start of the request, so it only works while
    /// the system prompt and the set of tools stay the same from one request
    /// to the next. Put anything that changes, such as the date, in a
    /// message rather than in the system prompt.
    pub fn cache(mut self, lifetime: CacheLifetime) -> Self {
        self.cache = lifetime;
        self
    }

    /// Lets the API summarize the older part of a conversation once it
    /// grows very long, instead of failing when the context window fills.
    /// Off by default: it is a beta feature that not every model supports.
    pub fn compaction(mut self, compaction: bool) -> Self {
        self.compaction = compaction;
        self
    }

    /// Whether to ask for a summary of the model's reasoning, to show while
    /// it works. On by default; without it current models keep their
    /// reasoning to themselves.
    pub fn show_thinking(mut self, show: bool) -> Self {
        self.show_thinking = show;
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

    /// Points at a different host, e.g. a proxy that keeps the API key
    /// server-side. This turns off [`Self::eager_tool_input`], which some
    /// gateways reject; turn it back on if yours forwards to the real API.
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self.eager_tool_input = false;
        self
    }

    pub(crate) fn body(&self, request: &Request) -> Value {
        let messages: Vec<Value> = request.messages.iter().filter_map(wire_message).collect();
        let mut body = json!({
            "model": self.model,
            "max_tokens": request.max_output_tokens.map_or(self.max_tokens, |asked| asked.min(self.max_tokens)),
            "stream": true,
            "thinking": { "type": "adaptive" },
            "output_config": { "effort": self.effort },
            "messages": messages,
        });
        if self.show_thinking {
            body["thinking"]["display"] = json!("summarized");
        }
        if let Some(schema) = &request.output_schema {
            body["output_config"]["format"] = json!({ "type": "json_schema", "schema": schema });
        }
        // A request that already carries cache markers, from a client of a
        // Forge server's Messages endpoint, is left to manage its own.
        let marker = match self.cache {
            _ if messages.iter().any(has_cache_marker) => None,
            CacheLifetime::Off => None,
            CacheLifetime::FiveMinutes => Some(json!({ "type": "ephemeral" })),
            CacheLifetime::OneHour => Some(json!({ "type": "ephemeral", "ttl": "1h" })),
        };
        let system = crate::join_system(self.system.as_deref(), request.system.as_deref());
        if let Some(system) = &system {
            let mut block = json!({ "type": "text", "text": system });
            if let Some(marker) = &marker {
                // Tools and system come first in the request, so this one
                // mark lets every conversation reuse both.
                block["cache_control"] = marker.clone();
            }
            body["system"] = json!([block]);
        }
        if let Some(marker) = &marker {
            // Caches the conversation up to its newest message, moving
            // forward by itself as the conversation grows.
            body["cache_control"] = marker.clone();
        }
        if self.compaction {
            body["context_management"] = json!({ "edits": [{ "type": "compact_20260112" }] });
        }
        if self.fallbacks {
            body["fallbacks"] = json!("default");
        }
        if !request.tools.is_empty() {
            let mut tools: Vec<Value> = crate::in_stable_order(&request.tools)
                .into_iter()
                .map(|tool| {
                    let mut wire = json!({
                        "name": tool.name,
                        "description": tool.description,
                        "input_schema": tool.input_schema,
                    });
                    if self.eager_tool_input {
                        wire["eager_input_streaming"] = json!(true);
                    }
                    wire
                })
                .collect();
            // With no system prompt, the tools are the shared start of
            // every conversation and get the mark instead.
            if let (None, Some(marker), Some(last)) = (&system, &marker, tools.last_mut()) {
                last["cache_control"] = marker.clone();
            }
            body["tools"] = json!(tools);
        }
        body
    }

    /// A request to `path` with the headers every call needs. Batches
    /// cannot use fallbacks, so they leave that beta out.
    pub(crate) fn request(&self, method: reqwest::Method, path: &str, streaming: bool) -> reqwest::RequestBuilder {
        let mut http = self
            .client
            .request(method, format!("{}{path}", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION);
        if let Some(betas) = self.betas(streaming) {
            http = http.header("anthropic-beta", betas);
        }
        http
    }

    pub(crate) fn retry(&self) -> Retry {
        self.retry
    }

    fn betas(&self, streaming: bool) -> Option<String> {
        let betas: Vec<&str> =
            [(self.fallbacks && streaming, FALLBACK_BETA), (self.compaction, COMPACTION_BETA)].into_iter().filter(|(on, _)| *on).map(|(_, beta)| beta).collect();
        (!betas.is_empty()).then(|| betas.join(","))
    }
}

/// Whether a message on its way to the API already carries a cache marker.
fn has_cache_marker(message: &Value) -> bool {
    message["content"].as_array().into_iter().flatten().any(|block| !block["cache_control"].is_null())
}

/// Converts a message to the API's shape, or `None` if it has nothing to send.
fn wire_message(message: &ChatMessage) -> Option<Value> {
    let content: Vec<Value> = message
        .parts
        .iter()
        .filter_map(|part| match part {
            // The API rejects empty text blocks.
            Part::Text(text) if text.is_empty() => None,
            Part::Text(text) => Some(json!({ "type": "text", "text": text })),
            Part::File(file) => Some(match file.media_type.as_str() {
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" => json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": file.media_type, "data": file.data },
                }),
                "application/pdf" => json!({
                    "type": "document",
                    "source": { "type": "base64", "media_type": file.media_type, "data": file.data },
                }),
                _ => json!({ "type": "text", "text": file.as_text_block() }),
            }),
            Part::ToolCall(call) => Some(json!({
                "type": "tool_use",
                "id": call.id,
                "name": call.name,
                // Malformed input was already reported to the model in the
                // tool result; the block itself must still carry an object.
                "input": if call.input.is_object() { call.input.clone() } else { json!({}) },
            })),
            Part::ToolResult(result) => Some(json!({
                "type": "tool_result",
                "tool_use_id": result.call_id,
                "content": result.output,
                "is_error": result.is_error,
            })),
            // Thinking and other provider blocks go back exactly as received.
            Part::Opaque(block) => Some(block.clone()),
        })
        .collect();
    (!content.is_empty()).then(|| json!({ "role": message.role.as_str(), "content": content }))
}

impl ChatModel for Anthropic {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn stream(&self, request: Request) -> EventStream {
        let http = self.request(reqwest::Method::POST, "/v1/messages", true).json(&self.body(&request));
        let mut reply = Reply::default();
        stream_sse(http, self.retry, move |data| data.map_or_else(|| Ok(Vec::new()), |data| reply.on_event(data)))
    }
}

/// Rebuilds the assistant message from stream events.
///
/// Each content block is kept as the JSON the API sent, with deltas applied,
/// so blocks this code does not interpret (thinking and its signature, and
/// anything added later) survive intact for the next request.
#[derive(Default)]
struct Reply {
    blocks: BTreeMap<u64, Block>,
    stop: Option<StopReason>,
    /// The latest counts the API reported; `None` until it reports any.
    usage: Option<Usage>,
}

struct Block {
    json: Value,
    /// Tool input arrives as fragments of JSON text.
    input_json: String,
}

impl Reply {
    fn on_event(&mut self, data: &str) -> anyhow::Result<Vec<Event>> {
        let event: Value = serde_json::from_str(data).context("malformed event from the API")?;
        let index = event["index"].as_u64().unwrap_or(0);
        match event["type"].as_str() {
            Some("content_block_start") => {
                let json = event["content_block"].clone();
                let started = (json["type"] == "tool_use").then(|| Event::ToolCallStarted {
                    id: json["id"].as_str().unwrap_or_default().to_owned(),
                    name: json["name"].as_str().unwrap_or_default().to_owned(),
                });
                self.blocks.insert(index, Block { json, input_json: String::new() });
                Ok(started.into_iter().collect())
            }
            Some("content_block_delta") => {
                let Some(block) = self.blocks.get_mut(&index) else { return Ok(Vec::new()) };
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        let text = delta["text"].as_str().unwrap_or_default();
                        append(&mut block.json, "text", text);
                        Ok(vec![Event::Text(text.to_owned())])
                    }
                    Some("thinking_delta") => {
                        let thinking = delta["thinking"].as_str().unwrap_or_default();
                        append(&mut block.json, "thinking", thinking);
                        Ok(if thinking.is_empty() { Vec::new() } else { vec![Event::Thinking(thinking.to_owned())] })
                    }
                    Some("signature_delta") => {
                        block.json["signature"] = delta["signature"].clone();
                        Ok(Vec::new())
                    }
                    Some("input_json_delta") => {
                        block.input_json.push_str(delta["partial_json"].as_str().unwrap_or_default());
                        Ok(Vec::new())
                    }
                    // A kind of block this code does not know, such as a
                    // compaction summary. Its deltas name the fields they
                    // extend, which is enough to keep the block whole.
                    _ => {
                        for (field, value) in delta.as_object().into_iter().flatten() {
                            match value {
                                _ if field == "type" => {}
                                Value::String(more) if block.json[field].is_string() => append(&mut block.json, field, more),
                                other => block.json[field] = other.clone(),
                            }
                        }
                        Ok(Vec::new())
                    }
                }
            }
            Some("message_delta") => {
                self.stop = match event["delta"]["stop_reason"].as_str() {
                    // The model (and any fallback) declined. A refusal can cut
                    // a tool call off mid-input, so the turn is discarded.
                    Some("refusal") => {
                        let reason = event["delta"]["stop_details"]["explanation"].as_str();
                        return Err(anyhow!(
                            "the model declined this request{}",
                            reason.map(|r| format!(": {r}")).unwrap_or_default()
                        ));
                    }
                    Some("tool_use") => Some(StopReason::ToolUse),
                    Some("max_tokens") => Some(StopReason::MaxTokens),
                    Some("pause_turn") => Some(StopReason::Pause),
                    Some(_) => Some(StopReason::EndTurn),
                    None => self.stop,
                };
                self.read_usage(&event["usage"]);
                Ok(Vec::new())
            }
            // Input tokens are known up front. Reporting them now means a
            // reply that is stopped early is still accounted for.
            Some("message_start") => {
                self.read_usage(&event["message"]["usage"]);
                Ok(self.usage.map(Event::Usage).into_iter().collect())
            }
            Some("message_stop") => {
                let mut events: Vec<Event> = self.usage.map(Event::Usage).into_iter().collect();
                events.push(Event::Finished(self.finish()));
                Ok(events)
            }
            Some("error") => {
                bail!("{}", event["error"]["message"].as_str().unwrap_or("the API reported an error"))
            }
            // Blocks this code does not interpret are complete here; saying so
            // lets a relay place them between the text around them.
            Some("content_block_stop") => Ok(self
                .blocks
                .get(&index)
                .filter(|block| !matches!(block.json["type"].as_str(), Some("text" | "tool_use")))
                .map(|block| Event::Opaque(block.json.clone()))
                .into_iter()
                .collect()),
            // `ping` needs no action.
            _ => Ok(Vec::new()),
        }
    }

    /// Applies a `usage` object. Counts are cumulative, and a later object
    /// may repeat only some of them.
    fn read_usage(&mut self, usage: &Value) {
        if !usage.is_object() {
            return;
        }
        let current = self.usage.get_or_insert_with(Usage::default);
        let fields = [
            ("input_tokens", &mut current.input_tokens),
            ("output_tokens", &mut current.output_tokens),
            ("cache_read_input_tokens", &mut current.cache_read_tokens),
            ("cache_creation_input_tokens", &mut current.cache_write_tokens),
        ];
        for (name, slot) in fields {
            if let Some(count) = usage[name].as_u64() {
                *slot = count;
            }
        }
    }

    fn finish(&mut self) -> Finish {
        let parts = std::mem::take(&mut self.blocks)
            .into_values()
            .filter_map(|block| match block.json["type"].as_str() {
                Some("text") => {
                    let text = block.json["text"].as_str().unwrap_or_default();
                    (!text.is_empty()).then(|| Part::Text(text.to_owned()))
                }
                Some("tool_use") => {
                    // No fragments means the tool takes no input. Parse
                    // strictly: with eager streaming the API does not validate
                    // the JSON, so a parse failure is reported, never guessed at.
                    let raw = if block.input_json.is_empty() { "{}" } else { &block.input_json };
                    let (input, malformed_input) = match serde_json::from_str::<Value>(raw) {
                        Ok(input) if input.is_object() => (input, None),
                        _ => (json!({}), Some(raw.to_owned())),
                    };
                    Some(Part::ToolCall(ToolCall {
                        id: block.json["id"].as_str().unwrap_or_default().to_owned(),
                        name: block.json["name"].as_str().unwrap_or_default().to_owned(),
                        input,
                        malformed_input,
                    }))
                }
                _ => Some(Part::Opaque(block.json)),
            })
            .collect();
        Finish {
            message: ChatMessage { role: Role::Assistant, parts },
            stop: self.stop.unwrap_or(StopReason::EndTurn),
        }
    }
}

/// Appends `text` to the string field `key` of a JSON object.
fn append(block: &mut Value, key: &str, text: &str) {
    let current = block[key].as_str().unwrap_or_default();
    block[key] = Value::String(format!("{current}{text}"));
}
