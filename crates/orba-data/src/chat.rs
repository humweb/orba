use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::json_file::{JsonFile, write_atomically};
#[cfg(feature = "sqlite")]
use crate::{Database, Migration};

#[cfg(feature = "sqlite")]
const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE orba_conversations (
              id INTEGER PRIMARY KEY,
              title TEXT NOT NULL,
              created_at INTEGER NOT NULL DEFAULT (unixepoch()),
              updated_at INTEGER NOT NULL DEFAULT (unixepoch())
          );
          CREATE TABLE orba_messages (
              id INTEGER PRIMARY KEY,
              conversation_id INTEGER NOT NULL REFERENCES orba_conversations(id) ON DELETE CASCADE,
              role TEXT NOT NULL,
              content TEXT NOT NULL,
              created_at INTEGER NOT NULL DEFAULT (unixepoch())
          );
          CREATE INDEX orba_messages_by_conversation ON orba_messages (conversation_id, id);",
}, Migration {
    version: 2,
    // The whole message as the app serialized it, for content that plain
    // text cannot hold, such as tool calls. Absent on rows saved before this.
    sql: "ALTER TABLE orba_messages ADD COLUMN parts TEXT",
}, Migration {
    version: 3,
    // A random name for the conversation that is safe to send to a server:
    // unlike `id`, two installs of an app never produce the same one.
    sql: "ALTER TABLE orba_conversations ADD COLUMN key TEXT;
          UPDATE orba_conversations SET key = lower(hex(randomblob(16)));",
}, Migration {
    version: 4,
    // What the conversation has cost so far, so it can be shown without
    // asking a server.
    sql: "ALTER TABLE orba_conversations ADD COLUMN input_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE orba_conversations ADD COLUMN output_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE orba_conversations ADD COLUMN cache_read_tokens INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE orba_conversations ADD COLUMN cache_write_tokens INTEGER NOT NULL DEFAULT 0;",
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

/// Conversations and their messages: kept as JSON files in a folder
/// ([`ChatStore::open`]) or, with the `sqlite` feature, in a [`Database`]
/// ([`ChatStore::new`]).
#[derive(Clone)]
pub struct ChatStore {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    #[cfg(feature = "sqlite")]
    Sqlite(SqliteChats),
    Files(Arc<Mutex<FileChats>>),
}

/// Runs the same call on whichever backend the store has.
macro_rules! each {
    ($self:ident, $chats:ident => $call:expr) => {
        match &$self.backend {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite($chats) => $call,
            Backend::Files(files) => {
                let $chats = &mut *files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                $call
            }
        }
    };
}

impl ChatStore {
    /// History kept as JSON files in `folder`: an index of conversations and
    /// a file of messages for each.
    pub fn open(folder: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let folder = folder.into();
        let index = JsonFile::open(folder.join("index.json")).context("could not read chat history")?;
        Ok(Self { backend: Backend::Files(Arc::new(Mutex::new(FileChats { folder: Some(folder), index, messages: HashMap::new() }))) })
    }

    /// History kept only while the app runs: for tests.
    pub fn in_memory() -> Self {
        Self { backend: Backend::Files(Arc::new(Mutex::new(FileChats { folder: None, index: JsonFile::in_memory(), messages: HashMap::new() }))) }
    }

    /// History kept in `db`, creating or upgrading the chat tables as needed.
    #[cfg(feature = "sqlite")]
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("orba.chat", MIGRATIONS).context("could not set up chat history")?;
        Ok(Self { backend: Backend::Sqlite(SqliteChats { db }) })
    }

    pub fn create_conversation(&self, title: &str) -> anyhow::Result<Conversation> {
        each!(self, chats => chats.create_conversation(title))
    }

    /// The conversation's random, globally unique name. Use this, not its
    /// local `id`, when telling a server which chat a request belongs to.
    pub fn conversation_key(&self, conversation: i64) -> anyhow::Result<String> {
        each!(self, chats => chats.conversation_key(conversation))
    }

    /// Changes a conversation's title.
    pub fn rename_conversation(&self, conversation: i64, title: &str) -> anyhow::Result<()> {
        each!(self, chats => chats.rename_conversation(conversation, title))
    }

    /// Adds to the running total of what a conversation has used.
    pub fn add_usage(&self, conversation: i64, used: TokenCounts) -> anyhow::Result<()> {
        each!(self, chats => chats.add_usage(conversation, used))
    }

    /// What a conversation has used so far.
    pub fn usage(&self, conversation: i64) -> anyhow::Result<TokenCounts> {
        each!(self, chats => chats.usage(conversation))
    }

    /// All conversations, most recently used first.
    pub fn conversations(&self) -> anyhow::Result<Vec<Conversation>> {
        each!(self, chats => chats.conversations())
    }

    /// Deletes a conversation and all of its messages.
    pub fn delete_conversation(&self, conversation: i64) -> anyhow::Result<()> {
        each!(self, chats => chats.delete_conversation(conversation))
    }

    /// Adds a plain-text message and marks the conversation as just used.
    pub fn append(&self, conversation: i64, role: &str, content: &str) -> anyhow::Result<i64> {
        self.append_message(conversation, role, content, None)
    }

    /// Adds a message along with its full serialized form. `content` stays
    /// the plain text, so the message is still readable without `parts`.
    pub fn append_message(&self, conversation: i64, role: &str, content: &str, parts: Option<&str>) -> anyhow::Result<i64> {
        each!(self, chats => chats.append_message(conversation, role, content, parts))
    }

    /// The messages of a conversation, oldest first.
    pub fn messages(&self, conversation: i64) -> anyhow::Result<Vec<StoredMessage>> {
        each!(self, chats => chats.messages(conversation))
    }
}

