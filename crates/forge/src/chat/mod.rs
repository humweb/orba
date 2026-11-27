//! Chat: a ready-made chat shell over the [`forge_ai`] model interface.

mod shell;

pub use forge_ai::{ChatMessage, ChatModel, MockModel, Role};
pub use shell::{ChatHistory, ChatShell};
