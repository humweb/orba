//! Forge Data: a local SQLite database with versioned migrations, plus a
//! ready-made store for chat history. No UI dependencies.

mod chat;
mod database;
mod vector;

pub use chat::{ChatStore, Conversation, StoredMessage, TokenCounts};
pub use database::{Database, Migration, app_data_dir};
pub use rusqlite;
pub use vector::{Hit, VectorStore};
