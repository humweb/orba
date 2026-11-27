//! Forge Data: a local SQLite database with versioned migrations, plus a
//! ready-made store for chat history. No UI dependencies.

mod chat;
mod database;
mod secrets;
mod settings;
mod sync;
mod vector;

pub use chat::{ChatStore, Conversation, StoredMessage, TokenCounts};
pub use database::{Database, Migration, app_data_dir};
pub use rusqlite;
pub use secrets::{Keychain, MemorySecrets, SecretStore};
pub use settings::Settings;
pub use sync::{Change, SyncStore};
pub use vector::{Hit, VectorStore};
