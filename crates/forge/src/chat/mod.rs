//! Chat: a ready-made chat shell over the [`forge_ai`] model interface.

pub mod attach;
mod shell;

pub use forge_ai::{Attachment, ChatMessage, ChatModel, MockModel, Role};
pub use shell::{ChatHistory, ChatShell};
