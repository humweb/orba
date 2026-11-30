//! Themes from the Zed editor: a Zed theme file turned into an Orba one,
//! and the Zed themes installed on this computer.
//!
//! The code editor's colours (`syntax`, `editor.*`, and the status colours
//! such as `error` and `modified`) are GPUI Kit's in Zed's own words, so
//! they are carried across as they are. The interface colours are named
//! differently and are matched one by one ([`INTERFACE`]); what has no
//! match is worked out by GPUI Kit from the rest, as in any theme file.
//! Terminal colours become the theme's base colours (`base.red` and so
//! on), which charts and status marks are drawn from.
//!
//! What Zed has and Orba has not is left out: other people's cursors in a
//! shared session, the minimap, git blame, search highlights, a blurred
//! window background.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use gpui_kit::component::ThemeConfigColors;
use gpui_kit::component::highlighter::{HighlightThemeStyle, SyntaxColors};
use serde_json::{Map, Value, json};

/// Each interface colour of an Orba theme and the Zed colours it is taken
/// from, the first that the Zed theme has.
pub const INTERFACE: &[(&str, &[&str])] = &[
    ("background", &["background"]),
    ("foreground", &["text"]),
    ("border", &["border"]),
    ("input.border", &["border", "border.variant"]),
    ("ring", &["border.focused"]),
    ("muted.background", &["surface.background", "element.background"]),
    ("muted.foreground", &["text.muted"]),
    ("primary.background", &["text.accent", "icon.accent", "border.focused"]),
    ("primary.foreground", &["background"]),
    ("secondary.background", &["element.background"]),
    ("secondary.hover.background", &["element.hover"]),
    ("secondary.active.background", &["element.active"]),
    ("secondary.foreground", &["text"]),
    ("accent.background", &["element.hover", "ghost_element.hover"]),
    ("accent.foreground", &["text"]),
    ("popover.background", &["elevated_surface.background", "surface.background"]),
    ("popover.foreground", &["text"]),
    ("sidebar.background", &["panel.background", "surface.background"]),
    ("sidebar.foreground", &["text"]),
    ("sidebar.border", &["border"]),
    ("sidebar.accent.background", &["element.hover", "ghost_element.hover"]),
    ("sidebar.accent.foreground", &["text"]),
    ("title_bar.background", &["title_bar.background"]),
    ("title_bar.border", &["border"]),
    ("status_bar.background", &["status_bar.background"]),
    ("status_bar.border", &["border"]),
    ("tab_bar.background", &["tab_bar.background"]),
    ("tab.background", &["tab.inactive_background"]),
    ("tab.active.background", &["tab.active_background"]),
    ("tab.foreground", &["text.muted"]),
    ("tab.active.foreground", &["text"]),
    ("list.active.background", &["element.selected", "ghost_element.selected"]),
    ("list.active.border", &["border.selected", "border.focused"]),
    ("list.hover.background", &["element.hover", "ghost_element.hover"]),
    ("table.head.background", &["surface.background"]),
    ("table.head.foreground", &["text.muted"]),
    ("table.hover.background", &["element.hover", "ghost_element.hover"]),
    ("table.active.background", &["element.selected", "ghost_element.selected"]),
    ("table.active.border", &["border.selected", "border.focused"]),
    ("table.row.border", &["border.variant", "border"]),
    ("scrollbar.background", &["scrollbar.track.background"]),
    ("scrollbar.thumb.background", &["scrollbar.thumb.background"]),
    ("scrollbar.thumb.hover.background", &["scrollbar.thumb.hover_background"]),
    ("drop_target.background", &["drop_target.background"]),
    ("drag.border", &["border.focused"]),
    ("window.border", &["border"]),
    ("link", &["text.accent"]),
    ("link.hover", &["link_text.hover", "text.accent"]),
    ("danger.background", &["error"]),
    ("success.background", &["success", "created"]),
    ("warning.background", &["warning", "modified"]),
    ("info.background", &["info"]),
    ("base.red", &["terminal.ansi.red"]),
    ("base.red.light", &["terminal.ansi.bright_red"]),
    ("base.green", &["terminal.ansi.green"]),
    ("base.green.light", &["terminal.ansi.bright_green"]),
    ("base.blue", &["terminal.ansi.blue"]),
    ("base.blue.light", &["terminal.ansi.bright_blue"]),
    ("base.yellow", &["terminal.ansi.yellow"]),
    ("base.yellow.light", &["terminal.ansi.bright_yellow"]),
    ("base.magenta", &["terminal.ansi.magenta"]),
    ("base.magenta.light", &["terminal.ansi.bright_magenta"]),
    ("base.cyan", &["terminal.ansi.cyan"]),
    ("base.cyan.light", &["terminal.ansi.bright_cyan"]),
];

