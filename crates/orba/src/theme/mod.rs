//! How the app looks: light, dark or following the system, and the themes
//! to choose from.
//!
//! Every Orba app has a light and a dark look and, unless the user says
//! otherwise, follows the operating system between them. The themes to
//! choose from come from three places:
//!
//! - GPUI Kit's own light and dark themes;
//! - themes the app ships, given as JSON with [`Orba::themes`](crate::Orba::themes);
//! - the themes folder, which every Orba app on the computer reads and
//!   watches ([`shared_folder`]). A theme imported, made in the theme
//!   editor ([`ThemeEditor`]) or saved there by hand shows up in every
//!   Orba app at once, and a change to a file there shows at once too.
//!
//! The user picks one for light and one for dark in the settings page.
//!
//! ```
//! const BRAND: &str = r##"{
//!   "name": "Acme",
//!   "themes": [{
//!     "name": "Acme Dark", "mode": "dark", "radius": 4,
//!     "colors": { "background": "#0b1020", "primary.background": "#7c3aed", "primary.foreground": "white" },
//!     "orba": { "density": "compact", "look": { "sidebar_width": 240 } }
//!   }]
//! }"##;
//! // Start in it; the user can still choose another in the settings page.
//! let app = orba::Orba::new("Acme").themes(BRAND).default_themes("Default Light", "Acme Dark");
//! ```
//!
//! The format is GPUI Kit's. Colours are `#RRGGBB`, `#RRGGBBAA`, or a
//! Tailwind name such as `blue-500` or `neutral-800/50`. Anything a theme
//! leaves out keeps the default for its mode, and colours that follow from
//! another (a button's hover from its colour) are worked out from it.
//! `"orba"` holds what only Orba reads ([`Extras`]): the density the app
//! starts in with the theme, and sizes of Orba's own parts. Other programs
//! that read GPUI Kit themes ignore it. [`schema`] describes the whole
//! file as JSON Schema, published at [`SCHEMA_URL`].
//!
//! Themes made for the Zed editor can be imported too: [`import`] turns
//! one into an Orba theme on the way in ([`from_zed`]), interface and code
//! colours both, and [`find_zed_themes`] finds those Zed has installed.

mod editor;
mod zed;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context as _, anyhow, bail};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeRegistry, ThemeSet};
use gpui_kit::{App, Global, Task, Window, px};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use self::editor::ThemeEditor;
pub use self::zed::{ZedThemes, find_zed_themes, from_zed, is_zed, zed_folders};
use crate::density::Density;
use crate::look::Look;
use crate::models::AppSettings;

/// Where the user's choice of [`Appearance`] is stored.
pub const APPEARANCE_SETTING: &str = "orba.theme";
/// Where the name of the theme used in light mode is stored.
pub const LIGHT_THEME_SETTING: &str = "orba.theme.light";
/// Where the name of the theme used in dark mode is stored.
pub const DARK_THEME_SETTING: &str = "orba.theme.dark";

/// Where the JSON Schema of theme files is published. Exported themes name
/// it, so an editor that reads JSON Schema completes and checks them.
pub const SCHEMA_URL: &str = "https://humweb.github.io/orba/theme.schema.json";

/// Whether the app is light, dark, or whatever the system is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Light or dark as the operating system is, changing with it.
    #[default]
    System,
    Light,
    Dark,
}

/// Where a theme comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// GPUI Kit's own light and dark themes.
    BuiltIn,
    /// Shipped by the app, with [`Orba::themes`](crate::Orba::themes).
    App,
    /// A file in the themes folder: the user's, shared by every Orba app.
    Folder(PathBuf),
}

/// A theme the app can use.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThemeInfo {
    pub name: String,
    /// Whether it is a theme for dark mode.
    pub dark: bool,
    pub source: Source,
}

impl ThemeInfo {
    /// Whether the theme is a file in the themes folder, which the user may
    /// change or delete; the others come with the app.
    pub fn is_users(&self) -> bool {
        matches!(self.source, Source::Folder(_))
    }
}

/// What only Orba reads in a theme, under `"orba"`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Extras {
    /// The density the app starts in with this theme, until the user
    /// chooses one in settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density: Option<Density>,
    /// Sizes of Orba's own parts, in pixels at 100%, over the app's own.
    #[serde(skip_serializing_if = "LookSizes::is_empty")]
    pub look: LookSizes,
}

