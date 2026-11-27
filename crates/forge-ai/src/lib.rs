//! Forge AI: the model interface, providers, tools and the agent loop. No UI
//! dependencies, so the same code runs in a desktop app and on a server.

mod agent;
mod anthropic;
mod attachment;
mod batch;
mod embed;
mod http;
mod mock;
mod openai;
mod remote;
mod runtime;
mod sse;
mod structured;
mod tool;

pub use agent::{Agent, AgentEvent, AgentStream, Approver};
pub use anthropic::{Anthropic, CacheLifetime};
pub use attachment::Attachment;
pub use batch::{BatchItem, BatchOutcome, BatchResult, BatchStatus};
pub use embed::{Embedder, OpenAiEmbeddings, WordEmbedder};
pub use mock::MockModel;
pub use openai::OpenAiCompatible;
pub use remote::{ChatFrame, ChatRequest, RemoteModel};
pub use runtime::{on_runtime, runtime};
pub use sse::SseParser;
pub use structured::{extract, schema_for};
pub use tool::{NoArgs, Tool, ToolSpec};

use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// A model's request to run a tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    /// The raw text the model produced when it was not valid JSON. The agent
    /// loop reports it back to the model instead of running the tool.
    pub malformed_input: Option<String>,
}

/// What a tool returned, sent back to the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub output: String,
    pub is_error: bool,
}

/// One piece of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Part {
    Text(String),
    /// An image or document the user attached.
    File(Attachment),
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    /// A provider-specific block, such as Claude's signed thinking, kept
    /// exactly as received. It must be sent back unchanged to the provider
    /// that produced it; other providers skip it.
    Opaque(Value),
}

/// One message of a conversation. Serializes to JSON, so a conversation can
/// be saved and later continued exactly as the model last saw it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub parts: Vec<Part>,
}

impl ChatMessage {
    pub fn user(text: impl Into<String>) -> Self {
        Self { role: Role::User, parts: vec![Part::Text(text.into())] }
    }

    /// A user message with files attached. The files come first, which is
    /// where models read them best.
    pub fn user_with(text: impl Into<String>, files: impl IntoIterator<Item = Attachment>) -> Self {
        let mut parts: Vec<Part> = files.into_iter().map(Part::File).collect();
        parts.push(Part::Text(text.into()));
        Self { role: Role::User, parts }
    }

    pub fn files(&self) -> impl Iterator<Item = &Attachment> {
        self.parts.iter().filter_map(|part| match part {
            Part::File(file) => Some(file),
            _ => None,
        })
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self { role: Role::Assistant, parts: vec![Part::Text(text.into())] }
    }

    /// The message's text parts joined together.
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.parts.iter().filter_map(|part| match part {
            Part::ToolCall(call) => Some(call),
            _ => None,
        })
    }
}

/// What to send to a model for one turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub messages: Vec<ChatMessage>,
    /// Tools the model may call this turn.
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    /// An opaque id for the chat this turn belongs to. Models ignore it; a
    /// Forge server uses it to add up usage per chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// Instructions for this turn, added after any the model was set up with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The most tokens the reply may run to. A model set up with a lower
    /// cap keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// A JSON Schema the reply must match. The reply is then JSON text of
    /// that shape and nothing else. See [`extract`] for the typed way in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
}

impl Request {
    pub fn new(messages: Vec<ChatMessage>) -> Self {
        Self { messages, ..Self::default() }
    }
}

/// The model's own instructions followed by the request's.
pub(crate) fn join_system(configured: Option<&str>, requested: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = [configured, requested].into_iter().flatten().filter(|text| !text.trim().is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Tools sorted by name. Providers cache a request by its leading bytes,
/// and tools come first, so the same set must always be sent the same way.
pub(crate) fn in_stable_order(tools: &[ToolSpec]) -> Vec<&ToolSpec> {
    let mut tools: Vec<&ToolSpec> = tools.iter().collect();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

/// Why the model stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The reply is complete.
    EndTurn,
    /// The model is waiting for the results of its tool calls.
    ToolUse,
    /// The reply hit the output limit and is cut off. Any tool call in it may
    /// be truncated and must not be run.
    MaxTokens,
    /// The provider paused a long turn; send the conversation again to resume.
    Pause,
}

/// Tokens one model turn consumed, as counted by the provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Prompt tokens billed at the normal rate.
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Prompt tokens served from the provider's cache.
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// Prompt tokens written to the provider's cache.
    #[serde(default)]
    pub cache_write_tokens: u64,
}

impl Usage {
    /// Every token the turn touched, cached or not.
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_write_tokens
    }

    pub fn add(&mut self, other: &Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }
}

/// The end of one model turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finish {
    /// The complete assistant message. Append it to the conversation as is:
    /// it can carry [`Part::Opaque`] blocks the provider needs to see again.
    pub message: ChatMessage,
    pub stop: StopReason,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Event {
    /// Reply text to append.
    Text(String),
    /// The model began a tool call; its input is still streaming.
    ToolCallStarted { id: String, name: String },
    /// A piece of the model's reasoning, to show while it works. It is not
    /// part of the reply.
    Thinking(String),
    /// A complete provider-specific block, such as Claude's thinking, sent
    /// at the point in the reply where it occurred. The same block is in
    /// the finished message; this only tells a relay where it belongs.
    Opaque(Value),
    /// The turn's usage so far. A later one replaces an earlier one, so a
    /// turn that is stopped early still reports what it had consumed.
    /// Providers that do not report usage never send this.
    Usage(Usage),
    /// Always the last event of a successful turn.
    Finished(Finish),
}

/// The events of one model turn. A refusal or failure arrives as an `Err`.
pub type EventStream = BoxStream<'static, anyhow::Result<Event>>;

/// A model that turns a conversation into a streamed reply.
///
/// The returned stream can be polled from any executor, including a UI
/// thread: providers do their I/O on [`runtime`] and forward events through a
/// channel. Dropping the stream cancels the request.
pub trait ChatModel: Send + Sync + 'static {
    fn name(&self) -> String;

    fn stream(&self, request: Request) -> EventStream;
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_survives_being_saved_and_loaded() {
        let message = ChatMessage {
            role: Role::Assistant,
            parts: vec![
                Part::Opaque(json!({"type": "thinking", "thinking": "hm", "signature": "sig"})),
                Part::Text("Checking.".into()),
                Part::ToolCall(ToolCall {
                    id: "t1".into(),
                    name: "get_weather".into(),
                    input: json!({"city": "Paris", "days": 2}),
                    malformed_input: None,
                }),
                Part::ToolResult(ToolResult { call_id: "t1".into(), output: "18C".into(), is_error: false }),
            ],
        };
        let saved = serde_json::to_string(&message).unwrap();
        assert_eq!(serde_json::from_str::<ChatMessage>(&saved).unwrap(), message);
    }
}