/// The code editor's own colours in Zed's words, each with the names GPUI
/// Kit may read it by. GPUI Kit 0.11 as built for desktops reads some with
/// underscores (`editor_background`) where its source and Zed use dots, and
/// leaves out the status colours; the converter writes whichever name GPUI
/// Kit reads, found out as it runs ([`highlight_keys`]).
const EDITOR: &[(&str, &[&str])] = &[
    ("editor.background", &["editor.background", "editor_background"]),
    ("editor.foreground", &["editor.foreground", "editor_foreground"]),
    ("editor.active_line.background", &["editor.active_line.background", "editor_active_line"]),
    ("editor.line_number", &["editor.line_number", "editor_line_number"]),
    ("editor.active_line_number", &["editor.active_line_number", "editor_active_line_number"]),
    ("editor.invisible", &["editor.invisible", "editor_invisible"]),
    ("editor.gutter.background", &["editor.gutter.background", "editor_gutter_background"]),
    ("error", &["error"]),
    ("error.background", &["error.background"]),
    ("error.border", &["error.border"]),
    ("warning", &["warning"]),
    ("warning.background", &["warning.background"]),
    ("warning.border", &["warning.border"]),
    ("info", &["info"]),
    ("info.background", &["info.background"]),
    ("info.border", &["info.border"]),
    ("success", &["success"]),
    ("success.background", &["success.background"]),
    ("success.border", &["success.border"]),
    ("hint", &["hint"]),
    ("hint.background", &["hint.background"]),
    ("hint.border", &["hint.border"]),
    ("created", &["created"]),
    ("modified", &["modified"]),
    ("deleted", &["deleted"]),
];

