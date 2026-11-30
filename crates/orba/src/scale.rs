//! How big the interface is: text, icons and rows together, as one
//! setting the user can change (Appearance › Interface size in settings,
//! or Cmd-plus, Cmd-minus and Cmd-0 from the View menu).
//!
//! It starts at the size the system asks for where the system says one
//! (the text scaling of Windows and GNOME); macOS has no such setting, so
//! there it starts at 100%. 100% is a little larger than GPUI Kit's own
//! default, about the size of a JetBrains IDE's interface.
//!
//! Everything drawn in rems (the kit's text and icon sizes, `text_sm()`,
//! `size_4()`) follows by itself, and so does everything drawn with
//! [`density::spacing`](crate::density::spacing) and the measurements in
//! [`Look`](crate::look::Look). A view of the app's own that uses a fixed
//! size in pixels for something that should grow multiplies it by
//! [`factor`].

use std::sync::OnceLock;

use gpui_kit::component::Theme;
use gpui_kit::{App, Global, Pixels};

use crate::models::AppSettings;

/// Where the user's choice is stored: a percentage, or nothing to follow
/// the system.
pub const INTERFACE_SIZE_SETTING: &str = "orba.interface_size";

/// The sizes offered, in percent.
pub const SIZES: [u16; 8] = [80, 90, 100, 110, 125, 140, 160, 180];

/// How much bigger than GPUI Kit's own default 100% is.
const BASE: f32 = 1.1;

/// The theme's own text sizes, before the interface size was applied,
/// and what was applied, to tell a change of theme from our own change.
struct Sizes {
    font: Pixels,
    mono: Pixels,
    applied: Option<(Pixels, Pixels)>,
}

impl Global for Sizes {}

/// What the user chose, or `None` to follow the system.
pub fn chosen(cx: &App) -> Option<u16> {
    cx.try_global::<AppSettings>().and_then(|settings| settings.0.get::<u16>(INTERFACE_SIZE_SETTING).ok().flatten())
}

/// The size in use, in percent: the user's choice, else the system's.
pub fn percent(cx: &App) -> u16 {
    chosen(cx).unwrap_or_else(system_percent)
}

/// How much to multiply a size in pixels by: 1.1 at 100%.
pub fn factor(cx: &App) -> f32 {
    percent(cx) as f32 / 100.0 * BASE
}

/// Scales a size in pixels by [`factor`].
pub fn scaled(size: Pixels, cx: &App) -> Pixels {
    size * factor(cx)
}

/// The text size the system asks for, in percent; 100 where it says none.
pub fn system_percent() -> u16 {
    static SYSTEM: OnceLock<u16> = OnceLock::new();
    *SYSTEM.get_or_init(|| read_system().map(|factor| (factor * 100.0).round().clamp(50.0, 300.0) as u16).unwrap_or(100))
}

/// Windows: the Accessibility text size (100 to 225). GNOME: the text
/// scaling factor. macOS has no setting for the size of apps' text.
fn read_system() -> Option<f32> {
    if cfg!(target_os = "windows") {
        let out = std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Accessibility", "/v", "TextScaleFactor"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let hex = text.split_whitespace().last()?.trim_start_matches("0x");
        return u32::from_str_radix(hex, 16).ok().map(|percent| percent as f32 / 100.0);
    }
    if cfg!(target_os = "linux") {
        let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "text-scaling-factor"]).output().ok()?;
        return String::from_utf8_lossy(&out.stdout).trim().parse().ok();
    }
    None
}

/// Changes the interface size and remembers it; `None` follows the system.
pub fn set(percent: Option<u16>, cx: &mut App) {
    if let Some(settings) = cx.try_global::<AppSettings>() {
        let _ = match percent {
            Some(percent) => settings.0.set(INTERFACE_SIZE_SETTING, &percent),
            None => settings.0.remove(INTERFACE_SIZE_SETTING).map(|_| ()),
        };
    } else if let Some(percent) = percent {
        // No settings store: keep it for the session.
        cx.set_global(AppSettings(orba_data::Settings::in_memory()));
        let _ = cx.global::<AppSettings>().0.set(INTERFACE_SIZE_SETTING, &percent);
    }
    apply(cx);
}

/// One size up or down the list of [`SIZES`], as Cmd-plus and Cmd-minus do.
pub fn step(up: bool, cx: &mut App) {
    let now = percent(cx);
    let next = if up { SIZES.iter().copied().find(|size| *size > now) } else { SIZES.iter().rev().copied().find(|size| *size < now) };
    if let Some(next) = next {
        set(Some(next), cx);
    }
}

/// Starts following the theme, so a change of theme keeps the size.
pub(crate) fn init(cx: &mut App) {
    if cx.try_global::<Sizes>().is_some() {
        return;
    }
    let theme = Theme::global(cx);
    cx.set_global(Sizes { font: theme.font_size, mono: theme.mono_font_size, applied: None });
    cx.observe_global::<Theme>(|cx| {
        let theme = Theme::global(cx);
        let now = (theme.font_size, theme.mono_font_size);
        let sizes = cx.global::<Sizes>();
        if sizes.applied != Some(now) {
            // A new theme brought its own sizes: they are the new base.
            let sizes = cx.global_mut::<Sizes>();
            sizes.font = now.0;
            sizes.mono = now.1;
            apply(cx);
        }
    })
    .detach();
    apply(cx);
}

/// Sets the theme's text sizes for the interface size, and redraws.
/// Orba calls this as the app starts and whenever the size or theme
/// changes; a test that opens a window without `Orba::run` calls it.
pub fn apply(cx: &mut App) {
    if cx.try_global::<Sizes>().is_none() {
        return init(cx);
    }
    let factor = factor(cx);
    let (font, mono) = {
        let sizes = cx.global::<Sizes>();
        (sizes.font * factor, sizes.mono * factor)
    };
    cx.global_mut::<Sizes>().applied = Some((font, mono));
    Theme::update(cx, |theme| {
        theme.font_size = font;
        theme.mono_font_size = mono;
    });
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sizes_go_up_in_order_and_include_100() {
        assert!(super::SIZES.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(super::SIZES.contains(&100));
    }
}
