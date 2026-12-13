//! Chat: a ready-made chat shell over the [`orba_ai`] model interface.

pub mod attach;
mod shell;

pub use orba_ai::{Attachment, ChatMessage, ChatModel, MockModel, Role};
pub use shell::{ChatHistory, ChatShell, transcript_markdown};