/// The sizes of [`Look`] a theme may set, in pixels at 100%. Any left out
/// stay as the app set them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LookSizes {
    /// The shell's sidebar of pages, open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    /// The shell's sidebar, collapsed to icons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_collapsed: Option<f32>,
    /// The longest a tab's title may be before it is cut short.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_max_width: Option<f32>,
    /// The strips of tool-window buttons at the window's edges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_strip: Option<f32>,
    /// How wide a side of tool windows starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_side: Option<f32>,
    /// How tall the bottom or top of tool windows starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_across: Option<f32>,
}

impl LookSizes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `look` with the sizes this sets put over it.
    pub fn over(&self, look: Look) -> Look {
        let size = |own: Option<f32>, theirs| own.map(px).unwrap_or(theirs);
        Look {
            sidebar_width: size(self.sidebar_width, look.sidebar_width),
            sidebar_collapsed: size(self.sidebar_collapsed, look.sidebar_collapsed),
            tab_max_width: size(self.tab_max_width, look.tab_max_width),
            tool_strip: size(self.tool_strip, look.tool_strip),
            tool_side: size(self.tool_side, look.tool_side),
            tool_across: size(self.tool_across, look.tool_across),
        }
    }
}

/// A theme file, or a theme in one, that could not be used, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    pub path: PathBuf,
    pub message: String,
}

struct Entry {
    config: Rc<ThemeConfig>,
    extras: Extras,
    source: Source,
    /// The theme as its file wrote it, in the file's names. Exporting and
    /// editing start from this rather than from what GPUI Kit kept, which
    /// leaves out what this build of it cannot read (see [`for_gpui_kit`]).
    raw: Option<Value>,
}

/// Every theme the app can use, where the themes folder is, and what was
/// wrong with the files in it.
#[derive(Default)]
pub(crate) struct Library {
    themes: BTreeMap<String, Entry>,
    /// The themes the app starts in, for light and for dark mode.
    defaults: [Option<String>; 2],
    folder: Option<PathBuf>,
    problems: Vec<Problem>,
    /// The mode whose theme the editor is showing, which a reload of the
    /// folder must leave alone.
    previewing: Option<bool>,
    watch: Option<crate::files::Watch>,
    /// The Zed themes found on this computer, once looked for.
    zed: Option<Vec<ZedThemes>>,
}

impl Global for Library {}

/// GPUI Kit's own light and dark themes, as GPUI Kit 0.11 ships them
/// (`gpui-component/src/theme/default-theme.json`, Apache-2.0, unchanged).
/// Orba reads them itself so that they go through the same renaming as
/// any theme file: GPUI Kit built without its `tree-sitter` feature reads
/// the editor's colours under names this file does not use, and would
/// otherwise lose them. A test checks the copy against GPUI Kit's own.
const GPUI_KIT_THEMES: &str = include_str!("gpui-kit-default-theme.json");

fn library(cx: &mut App) -> &mut Library {
    if cx.try_global::<Library>().is_none() {
        // GPUI Kit's own themes, read from Orba's copy of their file where it
        // has them, so nothing this build of GPUI Kit cannot read is lost.
        let copies: Vec<(ThemeConfig, Extras, Value)> = parse_with_raw(GPUI_KIT_THEMES).unwrap_or_default();
        let themes = ThemeRegistry::global(cx)
            .themes()
            .values()
            .map(|config| {
                let copy = copies.iter().find(|(copy, _, _)| copy.name == config.name);
                let entry = match copy {
                    // GPUI Kit's own reading where it read everything.
                    Some((_, _, raw)) if gpui_kit_reads_dots() => Entry { config: config.clone(), extras: Extras::default(), source: Source::BuiltIn, raw: Some(raw.clone()) },
                    Some((copy, _, raw)) => Entry { config: Rc::new(copy.clone()), extras: Extras::default(), source: Source::BuiltIn, raw: Some(raw.clone()) },
                    None => Entry { config: config.clone(), extras: Extras::default(), source: Source::BuiltIn, raw: None },
                };
                (config.name.to_string(), entry)
            })
            .collect();
        cx.set_global(Library { themes, ..Library::default() });
    }
    cx.global_mut::<Library>()
}

/// Starts Orba's list of themes and shows GPUI Kit's own as Orba reads
/// them. Orba does this as the app starts.
pub(crate) fn init(cx: &mut App) {
    library(cx);
    use_wanted(cx);
}

/// The user's choice, or [`Appearance::System`] if they have not made one.
pub fn appearance(cx: &App) -> Appearance {
    cx.try_global::<AppSettings>().map(|settings| settings.0.get_or(APPEARANCE_SETTING, Appearance::System)).unwrap_or_default()
}

