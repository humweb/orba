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
}, Migration {
    version: 2,
    // The whole message as the app serialized it, for content that plain
    // text cannot hold, such as tool calls. Absent on rows saved before this.
    sql: "ALTER TABLE forge_messages ADD COLUMN parts TEXT",
}, Migration {
    version: 3,
    // A random name for the conversation that is safe to send to a server:
    // unlike `id`, two installs of an app never produce the same one.
    sql: "ALTER TABLE forge_conversations ADD COLUMN key TEXT;
          UPDATE forge_conversations SET key = lower(hex(randomblob(16)));",
}, Migration {
    version: 4,
    // What the conversation has cost so far, so it can be shown without
    // asking a server.
    sql: "ALTER TABLE forge_conversations ADD COLUMN input_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE forge_conversations ADD COLUMN output_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE forge_conversations ADD COLUMN cache_read_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE forge_conversations ADD COLUMN cache_write_tokens INTEGER NOT NULL DEFAULT 0;",
}];

/// Model tokens a conversation has used, by how they are billed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenCounts {
    /// Prompt tokens at the normal rate.
    pub input: u64,
    pub output: u64,
    /// Prompt tokens served from the provider's cache.
    pub cache_read: u64,
    /// Prompt tokens written to the provider's cache.
    pub cache_write: u64,
}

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
    /// The message's plain text.
    pub content: String,
    /// The full message in the app's own serialized form, if it saved one.
    pub parts: Option<String>,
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
            c.execute("INSERT INTO forge_conversations (title, key) VALUES (?1, lower(hex(randomblob(16))))", [title])?;
            Ok(Conversation { id: c.last_insert_rowid(), title: title.to_owned() })
        })
    }

    /// The conversation's random, globally unique name. Use this, not its
    /// local `id`, when telling a server which chat a request belongs to.
    pub fn conversation_key(&self, conversation: i64) -> anyhow::Result<String> {
        self.db.with(|c| {
            Ok(c.query_row("SELECT key FROM forge_conversations WHERE id = ?1", [conversation], |row| row.get(0))?)
        })
    }

    /// Changes a conversation's title.
    pub fn rename_conversation(&self, conversation: i64, title: &str) -> anyhow::Result<()> {
        self.db.with(|c| {
            c.execute("UPDATE forge_conversations SET title = ?2 WHERE id = ?1", (conversation, title))?;
            Ok(())
        })
    }

    /// Adds to the running total of what a conversation has used.
    pub fn add_usage(&self, conversation: i64, used: TokenCounts) -> anyhow::Result<()> {
        let stored = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
        self.db.with(|c| {
            c.execute(
                "UPDATE forge_conversations SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3,
                     cache_read_tokens = cache_read_tokens + ?4, cache_write_tokens = cache_write_tokens + ?5
                 WHERE id = ?1",
                (conversation, stored(used.input), stored(used.output), stored(used.cache_read), stored(used.cache_write)),
            )?;
            Ok(())
        })
    }

    /// What a conversation has used so far.
    pub fn usage(&self, conversation: i64) -> anyhow::Result<TokenCounts> {
        self.db.with(|c| {
            Ok(c.query_row(
                "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens
                 FROM forge_conversations WHERE id = ?1",
                [conversation],
                |row| {
                    let count = |index: usize| row.get::<_, i64>(index).map(|count| count.max(0) as u64);
                    Ok(TokenCounts { input: count(0)?, output: count(1)?, cache_read: count(2)?, cache_write: count(3)? })
                },
            )?)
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

    /// Adds a plain-text message and marks the conversation as just used.
    pub fn append(&self, conversation: i64, role: &str, content: &str) -> anyhow::Result<i64> {
        self.append_message(conversation, role, content, None)
    }

    /// Adds a message along with its full serialized form. `content` stays
    /// the plain text, so the message is still readable without `parts`.
    pub fn append_message(
        &self,
        conversation: i64,
        role: &str,
        content: &str,
        parts: Option<&str>,
    ) -> anyhow::Result<i64> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            transaction.execute(
                "INSERT INTO forge_messages (conversation_id, role, content, parts) VALUES (?1, ?2, ?3, ?4)",
                (conversation, role, content, parts),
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
                "SELECT id, role, content, parts FROM forge_messages WHERE conversation_id = ?1 ORDER BY id",
            )?;
            let rows = statement
                .query_map([conversation], |row| {
                    Ok(StoredMessage { id: row.get(0)?, role: row.get(1)?, content: row.get(2)?, parts: row.get(3)? })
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
    fn a_database_from_before_parts_is_upgraded_in_place() {
        let db = Database::open_in_memory().unwrap();
        db.migrate("forge.chat", &MIGRATIONS[..1]).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO forge_conversations (title) VALUES ('old')", [])?;
            c.execute("INSERT INTO forge_messages (conversation_id, role, content) VALUES (1, 'user', 'hello')", [])?;
            Ok(())
        })
        .unwrap();

        let store = ChatStore::new(db).unwrap();
        store.append_message(1, "assistant", "hi", Some(r#"{"x":1}"#)).unwrap();

        let messages = store.messages(1).unwrap();
        assert_eq!((messages[0].content.as_str(), messages[0].parts.as_deref()), ("hello", None));
        assert_eq!((messages[1].content.as_str(), messages[1].parts.as_deref()), ("hi", Some(r#"{"x":1}"#)));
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

    #[test]
    fn every_conversation_has_its_own_unguessable_key_including_old_ones() {
        let db = Database::open_in_memory().unwrap();
        db.migrate("forge.chat", &MIGRATIONS[..2]).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO forge_conversations (title) VALUES ('old one'), ('old two')", [])?;
            Ok(())
        })
        .unwrap();

        let store = ChatStore::new(db).unwrap();
        let new = store.create_conversation("new").unwrap();
        let keys: Vec<String> = [1, 2, new.id].iter().map(|id| store.conversation_key(*id).unwrap()).collect();

        for key in &keys {
            assert_eq!(key.len(), 32, "{key}");
            assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2], "{keys:?}");
        // Stable: asking again gives the same key.
        assert_eq!(store.conversation_key(new.id).unwrap(), keys[2]);
        assert!(store.conversation_key(999).is_err());
    }

    #[test]
    fn a_conversation_can_be_renamed_and_keeps_a_running_total_of_its_usage() {
        let db = Database::open_in_memory().unwrap();
        // A conversation from before usage was kept starts at zero.
        db.migrate("forge.chat", &MIGRATIONS[..3]).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO forge_conversations (title, key) VALUES ('old', 'k')", [])?;
            Ok(())
        })
        .unwrap();
        let store = ChatStore::new(db).unwrap();
        assert_eq!(store.usage(1).unwrap(), TokenCounts::default());

        store.add_usage(1, TokenCounts { input: 10, output: 5, cache_read: 100, cache_write: 20 }).unwrap();
        store.add_usage(1, TokenCounts { input: 1, output: 2, cache_read: 3, cache_write: 4 }).unwrap();
        assert_eq!(store.usage(1).unwrap(), TokenCounts { input: 11, output: 7, cache_read: 103, cache_write: 24 });

        store.rename_conversation(1, "Trip to Lisbon").unwrap();
        assert_eq!(store.conversations().unwrap()[0].title, "Trip to Lisbon");
        // Renaming is not using: it must not reorder the list.
        let other = store.create_conversation("newer").unwrap();
        store.append(other.id, "user", "hi").unwrap();
        store.rename_conversation(1, "Renamed again").unwrap();
        assert_eq!(store.conversations().unwrap()[0].id, other.id);
    }
}
