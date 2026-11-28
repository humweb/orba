use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::json_file::JsonFile;
#[cfg(feature = "sqlite")]
use crate::{Database, Migration};

#[cfg(feature = "sqlite")]
const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE orba_settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL,
              updated_at INTEGER NOT NULL DEFAULT (unixepoch())
          ) WITHOUT ROWID;",
}];

/// The app's preferences: named values kept so they are there the next time
/// it starts, in a JSON file ([`Settings::open`]) or, with the `sqlite`
/// feature, in the app's database ([`Settings::new`]).
///
/// A value is anything that serializes to JSON, from a flag to a struct of
/// options. Name keys with a prefix of your own, such as `editor.font_size`;
/// names beginning `orba.` belong to the framework.
///
/// Do not keep passwords or API keys here: it is an ordinary file. Use a
/// [`SecretStore`](crate::SecretStore) for those.
#[derive(Clone)]
pub struct Settings {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    #[cfg(feature = "sqlite")]
    Sqlite(Database),
    File(Arc<Mutex<JsonFile<BTreeMap<String, serde_json::Value>>>>),
}

impl Settings {
    /// Settings kept in the JSON file at `path`, made when first written.
    pub fn open(path: impl Into<std::path::PathBuf>) -> anyhow::Result<Self> {
        let file = JsonFile::open(path.into()).context("could not read the settings file")?;
        Ok(Self { backend: Backend::File(Arc::new(Mutex::new(file))) })
    }

    /// Settings kept only while the app runs: for tests.
    pub fn in_memory() -> Self {
        Self { backend: Backend::File(Arc::new(Mutex::new(JsonFile::in_memory()))) }
    }

    /// Settings kept in `db`, creating their table if needed.
    #[cfg(feature = "sqlite")]
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("orba.settings", MIGRATIONS).context("could not set up settings")?;
        Ok(Self { backend: Backend::Sqlite(db) })
    }

    /// The value stored under `key`, or `None` if there is none. A value
    /// that no longer fits `T`, such as one written by a newer version of
    /// the app, is an error rather than silently ignored.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> anyhow::Result<Option<T>> {
        let read = |error: serde_json::Error| anyhow::Error::from(error).context(format!("the setting `{key}` could not be read"));
        match &self.backend {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite(db) => {
                let stored: Option<String> = db.with(|c| {
                    use rusqlite::OptionalExtension as _;
                    Ok(c.query_row("SELECT value FROM orba_settings WHERE key = ?1", [key], |row| row.get(0)).optional()?)
                })?;
                stored.map(|json| serde_json::from_str(&json).map_err(read)).transpose()
            }
            Backend::File(file) => {
                let value = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).value().get(key).cloned();
                value.map(|value| serde_json::from_value(value).map_err(read)).transpose()
            }
        }
    }

    /// The value stored under `key`, or `default` if there is none or it
    /// cannot be read. Use this where a broken setting should not stop the app.
    pub fn get_or<T: DeserializeOwned>(&self, key: &str, default: T) -> T {
        self.get(key).ok().flatten().unwrap_or(default)
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> anyhow::Result<()> {
        let value = serde_json::to_value(value).with_context(|| format!("the setting `{key}` could not be stored"))?;
        match &self.backend {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite(db) => {
                let json = value.to_string();
                db.with(|c| {
                    c.execute(
                        "INSERT INTO orba_settings (key, value) VALUES (?1, ?2)
                         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = unixepoch()",
                        (key, json),
                    )?;
                    Ok(())
                })
            }
            Backend::File(file) => file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).change(|values| {
                values.insert(key.to_owned(), value);
            }),
        }
    }

    /// Removes a setting. Returns whether it was set.
    pub fn remove(&self, key: &str) -> anyhow::Result<bool> {
        match &self.backend {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite(db) => db.with(|c| Ok(c.execute("DELETE FROM orba_settings WHERE key = ?1", [key])? > 0)),
            Backend::File(file) => {
                let mut removed = false;
                file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).change(|values| removed = values.remove(key).is_some())?;
                Ok(removed)
            }
        }
    }

    /// The names of the settings that start with `prefix`, in order.
    pub fn keys(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        let all: Vec<String> = match &self.backend {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite(db) => db.with(|c| {
                let mut statement = c.prepare("SELECT key FROM orba_settings ORDER BY key")?;
                let keys: Vec<String> = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
                Ok(keys)
            })?,
            Backend::File(file) => file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).value().keys().cloned().collect(),
        };
        Ok(all.into_iter().filter(|key| key.starts_with(prefix)).collect())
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

    type Opener = Box<dyn Fn() -> Settings>;

    /// The same settings kept each way the crate can keep them, reopened
    /// from where they were written.
    fn each_kind(dir: &std::path::Path) -> Vec<(&'static str, Opener)> {
        let json = dir.join("settings.json");
        #[allow(unused_mut)]
        let mut kinds: Vec<(&'static str, Opener)> = vec![("json", Box::new(move || Settings::open(json.clone()).unwrap()))];
        #[cfg(feature = "sqlite")]
        {
            let db = dir.join("app.db");
            kinds.push(("sqlite", Box::new(move || Settings::new(Database::open(&db).unwrap()).unwrap())));
        }
        kinds
    }

    #[test]
    fn values_of_any_shape_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let editor = Editor { font_size: 14, wrap: true, theme: Some("caf\u{e9}".into()) };
            {
                let settings = open();
                settings.set("editor", &editor).unwrap();
                settings.set("launch_count", &1u32).unwrap();
                settings.set("launch_count", &2u32).unwrap();
            }
            let settings = open();
            assert_eq!(settings.get::<Editor>("editor").unwrap(), Some(editor), "{kind}");
            assert_eq!(settings.get::<u32>("launch_count").unwrap(), Some(2), "{kind}");
            assert_eq!(settings.get::<u32>("never_set").unwrap(), None, "{kind}");
        }
    }

    #[test]
    fn a_value_of_the_wrong_shape_is_an_error_or_falls_back_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let settings = open();
            settings.set("volume", &"loud").unwrap();
            let error = settings.get::<u32>("volume").unwrap_err();
            assert!(format!("{error:#}").contains("the setting `volume` could not be read"), "{kind}");
            assert_eq!(settings.get_or("volume", 5u32), 5);
            assert_eq!(settings.get_or("never_set", 7u32), 7);
            assert_eq!(settings.get_or("volume", String::new()), "loud");
        }
    }

    #[test]
    fn settings_can_be_removed_and_listed_by_prefix() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, open) in each_kind(dir.path()) {
            let settings = open();
            for key in ["editor.wrap", "editor.font", "sync.enabled"] {
                settings.set(key, &true).unwrap();
            }
            assert_eq!(settings.keys("editor.").unwrap(), ["editor.font", "editor.wrap"], "{kind}");
            assert!(settings.remove("editor.wrap").unwrap());
            assert!(!settings.remove("editor.wrap").unwrap());
            assert_eq!(open().keys("").unwrap(), ["editor.font", "sync.enabled"], "{kind}: removals are kept");
        }
    }

    #[test]
    fn a_damaged_settings_file_is_reported_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(Settings::open(path.clone()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json", "the user's file is left for them to look at");
        assert_eq!(Settings::in_memory().get::<u32>("x").unwrap(), None);
    }
}