/// Changes the appearance now and remembers it. Pass the window when
/// there is one, so that following the system reads that window's setting.
pub fn set_appearance(appearance: Appearance, window: Option<&mut Window>, cx: &mut App) {
    if let Some(settings) = cx.try_global::<AppSettings>() {
        let _ = settings.0.set(APPEARANCE_SETTING, &appearance);
    }
    apply(appearance, window, cx);
}

fn apply(appearance: Appearance, window: Option<&mut Window>, cx: &mut App) {
    match appearance {
        Appearance::System => Theme::sync_system_appearance(window, cx),
        Appearance::Light => Theme::change(ThemeMode::Light, window, cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
}

/// Makes a window track the operating system's light or dark setting for
/// as long as the user's choice is [`Appearance::System`]. Orba does this
/// for the app's main window; call it for any other you open.
pub fn follow_system(window: &mut Window, cx: &mut App) {
    if appearance(cx) == Appearance::System {
        Theme::sync_system_appearance(Some(window), cx);
    }
    window
        .observe_window_appearance(|window, cx| {
            if appearance(cx) == Appearance::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        })
        .detach();
}

/// Reads a theme file in the format shown in the [module docs](self):
/// each theme in it, with Orba's part. Fails if the file is not JSON, has
/// no list of themes, or a theme has no name or cannot be read.
pub fn parse(json: &str) -> anyhow::Result<Vec<(ThemeConfig, Extras)>> {
    Ok(parse_with_raw(json)?.into_iter().map(|(config, extras, _)| (config, extras)).collect())
}

/// The code editor's colours whose names differ between builds of GPUI
/// Kit 0.11: with its `tree-sitter` feature (Orba's `code`) it reads Zed's
/// dotted names; without, underscored ones. Theme files always use the
/// dotted names, so a file saved by one Orba app reads the same in another
/// built differently.
const EDITOR_NAMES: [(&str, &str); 7] = [
    ("editor.background", "editor_background"),
    ("editor.foreground", "editor_foreground"),
    ("editor.active_line.background", "editor_active_line"),
    ("editor.line_number", "editor_line_number"),
    ("editor.active_line_number", "editor_active_line_number"),
    ("editor.invisible", "editor_invisible"),
    ("editor.gutter.background", "editor_gutter_background"),
];

/// Whether this build of GPUI Kit reads the editor's colours by Zed's
/// dotted names.
fn gpui_kit_reads_dots() -> bool {
    static DOTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DOTS.get_or_init(|| zed::highlight_keys().iter().any(|key| key == "editor.background"))
}

/// Renames a theme's editor colours from one set of names to the other.
fn rename_editor_colours(theme: &mut Value, to_dots: bool) {
    let Some(highlight) = theme.get_mut("highlight").and_then(Value::as_object_mut) else { return };
    for (dots, underscores) in EDITOR_NAMES {
        let (from, to) = if to_dots { (underscores, dots) } else { (dots, underscores) };
        if from != to
            && let Some(value) = highlight.remove(from)
        {
            highlight.entry(to.to_owned()).or_insert(value);
        }
    }
}

/// A theme as a file lists it, with its editor colours named as this
/// build of GPUI Kit reads them.
fn for_gpui_kit(theme: &Value) -> Value {
    let mut theme = theme.clone();
    rename_editor_colours(&mut theme, gpui_kit_reads_dots());
    theme
}

/// A theme as GPUI Kit writes it, with its editor colours named as theme
/// files name them.
fn for_file(mut theme: Value) -> Value {
    rename_editor_colours(&mut theme, true);
    theme
}

/// Reads a theme file, keeping each theme as the file wrote it too.
fn parse_with_raw(json: &str) -> anyhow::Result<Vec<(ThemeConfig, Extras, Value)>> {
    let value: Value = serde_json::from_str(json).context("it is not JSON")?;
    let themes = value.get("themes").and_then(Value::as_array).context("it has no list of `themes`")?;
    let mut read = Vec::new();
    for (index, theme) in themes.iter().enumerate() {
        let config: ThemeConfig = serde_json::from_value(for_gpui_kit(theme)).with_context(|| format!("theme {} could not be read", index + 1))?;
        if config.name.trim().is_empty() {
            bail!("theme {} has no name", index + 1);
        }
        let extras = match theme.get("orba") {
            Some(extras) => serde_json::from_value(extras.clone()).with_context(|| format!("the `orba` part of {} could not be read", config.name))?,
            None => Extras::default(),
        };
        read.push((config, extras, for_file(theme.clone())));
    }
    Ok(read)
}

/// The colours in a theme that cannot be read, which GPUI Kit would
/// silently replace with the default for the mode.
fn unreadable_colours(theme: &ThemeConfig) -> Vec<String> {
    let Ok(Value::Object(colours)) = serde_json::to_value(&theme.colors) else { return Vec::new() };
    colours
        .into_iter()
        .filter_map(|(key, value)| {
            let text = value.as_str()?;
            // Backgrounds may also be gradients, which only GPUI Kit reads.
            let readable = gpui_kit::component::try_parse_color(text).is_ok() || text.contains("gradient(");
            (!readable).then(|| format!("{key}: {text}"))
        })
        .collect()
}

/// Adds themes from JSON in the format shown in the [module docs](self).
/// Returns the names added. A theme whose name is already taken is left out.
pub fn register(json: &str, cx: &mut App) -> anyhow::Result<Vec<String>> {
    let themes = parse_with_raw(json).context("the themes could not be read")?;
    let library = library(cx);
    let mut added = Vec::new();
    for (config, extras, raw) in themes {
        let name = config.name.to_string();
        if library.themes.contains_key(&name) {
            continue;
        }
        library.themes.insert(name.clone(), Entry { config: Rc::new(config), extras, source: Source::App, raw: Some(raw) });
        added.push(name);
    }
    Ok(added)
}

/// Every theme the app can use, by name.
pub fn available(cx: &App) -> Vec<ThemeInfo> {
    match cx.try_global::<Library>() {
        Some(library) => library
            .themes
            .iter()
            .map(|(name, entry)| ThemeInfo { name: name.clone(), dark: entry.config.mode.is_dark(), source: entry.source.clone() })
            .collect(),
        None => {
            let mut themes: Vec<ThemeInfo> = ThemeRegistry::global(cx)
                .themes()
                .values()
                .map(|config| ThemeInfo { name: config.name.to_string(), dark: config.mode.is_dark(), source: Source::BuiltIn })
                .collect();
            themes.sort_by(|a, b| a.name.cmp(&b.name));
            themes
        }
    }
}

/// What was wrong with the files in the themes folder when it was last read.
pub fn problems(cx: &App) -> Vec<Problem> {
    cx.try_global::<Library>().map(|library| library.problems.clone()).unwrap_or_default()
}

/// The name of the theme in use for light mode, or for dark mode.
pub fn selected(dark: bool, cx: &App) -> String {
    let theme = Theme::global(cx);
    if dark { theme.dark_theme.name.to_string() } else { theme.light_theme.name.to_string() }
}

/// What only Orba reads in the theme showing now, if it says anything.
pub fn extras(cx: &App) -> Option<&Extras> {
    let theme = Theme::global(cx);
    let name = if theme.mode.is_dark() { &theme.dark_theme.name } else { &theme.light_theme.name };
    cx.try_global::<Library>()?.themes.get(name.as_ref()).map(|entry| &entry.extras)
}

/// Uses the named theme for the mode it was written for, now and from now
/// on. A dark theme replaces the dark look and leaves the light one alone,
/// and the other way round.
pub fn select(name: &str, cx: &mut App) -> anyhow::Result<()> {
    use_theme(name, cx)?;
    let dark = available(cx).iter().any(|theme| theme.name == name && theme.dark);
    if let Some(settings) = cx.try_global::<AppSettings>() {
        settings.0.set(if dark { DARK_THEME_SETTING } else { LIGHT_THEME_SETTING }, &name)?;
    }
    Ok(())
}

/// Uses a theme for its mode without saving it as the user's choice: how
/// an app's [default themes](crate::Orba::default_themes) are applied.
pub fn use_default(name: &str, cx: &mut App) -> anyhow::Result<()> {
    use_theme(name, cx)?;
    let dark = library(cx).themes.get(name).is_some_and(|entry| entry.config.mode.is_dark());
    library(cx).defaults[dark as usize] = Some(name.to_owned());
    Ok(())
}

fn use_theme(name: &str, cx: &mut App) -> anyhow::Result<()> {
    let Some(config) = library(cx).themes.get(name).map(|entry| entry.config.clone()) else {
        bail!("there is no theme called `{name}`");
    };
    show(config, cx);
    Ok(())
}

/// Puts a theme in the place of its mode's, and redraws.
fn show(config: Rc<ThemeConfig>, cx: &mut App) {
    Theme::update(cx, |theme| {
        if config.mode.is_dark() {
            theme.dark_theme = config.clone();
        } else {
            theme.light_theme = config.clone();
        }
    });
    // Redraw in the mode already showing, which now may use the new theme.
    let mode = cx.theme().mode;
    Theme::change(mode, None, cx);
}

/// For each mode, uses the theme the user chose, else the app's default,
/// else GPUI Kit's: after the folder is read, a theme of the user's that
/// was edited shows the edit and one that was deleted gives way.
fn use_wanted(cx: &mut App) {
    let saved = |key: &str, cx: &App| cx.try_global::<AppSettings>().and_then(|settings| settings.0.get::<String>(key).ok().flatten());
    for dark in [false, true] {
        if library(cx).previewing == Some(dark) {
            continue;
        }
        let library = cx.global::<Library>();
        let built_in = ThemeRegistry::global(cx).default_themes().get(if dark { &ThemeMode::Dark } else { &ThemeMode::Light }).map(|config| config.name.to_string());
        let wanted = [saved(if dark { DARK_THEME_SETTING } else { LIGHT_THEME_SETTING }, cx), library.defaults[dark as usize].clone(), built_in]
            .into_iter()
            .flatten()
            .find(|name| library.themes.get(name).is_some_and(|entry| entry.config.mode.is_dark() == dark));
        let Some(config) = wanted.and_then(|name| library.themes.get(&name)).map(|entry| entry.config.clone()) else { continue };
        let showing = if dark { Theme::global(cx).dark_theme.clone() } else { Theme::global(cx).light_theme.clone() };
        if !Rc::ptr_eq(&showing, &config) {
            show(config, cx);
        }
    }
}

/// Puts back what the user chose last time: their themes, and light or
/// dark if they fixed one. Following the system starts when a window opens.
/// Orba does this as the app starts; a test that sets up an app by hand
/// calls it after giving the app its settings.
pub fn apply_saved(cx: &mut App) {
    use_wanted(cx);
    match appearance(cx) {
        Appearance::System => {}
        fixed => apply(fixed, None, cx),
    }
}

// The themes folder.

/// The themes folder every Orba app on this computer shares, which apps
/// use unless told otherwise ([`Orba::themes_folder`](crate::Orba::themes_folder)):
/// `Orba/themes` in the user's application data (on macOS,
/// `~/Library/Application Support/Orba/themes`).
pub fn shared_folder() -> Option<PathBuf> {
    orba_data::app_data_dir("Orba").ok().map(|folder| folder.join("themes"))
}

/// The themes folder in use, if there is one.
pub fn folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Library>().and_then(|library| library.folder.clone())
}

/// Reads the themes in `folder`, making it if it is not there, and watches
/// it from then on. Orba does this as the app starts, with
/// [`shared_folder`], so the first read is done at once (the files are
/// small) and the user's theme is there before the window opens; later
/// reads are done away from the window.
pub fn use_folder(folder: PathBuf, cx: &mut App) {
    let _ = std::fs::create_dir_all(&folder);
    // The system may report the folder under another name (/private/tmp).
    let folder = folder.canonicalize().unwrap_or(folder);
    library(cx).folder = Some(folder.clone());
    take_folder(read_folder(&folder), cx);
    match crate::files::watch(&folder, cx, |_, cx| reload(cx).detach()) {
        Ok(watch) => library(cx).watch = Some(watch),
        Err(error) => eprintln!("orba: the themes folder is not watched for changes: {error:#}"),
    }
}

/// Reads the themes folder again, away from the window. Orba does this
/// when a file in it changes.
pub fn reload(cx: &mut App) -> Task<()> {
    let Some(folder) = folder(cx) else { return Task::ready(()) };
    cx.spawn(async move |cx| {
        let files = cx.background_executor().spawn(async move { read_folder(&folder) }).await;
        cx.update(|cx| take_folder(files, cx));
    })
}

/// The theme files in a folder, with their text or why they could not be read.
fn read_folder(folder: &Path) -> Vec<(PathBuf, Result<String, String>)> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        // Hidden files, such as a save's temporary file, are not themes.
        .filter(|path| !path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with('.')))
        .collect();
    paths.sort();
    paths.into_iter().map(|path| (path.clone(), std::fs::read_to_string(&path).map_err(|error| error.to_string()))).collect()
}

