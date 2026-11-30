//! What an app remembers between runs without being asked: where its
//! window was, how wide a side panel was dragged, which tabs were open.
//!
//! This is not for preferences the user sets on purpose; those are
//! [`Setting`](crate::settings::Setting)s and appear on the settings
//! page. What is remembered here is never shown, changes without the
//! window being redrawn, and is written to disk a moment after the last
//! change, so dragging a divider does not write on every pixel.
//!
//! Orba itself remembers the main window's size and place, the shell's
//! last page and whether its sidebar was hidden. An app remembers more
//! with [`recall`] and [`remember`]:
//!
//! ```
//! use orba::kit::*;
//!
//! struct Workspace {
//!     open: Vec<String>,
//! }
//!
//! impl Workspace {
//!     fn new(cx: &mut Context<Self>) -> Self {
//!         // What was open last time, or nothing the first time.
//!         Self { open: orba::memory::recall("workspace.open", cx).unwrap_or_default() }
//!     }
//!
//!     fn open(&mut self, name: String, cx: &mut Context<Self>) {
//!         self.open.push(name);
//!         orba::memory::remember("workspace.open", &self.open, cx);
//!         cx.notify();
//!     }
//! }
//! ```
//!
//! Things are kept in the app's settings store, which
//! [`Orba::local_data`](crate::Orba::local_data) sets up. Without one they
//! last until the app quits.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::resizable::{ResizablePanelEvent, ResizableState};
use gpui_kit::{App, AppContext as _, Bounds, Context, Entity, Global, Pixels, Subscription, Task, Window, WindowBounds, point, px, size};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::models::AppSettings;

/// How long after the last change things are written to disk.
const WRITE_AFTER: Duration = Duration::from_millis(400);

/// Everything remembered or recalled this session, and what of it has
/// not been written yet.
#[derive(Default)]
struct Memory {
    values: HashMap<String, serde_json::Value>,
    unwritten: Vec<String>,
    _write: Option<Task<()>>,
    /// Keeps the watch on the main window alive.
    _window: Option<Entity<WindowWatch>>,
}

impl Global for Memory {}

/// Remembered things are kept apart from the app's settings.
fn stored_as(key: &str) -> String {
    format!("memory.{key}")
}

/// What was remembered under `key`, if anything was and it still has the
/// shape asked for. A value saved by an older version of the app in
/// another shape reads as nothing, not as an error.
pub fn recall<T: DeserializeOwned>(key: &str, cx: &App) -> Option<T> {
    let value = match cx.try_global::<Memory>().and_then(|memory| memory.values.get(key)) {
        Some(value) => value.clone(),
        None => cx.try_global::<AppSettings>()?.0.get::<serde_json::Value>(&stored_as(key)).ok().flatten()?,
    };
    serde_json::from_value(value).ok()
}

/// Remembers a value under `key`. It can be recalled at once; it reaches
/// the disk a moment later, or when the app quits. Start keys with the
/// part of the app they belong to, such as `workspace.open`.
pub fn remember<T: Serialize>(key: &str, value: &T, cx: &mut App) {
    let Ok(value) = serde_json::to_value(value) else { return };
    let memory = cx.default_global::<Memory>();
    if memory.values.get(key) == Some(&value) {
        return;
    }
    memory.values.insert(key.to_string(), value);
    if !memory.unwritten.iter().any(|unwritten| unwritten == key) {
        memory.unwritten.push(key.to_string());
    }
    // Each change puts the write off again, so a run of changes is one write.
    let write = cx.spawn(async move |cx| {
        cx.background_executor().timer(WRITE_AFTER).await;
        let _ = cx.update(flush);
    });
    cx.global_mut::<Memory>()._write = Some(write);
}

/// What was remembered about one item of many, such as the tab last shown
/// for one request among thousands. See [`remember_for`].
pub fn recall_for<T: DeserializeOwned>(key: &str, item: &str, cx: &App) -> Option<T> {
    let kept: Vec<(String, serde_json::Value)> = recall(key, cx)?;
    let value = kept.into_iter().find(|(id, _)| id == item)?.1;
    serde_json::from_value(value).ok()
}

/// Remembers something about one item of many, keeping it for only the
/// `limit` items most lately remembered, so the store does not grow for
/// ever as items come and go. `item` is the item's id.
///
/// ```
/// # use orba::kit::*;
/// # fn show(request: &str, tab: usize, cx: &mut App) {
/// // The tab each request was left on, for the last 200 requests.
/// orba::memory::remember_for("request.tab", request, &tab, 200, cx);
/// let back: Option<usize> = orba::memory::recall_for("request.tab", request, cx);
/// # }
/// ```
pub fn remember_for<T: Serialize>(key: &str, item: &str, value: &T, limit: usize, cx: &mut App) {
    let Ok(value) = serde_json::to_value(value) else { return };
    let mut kept: Vec<(String, serde_json::Value)> = recall(key, cx).unwrap_or_default();
    kept.retain(|(id, _)| id != item);
    // Most lately remembered first, so the oldest fall off the end.
    kept.insert(0, (item.to_string(), value));
    kept.truncate(limit.max(1));
    remember(key, &kept, cx);
}

