//! Orba Data: what an app keeps on its own machine. Settings and chat
//! history as JSON files, credentials in the system keychain, and, with the
//! `sqlite` feature, a SQLite database with versioned migrations, documents
//! that sync and a vector store. No UI dependencies.

mod chat;
#[cfg(feature = "sqlite")]
mod database;
mod json_file;
mod paths;
mod secrets;
mod settings;
#[cfg(feature = "sqlite")]
mod sync;
#[cfg(feature = "sqlite")]
mod vector;

pub use chat::{ChatStore, Conversation, StoredMessage, TokenCounts};
#[cfg(feature = "sqlite")]
pub use database::{Database, Migration};
pub use paths::app_data_dir;
#[cfg(feature = "sqlite")]
pub use rusqlite;
pub use secrets::{Keychain, MemorySecrets, RecordSecrets, SecretStore};
pub use settings::Settings;
#[cfg(feature = "sqlite")]
pub use sync::{Change, SyncStore};
#[cfg(feature = "sqlite")]
pub use vector::{Hit, VectorStore};