/// Replaces the themes from the folder with those just read.
fn take_folder(files: Vec<(PathBuf, Result<String, String>)>, cx: &mut App) {
    let library = library(cx);
    library.themes.retain(|_, entry| !matches!(entry.source, Source::Folder(_)));
    let mut problems = Vec::new();
    for (path, text) in files {
        let themes = match text.map_err(|error| anyhow!(error)).and_then(|text| parse_with_raw(&text)) {
            Ok(themes) => themes,
            Err(error) => {
                problems.push(Problem { path, message: format!("{error:#}") });
                continue;
            }
        };
        for (config, extras, raw) in themes {
            let name = config.name.to_string();
            if let Some(taken) = library.themes.get(&name) {
                let message = match &taken.source {
                    Source::Folder(other) => crate::t!("orba.themes.problem_twice", name = name, file = file_name(other)),
                    _ => crate::t!("orba.themes.problem_taken", name = name),
                };
                problems.push(Problem { path: path.clone(), message: message.to_string() });
                continue;
            }
            let unreadable = unreadable_colours(&config);
            if !unreadable.is_empty() {
                let message = crate::t!("orba.themes.problem_colours", name = name, colours = unreadable.join(", "));
                problems.push(Problem { path: path.clone(), message: message.to_string() });
            }
            library.themes.insert(name, Entry { config: Rc::new(config), extras, source: Source::Folder(path.clone()), raw: Some(raw) });
        }
    }
    for problem in &problems {
        eprintln!("orba: {}: {}", problem.path.display(), problem.message);
    }
    library.problems = problems;
    use_wanted(cx);
    cx.refresh_windows();
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The Zed themes found by [`look_for_zed_themes`], or `None` before
/// they have been looked for.
pub fn zed_themes(cx: &App) -> Option<Vec<ZedThemes>> {
    cx.try_global::<Library>().and_then(|library| library.zed.clone())
}

/// Looks for Zed themes in `folders` (usually [`zed_folders`]) away from
/// the window, for [`zed_themes`] to list. The Themes page of settings does
/// this the first time it is opened.
pub fn look_for_zed_themes(folders: Vec<PathBuf>, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        let found = cx.background_executor().spawn(async move { find_zed_themes(&folders) }).await;
        cx.update(|cx| {
            library(cx).zed = Some(found);
            cx.refresh_windows();
        });
    })
}

