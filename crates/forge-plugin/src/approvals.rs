use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Context as _;
use serde_json::Value;

/// Which plugins the user has enabled, and what each had asked for at the
/// time. Kept as a JSON file in the app's data folder.
pub(crate) struct Approvals {
    path: PathBuf,
    /// Plugin id to the fingerprint of the request the user agreed to.
    approved: BTreeMap<String, String>,
}

impl Approvals {
    /// Loads the file at `path`. A missing or unreadable file means nothing
    /// is approved, which is the safe reading.
    pub(crate) fn load(path: PathBuf) -> Self {
        let approved = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, approved }
    }

    /// Whether the user enabled `id` when it asked for exactly `fingerprint`.
    pub(crate) fn allows(&self, id: &str, fingerprint: &str) -> bool {
        self.approved.get(id).is_some_and(|approved| approved == fingerprint)
    }

    pub(crate) fn approve(&mut self, id: &str, fingerprint: &str) -> anyhow::Result<()> {
        self.approved.insert(id.to_owned(), fingerprint.to_owned());
        self.save()
    }

    pub(crate) fn revoke(&mut self, id: &str) -> anyhow::Result<()> {
        if self.approved.remove(id).is_some() {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.approved)?;
        std::fs::write(&self.path, text)
            .with_context(|| format!("could not save plugin approvals to {}", self.path.display()))
    }
}

/// A stable text form of a manifest's `capabilities`, so that the same
/// request always compares equal however its keys were ordered in the file.
pub(crate) fn fingerprint(capabilities: &Value) -> String {
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|key| (key.clone(), canonical(&map[key]))).collect())
            }
            Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
            other => other.clone(),
        }
    }
    // An absent or null request and an empty one ask for the same thing.
    match canonical(capabilities) {
        Value::Null => "{}".to_owned(),
        value => value.to_string(),
    }
}

/// One line per kind of access requested, for showing to the user. Every
/// requested key appears, including any this code does not know by name.
pub(crate) fn describe(capabilities: &Value) -> Vec<String> {
    let Some(map) = capabilities.as_object() else { return Vec::new() };
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    keys.into_iter()
        .filter(|key| !matches!(&map[*key], Value::Null | Value::Bool(false)))
        .map(|key| {
            let label = match key.as_str() {
                "fs" => "Files",
                "network" => "Network",
                "storage" => "Saved settings",
                "clipboard" => "Clipboard",
                "process" => "Run programs",
                other => other,
            };
            match &map[key] {
                Value::Bool(true) => label.to_owned(),
                detail => format!("{label}: {detail}"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fingerprint_ignores_key_order_but_not_content() {
        let a = json!({"fs": {"read": ["x"], "write": ["y"]}, "storage": true});
        let b = json!({"storage": true, "fs": {"write": ["y"], "read": ["x"]}});
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&json!({"fs": {"read": ["x"], "write": ["/"]}, "storage": true})));
        // List order can matter to the runtime, so it is not normalized away.
        assert_ne!(fingerprint(&json!({"fs": {"read": ["a", "b"]}})), fingerprint(&json!({"fs": {"read": ["b", "a"]}})));
        assert_eq!(fingerprint(&Value::Null), fingerprint(&json!({})));
    }

    #[test]
    fn describe_lists_every_requested_key() {
        let lines = describe(&json!({
            "storage": true,
            "clipboard": false,
            "fs": {"read": ["${pluginDir}"]},
            "future-thing": {"level": 3},
        }));
        assert_eq!(
            lines,
            ["Files: {\"read\":[\"${pluginDir}\"]}", "future-thing: {\"level\":3}", "Saved settings"]
        );
        assert!(describe(&json!({})).is_empty());
    }

    #[test]
    fn approvals_persist_and_are_tied_to_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/approvals.json");
        let mut approvals = Approvals::load(path.clone());
        assert!(!approvals.allows("notes", "{}"));

        approvals.approve("notes", "{}").unwrap();

        let reloaded = Approvals::load(path.clone());
        assert!(reloaded.allows("notes", "{}"));
        assert!(!reloaded.allows("notes", "{\"storage\":true}"));
        assert!(!reloaded.allows("other", "{}"));

        let mut reloaded = reloaded;
        reloaded.revoke("notes").unwrap();
        assert!(!Approvals::load(path).allows("notes", "{}"));
    }
}