/// The index of conversations, kept in `index.json`.
#[derive(Default, Serialize, Deserialize)]
struct Index {
    next_conversation: i64,
    next_message: i64,
    /// Counts up on every use, to order conversations by when last used.
    clock: u64,
    conversations: Vec<Record>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    id: i64,
    key: String,
    title: String,
    used: u64,
    #[serde(default)]
    usage: [u64; 4],
}

#[derive(Clone, Serialize, Deserialize)]
struct FileMessage {
    id: i64,
    role: String,
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parts: Option<String>,
}

/// Chat history as JSON files: `index.json`, and `<id>.json` holding each
/// conversation's messages, read when first needed.
struct FileChats {
    folder: Option<PathBuf>,
    index: JsonFile<Index>,
    messages: HashMap<i64, Vec<FileMessage>>,
}

impl FileChats {
    fn record(&self, conversation: i64) -> anyhow::Result<&Record> {
        self.index.value().conversations.iter().find(|record| record.id == conversation).with_context(|| format!("there is no conversation {conversation}"))
    }

    fn messages_file(&self, conversation: i64) -> Option<PathBuf> {
        self.folder.as_ref().map(|folder| folder.join(format!("{conversation}.json")))
    }

    fn loaded(&mut self, conversation: i64) -> anyhow::Result<&mut Vec<FileMessage>> {
        if !self.messages.contains_key(&conversation) {
            let stored = match self.messages_file(conversation).map(std::fs::read) {
                Some(Ok(bytes)) => serde_json::from_slice(&bytes).with_context(|| format!("the messages of conversation {conversation} could not be read"))?,
                _ => Vec::new(),
            };
            self.messages.insert(conversation, stored);
        }
        Ok(self.messages.get_mut(&conversation).expect("just loaded"))
    }

    fn create_conversation(&mut self, title: &str) -> anyhow::Result<Conversation> {
        let mut id = 0;
        self.index.change(|index| {
            index.next_conversation += 1;
            index.clock += 1;
            id = index.next_conversation;
            index.conversations.push(Record { id, key: random_key(), title: title.to_owned(), used: index.clock, usage: [0; 4] });
        })?;
        Ok(Conversation { id, title: title.to_owned() })
    }

    fn conversation_key(&mut self, conversation: i64) -> anyhow::Result<String> {
        Ok(self.record(conversation)?.key.clone())
    }