// Sharing: export, import, save, delete.

/// Takes out what serialising a theme writes but says nothing: empty
/// values, and `is_default`, which marks GPUI Kit's own two themes and
/// must not travel with a copy of one.
fn tidy(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, value| !value.is_null() && key != "is_default");
            map.values_mut().for_each(tidy);
            map.retain(|_, value| !matches!(value, Value::Object(inner) if inner.is_empty()));
        }
        Value::Array(items) => items.iter_mut().for_each(tidy),
        _ => {}
    }
}

/// A theme as the JSON object a theme file lists.
fn theme_json(config: &ThemeConfig, extras: &Extras) -> anyhow::Result<Value> {
    let mut theme = for_file(serde_json::to_value(config)?);
    tidy(&mut theme);
    if *extras != Extras::default() {
        theme["orba"] = serde_json::to_value(extras)?;
    }
    Ok(theme)
}

/// A theme as a file lists it: as its own file wrote it where there is one,
/// so nothing GPUI Kit left out is lost on the way through.
fn entry_json(entry: &Entry) -> anyhow::Result<Value> {
    match &entry.raw {
        Some(raw) => {
            let mut theme = raw.clone();
            tidy(&mut theme);
            Ok(theme)
        }
        None => theme_json(&entry.config, &entry.extras),
    }
}