/// The names GPUI Kit reads in a theme's `highlight`, besides `syntax`.
pub(crate) fn highlight_keys() -> Vec<String> {
    let empty: Result<HighlightThemeStyle, _> = serde_json::from_str(r#"{ "syntax": {} }"#);
    empty.map(|style| keys_of(serde_json::to_value(style))).unwrap_or_default().into_iter().filter(|key| key != "syntax").collect()
}

/// The keys GPUI Kit reads in a part of a theme, as it writes them out.
fn keys_of(value: Result<Value, serde_json::Error>) -> Vec<String> {
    match value {
        Ok(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Whether a theme file is Zed's: it names Zed's schema, or its themes have
/// an `appearance` and a `style` where Orba's have a `mode` and `colors`.
pub fn is_zed(json: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(json) else { return false };
    if value["$schema"].as_str().is_some_and(|schema| schema.contains("zed.dev")) {
        return true;
    }
    value["themes"].as_array().is_some_and(|themes| !themes.is_empty() && themes.iter().all(|theme| theme["style"].is_object() && theme["appearance"].is_string()))
}

/// Turns a Zed theme file (a family of themes, usually light and dark)
/// into the text of an Orba theme file.
pub fn from_zed(json: &str) -> anyhow::Result<String> {
    let zed: Value = serde_json::from_str(json).context("it is not JSON")?;
    let themes = zed["themes"].as_array().context("it has no list of `themes`")?;
    if themes.is_empty() {
        bail!("it has no themes");
    }
    let interface_keys = keys_of(serde_json::to_value(ThemeConfigColors::default()));
    let syntax_keys = keys_of(serde_json::to_value(SyntaxColors::default()));
    let highlight_keys = highlight_keys();
    let mut converted = Vec::new();
    for (index, theme) in themes.iter().enumerate() {
        let name = theme["name"].as_str().filter(|name| !name.trim().is_empty()).with_context(|| format!("theme {} has no name", index + 1))?;
        let style = theme["style"].as_object().with_context(|| format!("{name} has no `style`"))?;
        let mode = if theme["appearance"].as_str() == Some("light") { "light" } else { "dark" };
        let colour = |key: &str| style.get(key).and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_owned);
        let player = |key: &str| style.get("players").and_then(|players| players.get(0)).and_then(|player| player[key].as_str()).map(str::to_owned);

        let mut colors = Map::new();
        for (ours, theirs) in INTERFACE {
            debug_assert!(interface_keys.iter().any(|key| key == ours), "GPUI Kit has no colour {ours}");
            if let Some(value) = theirs.iter().find_map(|key| colour(key)) {
                colors.insert((*ours).to_owned(), json!(value));
            }
        }
        if let Some(selection) = player("selection") {
            colors.insert("selection.background".into(), json!(selection));
        }
        if let Some(cursor) = player("cursor") {
            colors.insert("caret".into(), json!(cursor));
        }

        // The code editor's colours, in the words GPUI Kit shares with Zed.
        let mut highlight = Map::new();
        for (theirs, names) in EDITOR {
            if let (Some(value), Some(ours)) = (colour(theirs), names.iter().find(|name| highlight_keys.iter().any(|key| key == *name))) {
                highlight.insert((*ours).to_owned(), json!(value));
            }
        }
        let mut syntax = Map::new();
        if let Some(theirs) = style.get("syntax").and_then(Value::as_object) {
            for (key, value) in theirs {
                // Zed writes `comment.doc` where GPUI Kit writes `comment_doc`.
                let ours = if key == "comment.doc" { "comment_doc".to_owned() } else { key.clone() };
                if syntax_keys.contains(&ours) {
                    syntax.insert(ours, syntax_style(value));
                }
            }
        }
        if !syntax.is_empty() {
            highlight.insert("syntax".into(), Value::Object(syntax));
        }

        let mut ours = json!({ "name": name, "mode": mode, "colors": colors });
        if !highlight.is_empty() {
            ours["highlight"] = Value::Object(highlight);
        }
        converted.push(ours);
    }
    let mut file = json!({ "$schema": super::SCHEMA_URL, "name": zed["name"].as_str().unwrap_or("Zed themes"), "themes": converted });
    if let Some(author) = zed["author"].as_str() {
        file["author"] = json!(author);
    }
    // Checked as any theme file is, so a file that would not load is refused now.
    let text = serde_json::to_string_pretty(&file)?;
    super::parse(&text).context("the converted theme could not be read")?;
    Ok(text)
}

/// One syntax colour, with what GPUI Kit cannot read left out: it has no
/// oblique (italic is the nearest), and a weight must be a multiple of 100.
fn syntax_style(value: &Value) -> Value {
    let mut style = Map::new();
    if let Some(colour) = value["color"].as_str() {
        style.insert("color".into(), json!(colour));
    }
    match value["font_style"].as_str() {
        Some("italic" | "oblique") => {
            style.insert("font_style".into(), json!("italic"));
        }
        Some("normal") => {
            style.insert("font_style".into(), json!("normal"));
        }
        _ => {}
    }
    if let Some(weight) = value["font_weight"].as_f64() {
        let weight = ((weight / 100.0).round() * 100.0).clamp(100.0, 900.0) as u64;
        style.insert("font_weight".into(), json!(weight));
    }
    Value::Object(style)
}

/// The folders Zed keeps themes in: the user's own, and those of the
/// extensions installed from Zed's store.
pub fn zed_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    // The user's own themes: `~/.config/zed/themes` on macOS and Linux.
    if let Some(home) = dirs::home_dir() {
        folders.push(home.join(".config/zed/themes"));
    }
    if cfg!(target_os = "windows")
        && let Some(roaming) = dirs::config_dir()
    {
        folders.push(roaming.join("Zed/themes"));
    }
    let data = if cfg!(target_os = "windows") { dirs::data_local_dir() } else { dirs::data_dir() };
    if let Some(data) = data {
        let zed = if cfg!(target_os = "macos") || cfg!(target_os = "windows") { data.join("Zed") } else { data.join("zed") };
        folders.push(zed.join("extensions/installed"));
    }
    folders
}

/// A Zed theme file found on this computer: where it is, and the name of
/// its family with the names of its themes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZedThemes {
    pub path: PathBuf,
    pub family: String,
    pub themes: Vec<String>,
}

/// The Zed themes in `folders`: theme files directly in each, and in the
/// `themes` folder of each extension under it. Reads files, so call it away
/// from the window.
pub fn find_zed_themes(folders: &[PathBuf]) -> Vec<ZedThemes> {
    let mut paths = Vec::new();
    for folder in folders {
        paths.extend(json_files(folder));
        // An extensions folder: one folder per extension, themes inside.
        if let Ok(entries) = std::fs::read_dir(folder) {
            for entry in entries.flatten() {
                paths.extend(json_files(&entry.path().join("themes")));
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            if !is_zed(&text) {
                return None;
            }
            let value: Value = serde_json::from_str(&text).ok()?;
            let themes: Vec<String> = value["themes"].as_array()?.iter().filter_map(|theme| theme["name"].as_str().map(str::to_owned)).collect();
            let family = value["name"].as_str().map(str::to_owned).unwrap_or_else(|| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default());
            Some(ZedThemes { path, family, themes })
        })
        .collect()
}

fn json_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    entries.flatten().map(|entry| entry.path()).filter(|path| path.is_file() && path.extension().is_some_and(|extension| extension == "json")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_mapped_is_one_gpui_kit_reads() {
        let known = keys_of(serde_json::to_value(ThemeConfigColors::default()));
        for (ours, _) in INTERFACE {
            assert!(known.iter().any(|key| key == ours), "GPUI Kit has no colour {ours}");
        }
        assert!(known.iter().any(|key| key == "selection.background") && known.iter().any(|key| key == "caret"));
    }

    #[test]
    fn the_editor_s_background_has_a_name_gpui_kit_reads() {
        let keys = highlight_keys();
        let (_, names) = EDITOR[0];
        assert!(names.iter().any(|name| keys.iter().any(|key| key == name)), "{keys:?}");
    }

    #[test]
    fn syntax_names_are_learned_from_gpui_kit() {
        let known = keys_of(serde_json::to_value(SyntaxColors::default()));
        for key in ["keyword", "string", "comment", "comment_doc", "function", "type"] {
            assert!(known.iter().any(|known| known == key), "{key} not in {known:?}");
        }
    }

    #[test]
    fn syntax_styles_are_made_readable() {
        assert_eq!(syntax_style(&json!({ "color": "#ff0000", "font_style": "oblique", "font_weight": 650 })), json!({ "color": "#ff0000", "font_style": "italic", "font_weight": 700 }));
        assert_eq!(syntax_style(&json!({ "color": "#ff0000", "font_style": null, "font_weight": null })), json!({ "color": "#ff0000" }));
    }
}