/// Forgets everything remembered under keys that start with `prefix`:
/// what was kept beside a record the user deleted, such as
/// `forget_prefix("workspace.tabs.7.", cx)`. End the prefix with a `.`
/// so that record 70 is left alone.
pub fn forget_prefix(prefix: &str, cx: &mut App) {
    let memory = cx.default_global::<Memory>();
    memory.values.retain(|key, _| !key.starts_with(prefix));
    memory.unwritten.retain(|key| !key.starts_with(prefix));
    if let Some(settings) = cx.try_global::<AppSettings>() {
        for key in settings.0.keys(&stored_as(prefix)).unwrap_or_default() {
            let _ = settings.0.remove(&key);
        }
    }
}

/// Forgets what was remembered under `key`.
pub fn forget(key: &str, cx: &mut App) {
    let memory = cx.default_global::<Memory>();
    memory.values.remove(key);
    memory.unwritten.retain(|unwritten| unwritten != key);
    if let Some(settings) = cx.try_global::<AppSettings>() {
        let _ = settings.0.remove(&stored_as(key));
    }
}

/// Writes what has been remembered to disk now. Orba calls this a moment
/// after each change and when the app quits; a test calls it to check
/// what was kept.
pub fn flush(cx: &mut App) {
    let Some(memory) = cx.try_global::<Memory>() else { return };
    let pending: Vec<(String, serde_json::Value)> = memory.unwritten.iter().filter_map(|key| Some((key.clone(), memory.values.get(key)?.clone()))).collect();
    if let Some(settings) = cx.try_global::<AppSettings>() {
        for (key, value) in &pending {
            if let Err(error) = settings.0.set(&stored_as(key), value) {
                eprintln!("orba: `{key}` was not remembered: {error:#}");
            }
        }
    }
    let memory = cx.global_mut::<Memory>();
    memory.unwritten.clear();
    memory._write = None;
}

/// Writes what is unwritten when the app quits.
pub(crate) fn init(cx: &mut App) {
    cx.on_app_quit(|cx| {
        flush(cx);
        async {}
    })
    .detach();
}

/// The sizes of the panes of a split view, remembered. Make one when the
/// view is made, give its state to the split, and start each pane at the
/// size it had last time:
///
/// ```
/// use orba::kit::*;
/// use orba::memory::Split;
/// use orba::ui::{h_resizable, resizable_panel};
///
/// struct Mail {
///     split: Split,
/// }
///
/// impl Mail {
///     fn new(cx: &mut Context<Self>) -> Self {
///         Self { split: Split::new("mail.split", cx) }
///     }
/// }
///
/// impl Render for Mail {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         h_resizable("mail-split")
///             .with_state(self.split.state())
///             // 260 the first time; afterwards wherever it was dragged to.
///             .child(resizable_panel().size(self.split.size(0, px(260.))).child("Folders"))
///             .child(resizable_panel().child("Messages"))
///     }
/// }
/// ```
pub struct Split {
    state: Entity<ResizableState>,
    saved: Vec<f32>,
    _resized: Subscription,
}

impl Split {
    /// `key` names the split, such as `mail.split`.
    pub fn new<V: 'static>(key: impl Into<String>, cx: &mut Context<V>) -> Self {
        let key = key.into();
        let saved: Vec<f32> = recall(&key, cx).unwrap_or_default();
        let state = cx.new(|_| ResizableState::default());
        let resized = cx.subscribe(&state, move |_, state, _: &ResizablePanelEvent, cx| {
            let sizes: Vec<f32> = state.read(cx).sizes().iter().map(|size| f32::from(*size)).collect();
            remember(&key, &sizes, cx);
        });
        Self { state, saved, _resized: resized }
    }

    /// The state to give the split: `h_resizable(id).with_state(split.state())`.
    pub fn state(&self) -> &Entity<ResizableState> {
        &self.state
    }

    /// The size the pane at `index` had last time, if it was ever dragged.
    pub fn saved(&self, index: usize) -> Option<Pixels> {
        self.saved.get(index).copied().filter(|size| *size >= 1.0).map(px)
    }

    /// The size the pane at `index` had last time, or `default` if it has
    /// never been dragged. Panes are counted from zero.
    pub fn size(&self, index: usize, default: Pixels) -> Pixels {
        self.saved.get(index).copied().filter(|size| *size >= 1.0).map(px).unwrap_or(default)
    }
}