/// A theme file holding `themes`.
fn file_json(name: &str, themes: Vec<Value>) -> Value {
    json!({ "$schema": SCHEMA_URL, "name": name, "themes": themes })
}

/// A theme as the text of a file of its own, to send to someone or keep:
/// any Orba app can import it, and anything that reads GPUI Kit themes can
/// read it.
pub fn export(name: &str, cx: &App) -> anyhow::Result<String> {
    let library = cx.try_global::<Library>();
    let theme = match library.and_then(|library| library.themes.get(name)) {
        Some(entry) => entry_json(entry)?,
        // Before anything was added, only GPUI Kit's own are there.
        None => {
            let config = ThemeRegistry::global(cx).themes().get(name).cloned().with_context(|| format!("there is no theme called `{name}`"))?;
            theme_json(&config, &Extras::default())?
        }
    };
    Ok(serde_json::to_string_pretty(&file_json(name, vec![theme]))?)
}

/// What a theme file name could be for a theme called `name`.
fn file_stem(name: &str) -> String {
    let stem: String = name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let stem = stem.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    if stem.is_empty() { "theme".to_owned() } else { stem }
}

/// A file in `folder` named after `name` that is not there yet.
fn new_file(folder: &Path, name: &str) -> PathBuf {
    let stem = file_stem(name);
    (1..).map(|n| folder.join(if n == 1 { format!("{stem}.json") } else { format!("{stem}-{n}.json") })).find(|path| !path.exists()).expect("some name is free")
}

