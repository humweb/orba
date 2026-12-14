//! A menu-bar icon (the tray on Windows) with a menu: ways into the app
//! while its window is hidden or behind others. With the `tray` feature;
//! on Linux showing one does nothing yet.
//!
//! ```no_run
//! use orba::kit::App;
//! use orba::tray::{Tray, TrayEntry};
//!
//! fn show(icon_png: &'static [u8], cx: &mut App) {
//!     Tray::new(icon_png)
//!         .template(true)
//!         .tooltip("Trips")
//!         .entry(TrayEntry::item("open", "Open Trips"))
//!         .entry(TrayEntry::Separator)
//!         .entry(TrayEntry::item("quit", "Quit"))
//!         .on_select(|id, cx| if id == "quit" { cx.quit() })
//!         .show(cx);
//! }
//! ```

use std::rc::Rc;

use gpui_kit::{App, Global};

/// A line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEntry {
    Item { id: String, label: String },
    Separator,
}

impl TrayEntry {
    pub fn item(id: impl Into<String>, label: impl Into<String>) -> Self {
        TrayEntry::Item { id: id.into(), label: label.into() }
    }
}

type OnSelect = Rc<dyn Fn(&str, &mut App)>;

/// The icon and its menu, shown with [`Tray::show`].
pub struct Tray {
    png: &'static [u8],
    template: bool,
    tooltip: Option<String>,
    entries: Vec<TrayEntry>,
    on_select: Option<OnSelect>,
}

impl Tray {
    /// `png`: the icon, square (22 or 44 pixels a side reads well on macOS).
    pub fn new(png: &'static [u8]) -> Self {
        Self { png, template: false, tooltip: None, entries: Vec::new(), on_select: None }
    }

    /// Drawn as a macOS template image: black and clear, tinted to suit
    /// the menu bar, light or dark.
    pub fn template(mut self, template: bool) -> Self {
        self.template = template;
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn entry(mut self, entry: TrayEntry) -> Self {
        self.entries.push(entry);
        self
    }

    /// Called with the id of the entry picked.
    pub fn on_select(mut self, f: impl Fn(&str, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    /// Shows the icon (in place of one shown before).
    pub fn show(self, cx: &mut App) {
        imp::show(self, cx);
    }
}

/// Takes the icon away.
pub fn hide(cx: &mut App) {
    if cx.has_global::<Shown>() {
        cx.remove_global::<Shown>();
    }
}

struct Shown {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    _icon: tray_icon::TrayIcon,
}

impl Global for Shown {}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod imp {
    use futures::StreamExt as _;
    use tray_icon::TrayIconBuilder;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};

    use super::{Shown, Tray, TrayEntry};
    use gpui_kit::App;

    pub(super) fn icon(png: &[u8]) -> anyhow::Result<tray_icon::Icon> {
        let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8();
        let (w, h) = image.dimensions();
        Ok(tray_icon::Icon::from_rgba(image.into_raw(), w, h)?)
    }

    pub fn show(tray: Tray, cx: &mut App) {
        let menu = Menu::new();
        for entry in &tray.entries {
            let added = match entry {
                TrayEntry::Item { id, label } => menu.append(&MenuItem::with_id(id.clone(), label, true, None)),
                TrayEntry::Separator => menu.append(&PredefinedMenuItem::separator()),
            };
            if let Err(error) = added {
                eprintln!("orba: a tray menu entry was left out: {error}");
            }
        }
        let icon = match icon(tray.png) {
            Ok(icon) => icon,
            Err(error) => {
                eprintln!("orba: the tray icon could not be read: {error:#}");
                return;
            }
        };
        let mut builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(true);
        #[cfg(target_os = "macos")]
        {
            builder = builder.with_icon(icon).with_icon_as_template(tray.template);
        }
        #[cfg(not(target_os = "macos"))]
        {
            builder = builder.with_icon(icon);
        }
        if let Some(tip) = &tray.tooltip {
            builder = builder.with_tooltip(tip);
        }
        match builder.build() {
            Ok(built) => cx.set_global(Shown { _icon: built }),
            Err(error) => {
                eprintln!("orba: the tray icon could not be shown: {error}");
                return;
            }
        }
        // Picks arrive on the system's thread; the app hears them on its own.
        let (picked, mut picks) = futures::channel::mpsc::unbounded::<String>();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = picked.unbounded_send(event.id().0.clone());
        }));
        let on_select = tray.on_select;
        cx.spawn(async move |cx| {
            while let Some(id) = picks.next().await {
                if let Some(f) = &on_select {
                    cx.update(|cx| f(&id, cx));
                }
            }
        })
        .detach();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use super::Tray;
    use gpui_kit::App;

    pub fn show(_: Tray, _: &mut App) {}
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
mod tests {
    #[test]
    fn a_png_becomes_the_icon_and_other_bytes_are_refused() {
        let mut png = Vec::new();
        image::RgbaImage::new(22, 22).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(super::imp_icon(&png).is_ok());
        assert!(super::imp_icon(b"not a png").is_err());
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
fn imp_icon(png: &[u8]) -> anyhow::Result<()> {
    imp::icon(png).map(|_| ())
}