/// Where the main window was, as kept in settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedWindow {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// `windowed`, `maximized` or `fullscreen`.
    state: SavedState,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedState {
    Windowed,
    Maximized,
    Fullscreen,
}

const WINDOW: &str = "orba.window";

impl SavedWindow {
    fn of(bounds: WindowBounds) -> Self {
        let (state, bounds) = match bounds {
            WindowBounds::Windowed(bounds) => (SavedState::Windowed, bounds),
            WindowBounds::Maximized(bounds) => (SavedState::Maximized, bounds),
            WindowBounds::Fullscreen(bounds) => (SavedState::Fullscreen, bounds),
        };
        Self { x: bounds.origin.x.into(), y: bounds.origin.y.into(), width: bounds.size.width.into(), height: bounds.size.height.into(), state }
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.width), px(self.height)))
    }

    fn window_bounds(self) -> WindowBounds {
        match self.state {
            SavedState::Windowed => WindowBounds::Windowed(self.bounds()),
            SavedState::Maximized => WindowBounds::Maximized(self.bounds()),
            SavedState::Fullscreen => WindowBounds::Fullscreen(self.bounds()),
        }
    }

    /// Whether enough of the window would be on one of these screens to
    /// find and drag it. A window last seen on a screen that has since
    /// been unplugged must not open where nobody can reach it.
    fn reachable_on(self, screens: &[Bounds<Pixels>]) -> bool {
        let window = self.bounds();
        // Too small to be a real window: a damaged or hand-edited value.
        if self.width < 200.0 || self.height < 120.0 {
            return false;
        }
        screens.iter().any(|screen| {
            let shared = window.intersect(screen);
            f32::from(shared.size.width) >= 120.0 && f32::from(shared.size.height) >= 60.0
        })
    }
}

/// Where to open the main window: where it was, if that is still on a
/// screen. `None` leaves the choice to the system.
pub(crate) fn window_bounds(cx: &App) -> Option<WindowBounds> {
    let saved: SavedWindow = recall(WINDOW, cx)?;
    let screens: Vec<Bounds<Pixels>> = cx.displays().iter().map(|display| display.bounds()).collect();
    saved.reachable_on(&screens).then(|| saved.window_bounds())
}

/// Watches a window so its size and place are remembered.
struct WindowWatch {
    _moved: Subscription,
}

/// Remembers this window's size and place from now on. Orba calls it for
/// the app's main window.
pub(crate) fn watch_window(window: &mut Window, cx: &mut App) {
    let watch = cx.new(|cx| WindowWatch {
        _moved: cx.observe_window_bounds(window, |_, window, cx| {
            let now = SavedWindow::of(window.window_bounds());
            let saved = match now.state {
                // A window is opened at the size of its content, but
                // reports its size with its title bar. Kept as reported,
                // it would open a title bar taller each time.
                SavedState::Windowed => {
                    let content = window.viewport_size();
                    SavedWindow { width: content.width.into(), height: content.height.into(), ..now }
                }
                // Maximized or full screen, what is worth keeping is the
                // size to go back to, which is the one already kept.
                state => SavedWindow { state, ..recall(WINDOW, cx).unwrap_or(now) },
            };
            remember(WINDOW, &saved, cx);
        }),
    });
    cx.default_global::<Memory>()._window = Some(watch);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(x: f32, y: f32, width: f32, height: f32) -> SavedWindow {
        SavedWindow { x, y, width, height, state: SavedState::Windowed }
    }

    #[test]
    fn a_window_is_reopened_where_it_was_only_if_that_is_still_on_a_screen() {
        let laptop = Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(900.)));
        let second = Bounds::new(point(px(1440.), px(0.)), size(px(1920.), px(1080.)));
        // On the laptop's screen.
        assert!(saved(100., 80., 1000., 700.).reachable_on(&[laptop]));
        // On a second screen that is still there, and not once it is unplugged.
        assert!(saved(1600., 100., 1000., 700.).reachable_on(&[laptop, second]));
        assert!(!saved(1600., 100., 1000., 700.).reachable_on(&[laptop]));
        // Hanging off the edge with too little left to grab.
        assert!(!saved(1400., 880., 1000., 700.).reachable_on(&[laptop]));
        // A value too small to be a window.
        assert!(!saved(10., 10., 40., 20.).reachable_on(&[laptop]));
        // It round-trips through what is stored.
        let window = saved(100., 80., 1000., 700.);
        assert_eq!(SavedWindow::of(window.window_bounds()), window);
    }
}