/// Whether `name` belongs to a theme that comes with the app, which a
/// theme of the user's may not take; and if it is a theme of the user's,
/// the file it is in.
fn owner(name: &str, cx: &App) -> Option<Source> {
    cx.try_global::<Library>()?.themes.get(name).map(|entry| entry.source.clone())
}

fn folder_or_error(cx: &App) -> anyhow::Result<PathBuf> {
    folder(cx).ok_or_else(|| anyhow!(crate::locale::t("orba.themes.no_folder").to_string()))
}

/// Puts a copy of a theme file into the themes folder, so this app and
/// every other Orba app can use its themes. A Zed theme file is turned
/// into an Orba one first ([`from_zed`]). A file whose themes are already
/// in the folder replaces the file they are in, so importing a newer copy
/// updates them. Returns the names of the themes.
pub fn import(path: PathBuf, cx: &mut App) -> Task<anyhow::Result<Vec<String>>> {
    let folder = match folder_or_error(cx) {
        Ok(folder) => folder,
        Err(error) => return Task::ready(Err(error)),
    };
    cx.spawn(async move |cx| {
        let read = cx.background_executor().spawn(async move {
            let text = std::fs::read_to_string(&path)?;
            let text = if zed::is_zed(&text) { zed::from_zed(&text)? } else { text };
            let names: Vec<String> = parse(&text)?.into_iter().map(|(config, _)| config.name.to_string()).collect();
            // The file is named after the family when it has a name.
            let family = serde_json::from_str::<Value>(&text).ok().and_then(|file| file["name"].as_str().map(str::to_owned)).filter(|name| !name.trim().is_empty());
            anyhow::Ok((text, names, family))
        });
        let (text, names, family) = read.await?;
        let target = cx.update(|cx| -> anyhow::Result<PathBuf> {
            let mut replaces = None;
            for name in &names {
                match owner(name, cx) {
                    Some(Source::Folder(path)) => replaces = Some(path),
                    Some(_) => bail!(crate::t!("orba.themes.taken", name = name).to_string()),
                    None => {}
                }
            }
            Ok(replaces.unwrap_or_else(|| new_file(&folder, family.as_deref().or(names.first().map(String::as_str)).unwrap_or("theme"))))
        })?;
        cx.background_executor().spawn(async move { crate::files::write_atomically(&target, text) }).await?;
        cx.update(reload).await;
        Ok(names)
    })
}

/// Saves a theme into the themes folder, as the theme editor does: `theme`
/// is one theme as a file lists it. A theme of the user's with the same
/// name is replaced where it is; a new one gets a file of its own. The
/// name may not be one of the themes that come with the app.
pub fn save(theme: Value, cx: &mut App) -> Task<anyhow::Result<String>> {
    let checked = (|| {
        let folder = folder_or_error(cx)?;
        let (config, _) = parse(&file_json("", vec![theme.clone()]).to_string())?.pop().context("there is no theme")?;
        let name = config.name.to_string();
        let path = match owner(&name, cx) {
            Some(Source::Folder(path)) => path,
            Some(_) => bail!(crate::t!("orba.themes.taken", name = name).to_string()),
            None => new_file(&folder, &name),
        };
        Ok((name, path))
    })();
    let (name, path) = match checked {
        Ok(checked) => checked,
        Err(error) => return Task::ready(Err(error)),
    };
    let wanted = name.clone();
    cx.spawn(async move |cx| {
        cx.background_executor().spawn(async move { rewrite(&path, &wanted, Some(theme)) }).await?;
        cx.update(reload).await;
        Ok(name)
    })
}

/// Deletes one of the user's themes from the themes folder: its file, or
/// the theme from its file if the file holds others too.
pub fn delete(name: &str, cx: &mut App) -> Task<anyhow::Result<()>> {
    let Some(Source::Folder(path)) = owner(name, cx) else {
        return Task::ready(Err(anyhow!("`{name}` is not a theme of the user's")));
    };
    let name = name.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor().spawn(async move { rewrite(&path, &name, None) }).await?;
        cx.update(reload).await;
        Ok(())
    })
}

