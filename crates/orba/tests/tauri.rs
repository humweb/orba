//! Settings an earlier Tauri version of an app kept, brought over.

use orba::tauri::{fill_missing, is_unset, store_in};
use serde_json::json;

#[test]
fn a_store_file_is_read_and_a_missing_or_broken_one_is_nothing() {
    let dir = std::env::temp_dir().join(format!("orba-tauri-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.json"), r#"{ "names": { "a": "Develop" } }"#).unwrap();
    std::fs::write(dir.join("broken.json"), "{ not json").unwrap();
    assert_eq!(store_in(&dir, "app.json")["names"]["a"], "Develop");
    assert!(store_in(&dir, "broken.json").is_null());
    assert!(store_in(&dir, "missing.json").is_null());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_what_is_not_set_is_filled_in() {
    let mut ours = json!({ "name": "Renamed here", "icon": null, "tags": [], "note": "  ", "seen": 7 });
    let theirs = json!({ "name": "Develop", "icon": "DV", "tags": ["a"], "note": "kept there", "color": "", "extra": 1 });
    assert!(fill_missing(&mut ours, &theirs));
    assert_eq!(ours, json!({ "name": "Renamed here", "icon": "DV", "tags": ["a"], "note": "kept there", "seen": 7, "extra": 1 }));
    // Nothing more to take: nothing changes.
    assert!(!fill_missing(&mut ours, &theirs));
    assert!(!fill_missing(&mut ours, &json!("not an object")));
    assert!(is_unset(&json!("")) && is_unset(&json!(null)) && !is_unset(&json!(0)) && !is_unset(&json!(false)));
}
