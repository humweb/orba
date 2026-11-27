use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use rusqlite::{OptionalExtension as _, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Database, Migration};

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_docs (
              collection TEXT NOT NULL,
              id TEXT NOT NULL,
              data TEXT,
              version TEXT NOT NULL,
              dirty INTEGER NOT NULL,
              PRIMARY KEY (collection, id)
          ) WITHOUT ROWID;
          CREATE INDEX forge_docs_dirty ON forge_docs (dirty) WHERE dirty = 1;
          CREATE TABLE forge_sync_state (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
}];

/// One document as it stood after an edit, the unit two copies of an app
/// exchange to catch up with each other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub collection: String,
    pub id: String,
    /// The document, or `None` if the edit deleted it.
    pub data: Option<Value>,
    /// When and where the edit was made. Of two edits to one document, the
    /// one whose version sorts later wins everywhere.
    pub version: String,
}

/// Documents that live on this machine and can be reconciled with other
/// copies later. Reads and writes never wait on a network: the app works
/// the same offline, and edits made offline are kept until they can be
/// sent.
///
/// When the same document is edited in two places before they sync, the
/// later edit wins as a whole and the earlier one is dropped. "Later" is by
/// each machine's own clock, so a machine whose clock is wrong can win or
/// lose unfairly. Documents are not merged field by field.
#[derive(Clone)]
pub struct SyncStore {
    db: Database,
}

fn now_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// The clock reading inside a version.
fn millis_of(version: &str) -> u64 {
    version.split('-').next().and_then(|millis| millis.parse().ok()).unwrap_or(0)
}

fn state(c: &rusqlite::Connection, key: &str) -> anyhow::Result<Option<String>> {
    Ok(c.query_row("SELECT value FROM forge_sync_state WHERE key = ?1", [key], |row| row.get(0)).optional()?)
}

fn set_state(c: &rusqlite::Connection, key: &str, value: &str) -> anyhow::Result<()> {
    c.execute(
        "INSERT INTO forge_sync_state (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        (key, value),
    )?;
    Ok(())
}