/// Puts `theme` in the file at `path` in place of the theme called `name`,
/// or adds it; with no theme, takes that theme out, and the file with it if
/// nothing is left.
fn rewrite(path: &Path, name: &str, theme: Option<Value>) -> anyhow::Result<()> {
    let mut file: Value = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => file_json(theme.as_ref().and_then(|theme| theme["name"].as_str()).unwrap_or(name), Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let themes = file.get_mut("themes").and_then(Value::as_array_mut).context("the file has no list of `themes`")?;
    let at = themes.iter().position(|theme| theme["name"].as_str() == Some(name));
    match (theme, at) {
        (Some(theme), Some(at)) => themes[at] = theme,
        (Some(theme), None) => themes.push(theme),
        (None, Some(at)) => {
            themes.remove(at);
        }
        (None, None) => return Ok(()),
    }
    if themes.is_empty() {
        std::fs::remove_file(path)?;
    } else {
        crate::files::write_atomically(path, serde_json::to_string_pretty(&file)?)?;
    }
    Ok(())
}

/// One theme as a file lists it, to start a new theme from in the editor.
pub(crate) fn theme_value(name: &str, cx: &App) -> Option<(Value, ThemeMode)> {
    let entry = cx.try_global::<Library>()?.themes.get(name)?;
    Some((entry_json(entry).ok()?, entry.config.mode))
}

/// Shows a theme being edited in the place of its mode's, until
/// [`end_preview`]; a reload of the folder leaves it alone meanwhile.
pub(crate) fn preview(theme: &Value, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
    let (config, _) = parse(&file_json("", vec![theme.clone()]).to_string())?.pop().context("there is no theme")?;
    let dark = config.mode.is_dark();
    library(cx).previewing = Some(dark);
    show(Rc::new(config), cx);
    // Shown in its own mode, so it can be seen whatever the app was in.
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
    Ok(())
}

/// Stops showing a theme being edited, and puts back the user's themes
/// and appearance.
pub(crate) fn end_preview(window: &mut Window, cx: &mut App) {
    library(cx).previewing = None;
    use_wanted(cx);
    apply(appearance(cx), Some(window), cx);
}

/// The JSON Schema of theme files: GPUI Kit's format with Orba's
/// [`Extras`] under `"orba"`. Published at [`SCHEMA_URL`].
pub fn schema() -> String {
    let mut schema = serde_json::to_value(schemars::schema_for!(ThemeSet)).expect("a schema is JSON");
    let mut extras = serde_json::to_value(schemars::schema_for!(Extras)).expect("a schema is JSON");
    // Extras' own definitions (Density, LookSizes) join the file's.
    if let (Some(Value::Object(theirs)), Some(Value::Object(ours))) = (extras.as_object_mut().and_then(|extras| extras.remove("$defs")), schema.get_mut("$defs")) {
        ours.extend(theirs);
    }
    if let Some(extras) = extras.as_object_mut() {
        extras.remove("$schema");
        extras.remove("title");
    }
    schema["$defs"]["OrbaExtras"] = extras;
    // Files name the editor's colours as Zed does, whatever this build of
    // GPUI Kit calls them (the published schema is made with `code`, where
    // GPUI Kit also lists the status colours).
    if let Some(properties) = schema["$defs"]["HighlightThemeStyle"]["properties"].as_object_mut() {
        for (dots, underscores) in EDITOR_NAMES {
            if let Some(property) = properties.remove(underscores) {
                properties.entry(dots.to_owned()).or_insert(property);
            }
        }
    }
    schema["$defs"]["ThemeConfig"]["properties"]["orba"] = json!({ "$ref": "#/$defs/OrbaExtras", "description": "What only Orba reads: the density the app starts in with this theme, and sizes of Orba's own parts." });
    schema["properties"]["$schema"] = json!({ "type": "string" });
    schema["$id"] = json!(SCHEMA_URL);
    schema["title"] = json!("Orba theme file");
    serde_json::to_string_pretty(&schema).expect("a schema is JSON") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_made_from_theme_names() {
        assert_eq!(file_stem("Ocean Dark"), "ocean-dark");
        assert_eq!(file_stem("  Très  Bien!! "), "très-bien");
        assert_eq!(file_stem("***"), "theme");
    }

    #[test]
    fn a_file_without_themes_or_names_is_refused() {
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"name": "x"}"#).is_err());
        assert!(parse(r#"{"themes": [{"mode": "dark"}]}"#).is_err());
        let read = parse(r#"{"themes": [{"name": "A", "mode": "dark", "orba": {"density": "compact", "look": {"sidebar_width": 240}}}]}"#).unwrap();
        assert_eq!(read[0].1.density, Some(Density::Compact));
        assert_eq!(read[0].1.look.sidebar_width, Some(240.));
    }

    #[test]
    fn tidying_takes_out_empty_values() {
        let mut value = json!({ "name": "A", "is_default": false, "radius": null, "colors": { "border": null }, "highlight": { "x": null } });
        tidy(&mut value);
        assert_eq!(value, json!({ "name": "A" }));
    }
}