    fn rename_conversation(&mut self, conversation: i64, title: &str) -> anyhow::Result<()> {
        self.record(conversation)?;
        self.index.change(|index| {
            if let Some(record) = index.conversations.iter_mut().find(|record| record.id == conversation) {
                record.title = title.to_owned();
            }
        })
    }

    fn add_usage(&mut self, conversation: i64, used: TokenCounts) -> anyhow::Result<()> {
        self.index.change(|index| {
            if let Some(record) = index.conversations.iter_mut().find(|record| record.id == conversation) {
                for (total, more) in record.usage.iter_mut().zip([used.input, used.output, used.cache_read, used.cache_write]) {
                    *total = total.saturating_add(more);
                }
            }
        })
    }

    fn usage(&mut self, conversation: i64) -> anyhow::Result<TokenCounts> {
        let [input, output, cache_read, cache_write] = self.record(conversation)?.usage;
        Ok(TokenCounts { input, output, cache_read, cache_write })
    }

    fn conversations(&mut self) -> anyhow::Result<Vec<Conversation>> {
        let mut records = self.index.value().conversations.clone();
        records.sort_by(|a, b| (b.used, b.id).cmp(&(a.used, a.id)));
        Ok(records.into_iter().map(|record| Conversation { id: record.id, title: record.title }).collect())
    }

    fn delete_conversation(&mut self, conversation: i64) -> anyhow::Result<()> {
        self.index.change(|index| index.conversations.retain(|record| record.id != conversation))?;
        self.messages.remove(&conversation);
        if let Some(file) = self.messages_file(conversation) {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error).with_context(|| format!("could not remove {}", file.display())),
                _ => {}
            }
        }
        Ok(())
    }

    fn append_message(&mut self, conversation: i64, role: &str, content: &str, parts: Option<&str>) -> anyhow::Result<i64> {
        self.record(conversation)?;
        let id = self.index.value().next_message + 1;
        let file = self.messages_file(conversation);
        let messages = self.loaded(conversation)?;
        messages.push(FileMessage { id, role: role.to_owned(), content: content.to_owned(), parts: parts.map(str::to_owned) });
        if let Some(file) = file
            && let Err(error) = write_atomically(&file, &serde_json::to_vec(messages)?)
        {
            messages.pop();
            return Err(error);
        }
        self.index.change(|index| {
            index.next_message = id;
            index.clock += 1;
            let clock = index.clock;
            if let Some(record) = index.conversations.iter_mut().find(|record| record.id == conversation) {
                record.used = clock;
            }
        })?;
        Ok(id)
    }

    fn messages(&mut self, conversation: i64) -> anyhow::Result<Vec<StoredMessage>> {
        if self.record(conversation).is_err() {
            return Ok(Vec::new());
        }
        Ok(self.loaded(conversation)?.iter().map(|message| StoredMessage { id: message.id, role: message.role.clone(), content: message.content.clone(), parts: message.parts.clone() }).collect())
    }
}

/// 32 hex characters no other conversation, here or on another computer,
/// will have: the standard library's per-process random hashing keys,
/// mixed with the time.
fn random_key() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    let half = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|since| since.as_nanos()).unwrap_or_default());
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

/// Chat history in a SQLite database.
#[cfg(feature = "sqlite")]
#[derive(Clone)]
struct SqliteChats {
    db: Database,
}

#[cfg(feature = "sqlite")]
impl SqliteChats {
    pub fn create_conversation(&self, title: &str) -> anyhow::Result<Conversation> {
        self.db.with(|c| {
            c.execute("INSERT INTO orba_conversations (title, key) VALUES (?1, lower(hex(randomblob(16))))", [title])?;
            Ok(Conversation { id: c.last_insert_rowid(), title: title.to_owned() })
        })
    }

    /// The conversation's random, globally unique name. Use this, not its
    /// local `id`, when telling a server which chat a request belongs to.
    pub fn conversation_key(&self, conversation: i64) -> anyhow::Result<String> {
        self.db.with(|c| {
            Ok(c.query_row("SELECT key FROM orba_conversations WHERE id = ?1", [conversation], |row| row.get(0))?)
        })
    }