impl SyncStore {
    /// Wraps `db`, creating the document tables if needed and giving this
    /// copy of the app a name of its own.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.sync", MIGRATIONS).context("could not set up synced documents")?;
        db.with(|c| {
            if state(c, "device")?.is_none() {
                let device: String = c.query_row("SELECT lower(hex(randomblob(8)))", [], |row| row.get(0))?;
                set_state(c, "device", &device)?;
            }
            Ok(())
        })?;
        Ok(Self { db })
    }

    /// This copy's name, part of every version it writes.
    pub fn device(&self) -> anyhow::Result<String> {
        self.db.with(|c| Ok(state(c, "device")?.unwrap_or_default()))
    }

    /// A version later than every one this copy has written or seen. The
    /// clock never runs backwards here even if the machine's does.
    fn next_version(c: &rusqlite::Connection) -> anyhow::Result<String> {
        let device = state(c, "device")?.unwrap_or_default();
        let last = state(c, "clock")?.unwrap_or_default();
        let (last_millis, last_count) = match last.split_once('-') {
            Some((millis, count)) => (millis.parse::<u64>().unwrap_or(0), count.parse::<u64>().unwrap_or(0)),
            None => (0, 0),
        };
        let now = now_millis();
        let (millis, count) = if now > last_millis { (now, 0) } else { (last_millis, last_count + 1) };
        set_state(c, "clock", &format!("{millis}-{count}"))?;
        // Fixed widths, so versions compare correctly as text.
        Ok(format!("{millis:015}-{count:08}-{device}"))
    }

    fn write(&self, collection: &str, id: &str, data: Option<String>) -> anyhow::Result<()> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            let version = Self::next_version(&transaction)?;
            transaction.execute(
                "INSERT INTO forge_docs (collection, id, data, version, dirty) VALUES (?1, ?2, ?3, ?4, 1)
                 ON CONFLICT (collection, id) DO UPDATE SET data = excluded.data, version = excluded.version, dirty = 1",
                params![collection, id, data, version],
            )?;
            transaction.commit()?;
            Ok(())
        })
    }

    /// Saves a document, replacing any with the same id.
    pub fn put<T: Serialize>(&self, collection: &str, id: &str, document: &T) -> anyhow::Result<()> {
        self.write(collection, id, Some(serde_json::to_string(document)?))
    }

    /// Deletes a document. The deletion is itself synced, so the document
    /// disappears from other copies too.
    pub fn delete(&self, collection: &str, id: &str) -> anyhow::Result<()> {
        self.write(collection, id, None)
    }

    pub fn get<T: DeserializeOwned>(&self, collection: &str, id: &str) -> anyhow::Result<Option<T>> {
        let data: Option<Option<String>> = self.db.with(|c| {
            Ok(c.query_row("SELECT data FROM forge_docs WHERE collection = ?1 AND id = ?2", (collection, id), |row| row.get(0)).optional()?)
        })?;
        match data.flatten() {
            Some(json) => serde_json::from_str(&json).map(Some).with_context(|| format!("the document {collection}/{id} could not be read")),
            None => Ok(None),
        }
    }

    /// Every document in a collection with its id, ordered by id.
    pub fn list<T: DeserializeOwned>(&self, collection: &str) -> anyhow::Result<Vec<(String, T)>> {
        let rows: Vec<(String, String)> = self.db.with(|c| {
            let mut statement = c.prepare("SELECT id, data FROM forge_docs WHERE collection = ?1 AND data IS NOT NULL ORDER BY id")?;
            let rows = statement.query_map([collection], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
            Ok(rows)
        })?;
        rows.into_iter()
            .map(|(id, json)| {
                let document = serde_json::from_str(&json).with_context(|| format!("the document {collection}/{id} could not be read"))?;
                Ok((id, document))
            })
            .collect()
    }

    /// Edits made here that no other copy has been sent yet.
    pub fn pending(&self) -> anyhow::Result<Vec<Change>> {
        self.db.with(|c| {
            let mut statement = c.prepare("SELECT collection, id, data, version FROM forge_docs WHERE dirty = 1 ORDER BY version")?;
            let rows = statement
                .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .map(|(collection, id, data, version)| Change {
                    collection,
                    id,
                    data: data.and_then(|json| serde_json::from_str(&json).ok()),
                    version,
                })
                .collect())
        })
    }

    /// Records that these edits have been sent. An edit changed again since
    /// stays pending, so nothing made while a sync was under way is lost.
    pub fn mark_sent(&self, sent: &[Change]) -> anyhow::Result<()> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            for change in sent {
                transaction.execute(
                    "UPDATE forge_docs SET dirty = 0 WHERE collection = ?1 AND id = ?2 AND version = ?3",
                    (&change.collection, &change.id, &change.version),
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
    }

    /// Takes in edits made elsewhere. Each one replaces the local document
    /// only if it is later than what is here. Returns how many did.
    pub fn apply(&self, changes: &[Change]) -> anyhow::Result<usize> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            let mut applied = 0;
            let mut latest = 0;
            for change in changes {
                latest = latest.max(millis_of(&change.version));
                let data = change.data.as_ref().map(Value::to_string);
                applied += transaction.execute(
                    "INSERT INTO forge_docs (collection, id, data, version, dirty) VALUES (?1, ?2, ?3, ?4, 0)
                     ON CONFLICT (collection, id) DO UPDATE SET data = excluded.data, version = excluded.version, dirty = 0
                     WHERE excluded.version > forge_docs.version",
                    params![change.collection, change.id, data, change.version],
                )?;
            }
            // An edit made here after seeing these must sort after them,
            // even if another machine's clock is ahead of this one's.
            let clock = state(&transaction, "clock")?.unwrap_or_default();
            if latest > millis_of(&clock) {
                set_state(&transaction, "clock", &format!("{latest}-0"))?;
            }
            transaction.commit()?;
            Ok(applied)
        })
    }

    /// Drops the markers left by documents deleted more than `older_than`
    /// ago, once the deletion has been sent. Returns how many were dropped.
    ///
    /// A marker is what tells another copy that a document is gone. Use a
    /// period longer than any copy of the app is likely to stay offline:
    /// a copy that syncs after the marker is dropped keeps the document.
    pub fn forget_deletions(&self, older_than: std::time::Duration) -> anyhow::Result<usize> {
        let cutoff = format!("{:015}", now_millis().saturating_sub(older_than.as_millis() as u64));
        self.db.with(|c| Ok(c.execute("DELETE FROM forge_docs WHERE data IS NULL AND dirty = 0 AND version < ?1", [cutoff])?))
    }

    /// How far through the server's history this copy has read.
    pub fn cursor(&self) -> anyhow::Result<u64> {
        self.db.with(|c| Ok(state(c, "cursor")?.and_then(|cursor| cursor.parse().ok()).unwrap_or(0)))
    }

    pub fn set_cursor(&self, cursor: u64) -> anyhow::Result<()> {
        self.db.with(|c| set_state(c, "cursor", &cursor.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn store() -> SyncStore {
        SyncStore::new(Database::open_in_memory().unwrap()).unwrap()
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Note {
        title: String,
        done: bool,
    }

    fn note(title: &str) -> Note {
        Note { title: title.into(), done: false }
    }

    #[test]
    fn documents_can_be_saved_read_listed_and_deleted_with_no_network() {
        let store = store();
        store.put("notes", "b", &note("second")).unwrap();
        store.put("notes", "a", &note("first")).unwrap();
        store.put("tasks", "a", &json!({"other": true})).unwrap();
        store.put("notes", "a", &note("first, edited")).unwrap();

        assert_eq!(store.get::<Note>("notes", "a").unwrap(), Some(note("first, edited")));
        assert_eq!(store.get::<Note>("notes", "missing").unwrap(), None);
        let listed: Vec<(String, Note)> = store.list("notes").unwrap();
        assert_eq!(listed, [("a".to_owned(), note("first, edited")), ("b".to_owned(), note("second"))]);

        store.delete("notes", "a").unwrap();
        assert_eq!(store.get::<Note>("notes", "a").unwrap(), None);
        assert_eq!(store.list::<Note>("notes").unwrap().len(), 1);
    }

    #[test]
    fn every_local_edit_is_pending_until_sent_and_versions_only_go_up() {
        let store = store();
        store.put("notes", "a", &note("one")).unwrap();
        store.put("notes", "b", &note("two")).unwrap();
        store.delete("notes", "a").unwrap();

        let pending = store.pending().unwrap();
        // One entry per document, as it now stands, oldest edit first.
        assert_eq!(pending.iter().map(|change| change.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(pending[1].data, None);
        assert!(pending[0].version < pending[1].version);
        assert!(pending[1].version.ends_with(&store.device().unwrap()));

        // An edit made while those were on their way stays pending.
        store.put("notes", "b", &note("two, edited mid-sync")).unwrap();
        store.mark_sent(&pending).unwrap();
        let left = store.pending().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].data, Some(json!({"title": "two, edited mid-sync", "done": false})));
        store.mark_sent(&left).unwrap();
        assert!(store.pending().unwrap().is_empty());
    }

    #[test]
    fn an_edit_from_elsewhere_wins_only_if_it_is_later() {
        let store = store();
        store.put("notes", "a", &note("mine")).unwrap();
        let mine = store.pending().unwrap().remove(0);
        let change = |version: &str, title: &str| Change {
            collection: "notes".into(),
            id: "a".into(),
            data: Some(json!({"title": title, "done": false})),
            version: version.into(),
        };

        // Older than mine: ignored, and mine is still waiting to be sent.
        assert_eq!(store.apply(&[change("000000000000001-00000000-other", "older")]).unwrap(), 0);
        assert_eq!(store.get::<Note>("notes", "a").unwrap(), Some(note("mine")));
        assert_eq!(store.pending().unwrap().len(), 1);

        // Later than mine: it replaces mine, which is then not sent.
        let later = format!("{:015}-00000000-other", millis_of(&mine.version) + 60_000);
        assert_eq!(store.apply(&[change(&later, "theirs")]).unwrap(), 1);
        assert_eq!(store.get::<Note>("notes", "a").unwrap(), Some(note("theirs")));
        assert!(store.pending().unwrap().is_empty());
        // The same edit arriving twice changes nothing.
        assert_eq!(store.apply(&[change(&later, "theirs")]).unwrap(), 0);

        // That edit came from a clock a minute ahead. Editing here now must
        // still count as later than it.
        store.put("notes", "a", &note("mine again")).unwrap();
        assert!(store.pending().unwrap()[0].version > later);

        // A deletion from elsewhere is an edit like any other.
        let deletion = Change { data: None, ..change(&format!("{:015}-00000000-other", millis_of(&later) + 60_000), "") };
        assert_eq!(store.apply(&[deletion]).unwrap(), 1);
        assert_eq!(store.get::<Note>("notes", "a").unwrap(), None);
    }

    #[test]
    fn documents_pending_edits_and_the_cursor_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docs.db");
        let device = {
            let store = SyncStore::new(Database::open(&path).unwrap()).unwrap();
            store.put("notes", "a", &note("offline edit")).unwrap();
            store.set_cursor(42).unwrap();
            store.device().unwrap()
        };
        let store = SyncStore::new(Database::open(&path).unwrap()).unwrap();
        assert_eq!(store.device().unwrap(), device);
        assert_eq!(store.cursor().unwrap(), 42);
        assert_eq!(store.pending().unwrap().len(), 1);
        assert_eq!(store.get::<Note>("notes", "a").unwrap(), Some(note("offline edit")));
    }

    #[test]
    fn old_deletion_markers_can_be_dropped_once_sent() {
        let store = store();
        store.put("notes", "gone", &note("x")).unwrap();
        store.put("notes", "kept", &note("y")).unwrap();
        store.delete("notes", "gone").unwrap();
        let count = |store: &SyncStore| store.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM forge_docs", [], |row| row.get::<_, i64>(0))?)).unwrap();
        assert_eq!(count(&store), 2);

        // Not yet sent: the marker is still needed, however old.
        assert_eq!(store.forget_deletions(std::time::Duration::ZERO).unwrap(), 0);
        store.mark_sent(&store.pending().unwrap()).unwrap();
        // Sent, but too recent to drop.
        assert_eq!(store.forget_deletions(std::time::Duration::from_secs(3600)).unwrap(), 0);
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(store.forget_deletions(std::time::Duration::ZERO).unwrap(), 1);
        assert_eq!(count(&store), 1);
        assert_eq!(store.get::<Note>("notes", "kept").unwrap(), Some(note("y")));
    }
}
