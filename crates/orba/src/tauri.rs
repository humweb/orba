//! Bringing over what an earlier Tauri version of the app kept: its store files
//! (`tauri-plugin-store`'s JSON, in the app's data folder), read once, filling in only what the new
//! app hasn't set itself. With [`crate::update`] reading Tauri's update feed, an app can move from
//! Tauri without its users losing their settings or their updates.
//!
//! ```no_run
//! use orba::tauri;
//!
//! let earlier = tauri::store("com.example.app", "settings.json");
//! let mut mine = serde_json::json!({ "name": "Kept", "color": null });
//! tauri::fill_missing(&mut mine, &earlier["profile"]);
//! ```

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The folder a Tauri app keeps its data in (`app_data_dir`): the platform's data folder and the
/// app's identifier (`~/Library/Application Support/com.example.app` on macOS).
pub fn data_dir(identifier: &str) -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(identifier))
}

/// A store file of the Tauri app's, as JSON; `Null` when there is none or it can't be read.
pub fn store(identifier: &str, file: &str) -> Value {
    data_dir(identifier).map_or(Value::Null, |dir| store_in(&dir, file))
}

/// A store file in `dir`, as JSON; `Null` when there is none or it can't be read.
pub fn store_in(dir: &Path, file: &str) -> Value {
    std::fs::read_to_string(dir.join(file)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null)
}

/// Whether a value counts as not set: missing (`null`), blank text, or an empty list.
pub fn is_unset(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// Fills in the fields of `ours` that are not set ([`is_unset`]) from `theirs`, leaving what is set
/// alone. Both are objects (anything else is left as it is); a field `theirs` doesn't set adds
/// nothing. Says whether anything changed.
pub fn fill_missing(ours: &mut Value, theirs: &Value) -> bool {
    let (Some(ours), Some(theirs)) = (ours.as_object_mut(), theirs.as_object()) else { return false };
    let mut changed = false;
    for (field, value) in theirs {
        if !is_unset(value) && ours.get(field).is_none_or(is_unset) {
            ours.insert(field.clone(), value.clone());
            changed = true;
        }
    }
    changed
}
