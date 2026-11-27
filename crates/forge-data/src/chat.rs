use anyhow::Context as _;

use crate::{Database, Migration};

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_conversations (
              id INTEGER PRIMARY KEY,
              title TEXT NOT NULL,
              created_at INTEGER NOT NULL DEFAULT (unixepoch()),
              updated_at INTEGER NOT NULL DEFAULT (unixepoch())
          );
          CREATE TABLE forge_messages (
              id INTEGER PRIMARY KEY,
              conversation_id INTEGER NOT NULL REFERENCES forge_conversations(id) ON DELETE CASCADE,
              role TEXT NOT NULL,
              content TEXT NOT NULL,
              created_at INTEGER NOT NULL DEFAULT (unixepoch())
          );
          CREATE INDEX forge_messages_by_conversation ON forge_messages (conversation_id, id);",
}];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: i64,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredMessage {
    pub id: i64,
    /// `"user"` or `"assistant"`.
    pub role: String,
    pub content: String,
}

/// Conversations and their messages, stored in a [`Database`].
#[derive(Clone)]
pub struct ChatStore {
    db: Database,
}

impl ChatStore {
    /// Wraps `db`, creating or upgrading the chat tables as needed.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.chat", MIGRATIONS).context("could not set up chat history")?;
        Ok(Self { db })
    }

    pub fn create_conversation(&self, title: &str) -> anyhow::Result<Conversation> {
        self.db.with(|c| {
            c.execute("INSERT INTO forge_conversations (title) VALUES (?1)", [title])?;
            Ok(Conversation { id: c.last_insert_rowid(), title: title.to_owned() })
        })
    }

    /// All conversations, most recently used first.
    pub fn conversations(&self) -> anyhow::Result<Vec<Conversation>> {
        self.db.with(|c| {
            let mut statement = c.prepare(
                "SELECT id, title FROM forge_conversations ORDER BY updated_at DESC, id DESC",
            )?;
            let rows = statement
                .query_map([], |row| Ok(Conversation { id: row.get(0)?, title: row.get(1)? }))?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    /// Deletes a conversation and all of its messages.
    pub fn delete_conversation(&self, conversation: i64) -> anyhow::Result<()> {
        self.db.with(|c| {
            c.execute("DELETE FROM forge_conversations WHERE id = ?1", [conversation])?;
            Ok(())
        })
    }

    /// Adds a message and marks the conversation as just used.
    pub fn append(&self, conversation: i64, role: &str, content: &str) -> anyhow::Result<i64> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            transaction.execute(
                "INSERT INTO forge_messages (conversation_id, role, content) VALUES (?1, ?2, ?3)",
                (conversation, role, content),
            )?;
            let id = transaction.last_insert_rowid();
            transaction.execute(
                "UPDATE forge_conversations SET updated_at = unixepoch() WHERE id = ?1",
                [conversation],
            )?;
            transaction.commit()?;
            Ok(id)
        })
    }

    /// The messages of a conversation, oldest first.
    pub fn messages(&self, conversation: i64) -> anyhow::Result<Vec<StoredMessage>> {
        self.db.with(|c| {
            let mut statement = c.prepare(
                "SELECT id, role, content FROM forge_messages WHERE conversation_id = ?1 ORDER BY id",
            )?;
            let rows = statement
                .query_map([conversation], |row| {
                    Ok(StoredMessage { id: row.get(0)?, role: row.get(1)?, content: row.get(2)? })
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_survives_reopening_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/chat.db");
        let conversation = {
            let store = ChatStore::new(Database::open(&path).unwrap()).unwrap();
            let conversation = store.create_conversation("Trip").unwrap();
            store.append(conversation.id, "user", "Where to?").unwrap();
            store.append(conversation.id, "assistant", "Lisbon \u{1F1F5}\u{1F1F9}").unwrap();
            conversation
        };

        let store = ChatStore::new(Database::open(&path).unwrap()).unwrap();
        assert_eq!(store.conversations().unwrap(), [conversation.clone()]);
        let messages = store.messages(conversation.id).unwrap();
        let pairs: Vec<(&str, &str)> = messages.iter().map(|m| (m.role.as_str(), m.content.as_str())).collect();
        assert_eq!(pairs, [("user", "Where to?"), ("assistant", "Lisbon \u{1F1F5}\u{1F1F9}")]);
    }

    #[test]
    fn conversations_are_separate_and_delete_takes_their_messages() {
        let store = ChatStore::new(Database::open_in_memory().unwrap()).unwrap();
        let a = store.create_conversation("A").unwrap();
        let b = store.create_conversation("B").unwrap();
        store.append(a.id, "user", "in a").unwrap();
        store.append(b.id, "user", "in b").unwrap();

        store.delete_conversation(a.id).unwrap();

        assert_eq!(store.conversations().unwrap(), [b.clone()]);
        assert!(store.messages(a.id).unwrap().is_empty());
        assert_eq!(store.messages(b.id).unwrap().len(), 1);
        // The delete cascaded rather than leaving orphaned rows behind.
        let orphans: i64 = store.db.with(|c| Ok(c.query_row("SELECT count(*) FROM forge_messages", [], |r| r.get(0))?)).unwrap();
        assert_eq!(orphans, 1);
    }
}
