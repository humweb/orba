use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context as _, bail};
use rusqlite::Connection;

/// One schema change. Versions start at 1 and must be listed in order with no gaps.
///
/// Never edit a migration that has shipped: add a new one instead.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub version: u32,
    pub sql: &'static str,
}

/// A handle to a local SQLite database. Cheap to clone; clones share one connection.
#[derive(Clone)]
pub struct Database {
    connection: Arc<Mutex<Connection>>,
}

impl Database {
    /// Opens the database at `path`, creating the file and its parent folders if needed.
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        let connection = Connection::open(path)
            .with_context(|| format!("could not open {}", path.display()))?;
        // WAL keeps readers from blocking the writer and survives crashes cleanly.
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Self::configure(connection)
    }

    /// Opens a private in-memory database, for tests.
    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::configure(Connection::open_in_memory()?)
    }

    fn configure(connection: Connection) -> anyhow::Result<Self> {
        connection.pragma_update(None, "foreign_keys", true)?;
        Ok(Self { connection: Arc::new(Mutex::new(connection)) })
    }

    /// Runs `f` with exclusive access to the connection.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> anyhow::Result<T>) -> anyhow::Result<T> {
        f(&mut self.lock())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave SQLite half-written
        // (the transaction rolls back), so a poisoned lock is safe to reuse.
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Applies the migrations in `set` that this database has not run yet.
    ///
    /// Each named set is versioned on its own, so a plugin can migrate its
    /// tables without coordinating version numbers with the app. Each
    /// migration runs in a transaction: it applies fully or not at all.
    pub fn migrate(&self, set: &str, migrations: &[Migration]) -> anyhow::Result<()> {
        for (index, migration) in migrations.iter().enumerate() {
            if migration.version as usize != index + 1 {
                bail!("migration set `{set}`: expected version {}, found {}", index + 1, migration.version);
            }
        }
        self.with(|connection| {
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS forge_migrations (
                     name TEXT PRIMARY KEY,
                     version INTEGER NOT NULL
                 )",
            )?;
            let current: u32 = connection
                .query_row("SELECT version FROM forge_migrations WHERE name = ?1", [set], |row| row.get(0))
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(0),
                    other => Err(other),
                })?;
            if current as usize > migrations.len() {
                bail!(
                    "migration set `{set}` is at version {current}, newer than this build knows ({}); \
                     the database was written by a newer version of the app",
                    migrations.len()
                );
            }
            for migration in &migrations[current as usize..] {
                let transaction = connection.transaction()?;
                transaction
                    .execute_batch(migration.sql)
                    .with_context(|| format!("migration `{set}` v{} failed", migration.version))?;
                transaction.execute(
                    "INSERT INTO forge_migrations (name, version) VALUES (?1, ?2)
                     ON CONFLICT(name) DO UPDATE SET version = excluded.version",
                    (set, migration.version),
                )?;
                transaction.commit()?;
            }
            Ok(())
        })
    }
}

/// The per-user folder where `app_name` should keep its data, e.g.
/// `~/Library/Application Support/<app_name>` on macOS.
pub fn app_data_dir(app_name: &str) -> anyhow::Result<PathBuf> {
    let base = dirs::data_dir().context("this platform has no user data directory")?;
    Ok(base.join(app_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: Migration = Migration { version: 1, sql: "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)" };
    const V2: Migration = Migration { version: 2, sql: "ALTER TABLE notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0" };

    fn columns(db: &Database) -> Vec<String> {
        db.with(|c| {
            let mut statement = c.prepare("SELECT name FROM pragma_table_info('notes')")?;
            let names = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            Ok(names)
        })
        .unwrap()
    }

    #[test]
    fn applies_only_new_migrations() {
        let db = Database::open_in_memory().unwrap();
        db.migrate("app", &[V1]).unwrap();
        db.with(|c| Ok(c.execute("INSERT INTO notes (body) VALUES ('keep me')", [])?)).unwrap();

        // Re-running v1 would fail with "table already exists"; upgrading must skip it.
        db.migrate("app", &[V1, V2]).unwrap();
        db.migrate("app", &[V1, V2]).unwrap();

        assert_eq!(columns(&db), ["id", "body", "pinned"]);
        let kept: String = db.with(|c| Ok(c.query_row("SELECT body FROM notes", [], |r| r.get(0))?)).unwrap();
        assert_eq!(kept, "keep me");
    }

    #[test]
    fn a_failed_migration_changes_nothing() {
        let db = Database::open_in_memory().unwrap();
        let broken = Migration { version: 2, sql: "ALTER TABLE notes ADD COLUMN pinned INTEGER; SELECT nope FROM missing" };
        db.migrate("app", &[V1]).unwrap();

        assert!(db.migrate("app", &[V1, broken]).is_err());

        assert_eq!(columns(&db), ["id", "body"]);
        db.migrate("app", &[V1, V2]).unwrap();
        assert_eq!(columns(&db), ["id", "body", "pinned"]);
    }

    #[test]
    fn rejects_gaps_and_databases_from_a_newer_build() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.migrate("app", &[V2]).is_err());
        db.migrate("app", &[V1, V2]).unwrap();
        let error = db.migrate("app", &[V1]).unwrap_err().to_string();
        assert!(error.contains("newer version of the app"), "{error}");
    }

    #[test]
    fn sets_are_versioned_independently() {
        let db = Database::open_in_memory().unwrap();
        db.migrate("app", &[V1]).unwrap();
        db.migrate("plugin.tags", &[Migration { version: 1, sql: "CREATE TABLE tags (name TEXT)" }]).unwrap();
        db.with(|c| Ok(c.execute("INSERT INTO tags VALUES ('x')", [])?)).unwrap();
    }
}
