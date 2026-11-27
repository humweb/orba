use anyhow::Context as _;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Database, Migration};

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL,
              updated_at INTEGER NOT NULL DEFAULT (unixepoch())
          ) WITHOUT ROWID;",
}];

/// The app's preferences: named values kept in its database, so they are
/// there the next time it starts.
///
/// A value is anything that serializes to JSON, from a flag to a struct of
/// options. Name keys with a prefix of your own, such as `editor.font_size`;
/// names beginning `forge.` belong to the framework.
///
/// Do not keep passwords or API keys here: the database is an ordinary
/// file. Use a [`SecretStore`](crate::SecretStore) for those.
#[derive(Clone)]
pub struct Settings {
    db: Database,
}

impl Settings {
    /// Wraps `db`, creating the settings table if needed.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.settings", MIGRATIONS).context("could not set up settings")?;
        Ok(Self { db })
    }

    /// The value stored under `key`, or `None` if there is none. A value
    /// that no longer fits `T`, such as one written by a newer version of
    /// the app, is an error rather than silently ignored.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> anyhow::Result<Option<T>> {
        let stored: Option<String> = self.db.with(|c| {
            use rusqlite::OptionalExtension as _;
            Ok(c.query_row("SELECT value FROM forge_settings WHERE key = ?1", [key], |row| row.get(0)).optional()?)
        })?;
        match stored {
            Some(json) => serde_json::from_str(&json).map(Some).with_context(|| format!("the setting `{key}` could not be read")),
            None => Ok(None),
        }
    }

    /// The value stored under `key`, or `default` if there is none or it
    /// cannot be read. Use this where a broken setting should not stop the app.
    pub fn get_or<T: DeserializeOwned>(&self, key: &str, default: T) -> T {
        self.get(key).ok().flatten().unwrap_or(default)
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> anyhow::Result<()> {
        let json = serde_json::to_string(value).with_context(|| format!("the setting `{key}` could not be stored"))?;
        self.db.with(|c| {
            c.execute(
                "INSERT INTO forge_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = unixepoch()",
                (key, json),
            )?;
            Ok(())
        })
    }

    /// Removes a setting. Returns whether it was set.
    pub fn remove(&self, key: &str) -> anyhow::Result<bool> {
        self.db.with(|c| Ok(c.execute("DELETE FROM forge_settings WHERE key = ?1", [key])? > 0))
    }

    /// The names of the settings that start with `prefix`, in order.
    pub fn keys(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        self.db.with(|c| {
            let mut statement = c.prepare("SELECT key FROM forge_settings ORDER BY key")?;
            let keys: Vec<String> = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            Ok(keys.into_iter().filter(|key| key.starts_with(prefix)).collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Editor {
        font_size: u32,
        wrap: bool,
        theme: Option<String>,
    }

    #[test]
    fn values_of_any_shape_survive_reopening_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let editor = Editor { font_size: 14, wrap: true, theme: Some("caf\u{e9}".into()) };
        {
            let settings = Settings::new(Database::open(&path).unwrap()).unwrap();
            settings.set("editor", &editor).unwrap();
            settings.set("launch_count", &1u32).unwrap();
            settings.set("launch_count", &2u32).unwrap();
        }
        let settings = Settings::new(Database::open(&path).unwrap()).unwrap();
        assert_eq!(settings.get::<Editor>("editor").unwrap(), Some(editor));
        assert_eq!(settings.get::<u32>("launch_count").unwrap(), Some(2));
        assert_eq!(settings.get::<u32>("never_set").unwrap(), None);
    }

    #[test]
    fn a_value_of_the_wrong_shape_is_an_error_or_falls_back_when_asked() {
        let settings = Settings::new(Database::open_in_memory().unwrap()).unwrap();
        settings.set("volume", &"loud").unwrap();

        let error = settings.get::<u32>("volume").unwrap_err();
        assert!(error.to_string().contains("the setting `volume` could not be read"));
        assert_eq!(settings.get_or("volume", 5u32), 5);
        assert_eq!(settings.get_or("never_set", 7u32), 7);
        assert_eq!(settings.get_or("volume", String::new()), "loud");
    }

    #[test]
    fn settings_can_be_removed_and_listed_by_prefix() {
        let settings = Settings::new(Database::open_in_memory().unwrap()).unwrap();
        for key in ["editor.wrap", "editor.font", "sync.enabled"] {
            settings.set(key, &true).unwrap();
        }
        assert_eq!(settings.keys("editor.").unwrap(), ["editor.font", "editor.wrap"]);
        assert!(settings.remove("editor.wrap").unwrap());
        assert!(!settings.remove("editor.wrap").unwrap());
        assert_eq!(settings.keys("").unwrap(), ["editor.font", "sync.enabled"]);
    }
}