    /// Changes a conversation's title.
    pub fn rename_conversation(&self, conversation: i64, title: &str) -> anyhow::Result<()> {
        self.db.with(|c| {
            c.execute("UPDATE orba_conversations SET title = ?2 WHERE id = ?1", (conversation, title))?;
            Ok(())
        })
    }

    /// Adds to the running total of what a conversation has used.
    pub fn add_usage(&self, conversation: i64, used: TokenCounts) -> anyhow::Result<()> {
        let stored = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
        self.db.with(|c| {
            c.execute(
                "UPDATE orba_conversations SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3,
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
                 FROM orba_conversations WHERE id = ?1",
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
                // Seconds can tie; the latest message then decides.
                "SELECT c.id, c.title FROM orba_conversations c
                 ORDER BY c.updated_at DESC, COALESCE((SELECT MAX(m.id) FROM orba_messages m WHERE m.conversation_id = c.id), 0) DESC, c.id DESC",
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
            c.execute("DELETE FROM orba_conversations WHERE id = ?1", [conversation])?;
            Ok(())
        })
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
                "INSERT INTO orba_messages (conversation_id, role, content, parts) VALUES (?1, ?2, ?3, ?4)",
                (conversation, role, content, parts),
            )?;
            let id = transaction.last_insert_rowid();
            transaction.execute(
                "UPDATE orba_conversations SET updated_at = unixepoch() WHERE id = ?1",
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
                "SELECT id, role, content, parts FROM orba_messages WHERE conversation_id = ?1 ORDER BY id",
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

    type Opener = Box<dyn Fn() -> ChatStore>;

    /// The same history kept each way the crate can keep it, reopened from
    /// where it was written.
    fn each_kind(dir: &std::path::Path) -> Vec<(&'static str, Opener)> {
        let folder = dir.join("nested/chats");
        #[allow(unused_mut)]
        let mut kinds: Vec<(&'static str, Opener)> = vec![("json", Box::new(move || ChatStore::open(folder.clone()).unwrap()))];
        #[cfg(feature = "sqlite")]
        {
            let path = dir.join("nested/chat.db");
            kinds.push(("sqlite", Box::new(move || ChatStore::new(Database::open(&path).unwrap()).unwrap())));
        }
        kinds
    }

    #[test]
    fn history_survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let conversation = {
                let store = open();
                let conversation = store.create_conversation("Trip").unwrap();
                store.append(conversation.id, "user", "Where to?").unwrap();
                store.append_message(conversation.id, "assistant", "Lisbon \u{1F1F5}\u{1F1F9}", Some(r#"{"x":1}"#)).unwrap();
                conversation
            };
            let store = open();
            assert_eq!(store.conversations().unwrap(), [conversation.clone()], "{kind}");
            let messages = store.messages(conversation.id).unwrap();
            let pairs: Vec<(&str, &str, Option<&str>)> = messages.iter().map(|m| (m.role.as_str(), m.content.as_str(), m.parts.as_deref())).collect();
            assert_eq!(pairs, [("user", "Where to?", None), ("assistant", "Lisbon \u{1F1F5}\u{1F1F9}", Some(r#"{"x":1}"#))], "{kind}");
        }
    }

    #[test]
    fn conversations_are_separate_and_delete_takes_their_messages() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let store = open();
            let a = store.create_conversation("A").unwrap();
            let b = store.create_conversation("B").unwrap();
            store.append(a.id, "user", "in a").unwrap();
            store.append(b.id, "user", "in b").unwrap();
            store.delete_conversation(a.id).unwrap();
            let store = open();
            assert_eq!(store.conversations().unwrap(), [b.clone()], "{kind}");
            assert!(store.messages(a.id).unwrap().is_empty(), "{kind}");
            assert_eq!(store.messages(b.id).unwrap().len(), 1, "{kind}");
        }
        // The JSON store leaves no file behind for the deleted conversation.
        let files: Vec<String> = std::fs::read_dir(dir.path().join("nested/chats")).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(!files.contains(&"1.json".to_owned()), "{files:?}");
    }

    #[test]
    fn every_conversation_has_its_own_unguessable_key() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let store = open();
            let ids: Vec<i64> = (0..3).map(|at| store.create_conversation(&format!("c{at}")).unwrap().id).collect();
            let keys: Vec<String> = ids.iter().map(|id| store.conversation_key(*id).unwrap()).collect();
            for key in &keys {
                assert_eq!(key.len(), 32, "{kind} {key}");
                assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
            }
            assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2], "{kind} {keys:?}");
            assert_eq!(open().conversation_key(ids[2]).unwrap(), keys[2], "{kind}: stable");
            assert!(store.conversation_key(999).is_err());
        }
    }

    #[test]
    fn a_conversation_can_be_renamed_and_keeps_a_running_total_of_its_usage() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let store = open();
            let first = store.create_conversation("first").unwrap();
            assert_eq!(store.usage(first.id).unwrap(), TokenCounts::default());
            store.add_usage(first.id, TokenCounts { input: 10, output: 5, cache_read: 100, cache_write: 20 }).unwrap();
            store.add_usage(first.id, TokenCounts { input: 1, output: 2, cache_read: 3, cache_write: 4 }).unwrap();
            assert_eq!(open().usage(first.id).unwrap(), TokenCounts { input: 11, output: 7, cache_read: 103, cache_write: 24 }, "{kind}");

            store.rename_conversation(first.id, "Trip to Lisbon").unwrap();
            assert_eq!(store.conversations().unwrap()[0].title, "Trip to Lisbon");
            // Renaming is not using: it must not reorder the list.
            let other = store.create_conversation("newer").unwrap();
            store.append(other.id, "user", "hi").unwrap();
            store.rename_conversation(first.id, "Renamed again").unwrap();
            assert_eq!(store.conversations().unwrap()[0].id, other.id, "{kind}");
            // Using an older one brings it to the top.
            store.append(first.id, "user", "back again").unwrap();
            assert_eq!(open().conversations().unwrap()[0].id, first.id, "{kind}");
        }
    }

    #[test]
    fn in_memory_history_works_and_writes_nothing() {
        let store = ChatStore::in_memory();
        let conversation = store.create_conversation("Test").unwrap();
        store.append(conversation.id, "user", "hello").unwrap();
        assert_eq!(store.messages(conversation.id).unwrap().len(), 1);
    }

    #[cfg(feature = "sqlite")]
    mod sqlite {
        use super::super::*;

        #[test]
        fn a_database_from_before_parts_is_upgraded_in_place() {
            let db = Database::open_in_memory().unwrap();
            db.migrate("orba.chat", &MIGRATIONS[..1]).unwrap();
            db.with(|c| {
                c.execute("INSERT INTO orba_conversations (title) VALUES ('old')", [])?;
                c.execute("INSERT INTO orba_messages (conversation_id, role, content) VALUES (1, 'user', 'hello')", [])?;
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
        fn old_conversations_get_keys_and_start_with_no_usage() {
            let db = Database::open_in_memory().unwrap();
            db.migrate("orba.chat", &MIGRATIONS[..2]).unwrap();
            db.with(|c| Ok(c.execute("INSERT INTO orba_conversations (title) VALUES ('old one'), ('old two')", [])?)).unwrap();
            let store = ChatStore::new(db.clone()).unwrap();
            let (one, two) = (store.conversation_key(1).unwrap(), store.conversation_key(2).unwrap());
            assert!(one.len() == 32 && two.len() == 32 && one != two);
            assert_eq!(store.usage(1).unwrap(), TokenCounts::default());
            // A delete cascades rather than leaving orphaned rows behind.
            store.append(1, "user", "x").unwrap();
            store.delete_conversation(1).unwrap();
            let orphans: i64 = db.with(|c| Ok(c.query_row("SELECT count(*) FROM orba_messages", [], |r| r.get(0))?)).unwrap();
            assert_eq!(orphans, 0);
        }
    }
}
