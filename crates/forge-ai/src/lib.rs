//! Forge AI: the model interface and providers. No UI dependencies, so the
//! same code runs in a desktop app and on a server.

mod anthropic;
mod mock;
mod openai;
mod runtime;
mod sse;

pub use anthropic::Anthropic;
pub use mock::MockModel;
pub use openai::OpenAiCompatible;
pub use runtime::runtime;

use futures::stream::BoxStream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }
}

/// A stream of text deltas for one assistant reply.
pub type ChatStream = BoxStream<'static, anyhow::Result<String>>;

/// A model that turns a conversation into a streamed reply.
///
/// The returned stream can be polled from any executor, including a UI
/// thread: providers do their I/O on [`runtime`] and forward deltas through a
/// channel. Dropping the stream cancels the request.
pub trait ChatModel: Send + Sync + 'static {
    fn name(&self) -> String;

    fn stream(&self, messages: Vec<ChatMessage>) -> ChatStream;
}
