//! How the app looks: light, dark or following the system, and themes of
//! your own.
//!
//! Every Orba app has a light and a dark look and, unless the user says
//! otherwise, follows the operating system between them. An app adds its
//! own themes as JSON with [`Orba::themes`](crate::Orba::themes); the
//! user picks among them in the settings page, one for light and one for
//! dark.
//!
//! ```
//! const BRAND: &str = r##"{
//!   "name": "Acme",
//!   "themes": [{
//!     "name": "Acme Dark", "mode": "dark", "radius": 4,
//!     "colors": { "background": "#0b1020", "primary.background": "#7c3aed", "primary.foreground": "white" }
//!   }]
//! }"##;
//! // Start in it; the user can still choose another in the settings page.
//! let app = orba::Orba::new("Acme").themes(BRAND).default_themes("Default Light", "Acme Dark");
//! ```
//!
//! Colours are `#RRGGBB`, `#RRGGBBAA`, or a Tailwind name such as
//! `blue-500` or `neutral-800/50`. Anything a theme leaves out keeps the
//! default for its mode.

use anyhow::{Context as _, bail};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, Window};
use serde::{Deserialize, Serialize};

use crate::models::AppSettings;

/// Where the user's choice of [`Appearance`] is stored.
pub const APPEARANCE_SETTING: &str = "orba.theme";
/// Where the name of the theme used in light mode is stored.
pub const LIGHT_THEME_SETTING: &str = "orba.theme.light";
/// Where the name of the theme used in dark mode is stored.
pub const DARK_THEME_SETTING: &str = "orba.theme.dark";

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

/// A theme the app can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    pub name: String,
    /// Whether it is a theme for dark mode.
    pub dark: bool,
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

/// Adds themes from JSON in the format shown in the [module docs](self).
/// Returns the names added. A theme whose name is already taken is left out.
pub fn register(json: &str, cx: &mut App) -> anyhow::Result<Vec<String>> {
    let before: Vec<String> = available(cx).into_iter().map(|theme| theme.name).collect();
    ThemeRegistry::global_mut(cx).load_themes_from_str(json).context("the themes could not be read")?;
    Ok(available(cx).into_iter().map(|theme| theme.name).filter(|name| !before.contains(name)).collect())
}

/// Every theme the app can use, by name.
pub fn available(cx: &App) -> Vec<ThemeInfo> {
    let mut themes: Vec<ThemeInfo> = ThemeRegistry::global(cx)
        .themes()
        .values()
        .map(|config| ThemeInfo { name: config.name.to_string(), dark: config.mode.is_dark() })
        .collect();
    themes.sort_by(|a, b| a.name.cmp(&b.name));
    themes
}

/// The name of the theme in use for light mode, or for dark mode.
pub fn selected(dark: bool, cx: &App) -> String {
    let theme = Theme::global(cx);
    if dark { theme.dark_theme.name.to_string() } else { theme.light_theme.name.to_string() }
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
    use_theme(name, cx)
}

fn use_theme(name: &str, cx: &mut App) -> anyhow::Result<()> {
    let Some(config) = ThemeRegistry::global(cx).themes().get(name).cloned() else {
        bail!("there is no theme called `{name}`");
    };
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
    Ok(())
}

/// Puts back what the user chose last time: their themes, and light or
/// dark if they fixed one. Following the system starts when a window opens.
pub(crate) fn apply_saved(cx: &mut App) {
    let Some(settings) = cx.try_global::<AppSettings>().map(|settings| settings.0.clone()) else { return };
    for key in [LIGHT_THEME_SETTING, DARK_THEME_SETTING] {
        if let Ok(Some(name)) = settings.get::<String>(key) {
            // A theme the app no longer ships is simply not applied.
            let _ = use_theme(&name, cx);
        }
    }
    match appearance(cx) {
        Appearance::System => {}
        fixed => apply(fixed, None, cx),
    }
}
