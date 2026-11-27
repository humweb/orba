//! The parts of an app that sit above any one window: where the user is,
//! extra windows, and the menu bar.

use gpui_kit::{Action, App, AppContext as _, Context, Global, KeyBinding, Menu, MenuItem, OsAction, Render, SharedString, TitlebarOptions, Window, WindowOptions, actions};

actions!(
    forge,
    [
        /// Ends the app.
        Quit,
        /// Closes the window in front.
        CloseWindow,
        /// Sends the window in front to the dock or taskbar.
        Minimize,
        /// Opens the app shell's command palette.
        CommandPalette
    ]
);

/// Where the user is in the app: a page of the [`AppShell`](crate::shell::AppShell)
/// and, optionally, what that page should show.
///
/// The shell follows this, so anything can send the user somewhere: a
/// command, a notification, another page.
///
/// ```no_run
/// # fn open(cx: &mut forge::kit::App) {
/// forge::app::navigate("notes", Some("42"), cx);
/// # }
/// ```
///
/// A page that takes a parameter reads it with [`route`] and watches for
/// changes with `cx.observe_global::<Route>(...)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    /// The id the page was added to the shell with.
    pub page: SharedString,
    /// What the page should show, such as a record's id. `None` when the
    /// user came by the sidebar.
    pub param: Option<SharedString>,
}

impl Global for Route {}

/// Sends the user to a page, with something for it to show if wanted.
pub fn navigate(page: impl Into<SharedString>, param: Option<&str>, cx: &mut App) {
    cx.set_global(Route { page: page.into(), param: param.map(|param| param.to_owned().into()) });
}

/// Where the user is now.
pub fn route(cx: &App) -> Route {
    cx.try_global::<Route>().cloned().unwrap_or_default()
}

/// Opens another window showing the view `build` returns: a second
/// document, an inspector, a detached log. The window follows the app's
/// light or dark setting like the first.
pub fn open_window<V, F>(title: impl Into<SharedString>, cx: &mut App, build: F) -> anyhow::Result<gpui_kit::AnyWindowHandle>
where
    V: Render + 'static,
    F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
{
    let options = WindowOptions { titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }), ..Default::default() };
    let (window, _) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))?;
    let _ = window.update(cx, |_, window, cx| crate::theme::follow_system(window, cx));
    Ok(window)
}

/// The menus every app starts with: one named after the app, with the
/// command palette and Quit; Edit, with the usual text commands; and Window.
pub fn default_menus(app_name: impl Into<SharedString>) -> Vec<Menu> {
    use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    let app_name = app_name.into();
    vec![
        Menu::new(app_name.clone()).items([
            MenuItem::action("Command Palette\u{2026}", CommandPalette),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {app_name}"), Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Close Window", CloseWindow)]),
    ]
}

/// A menu item that runs an action of the app's own. Define the action
/// with gpui's `actions!` and handle it with `cx.on_action` or on a view.
pub fn menu_item(name: impl Into<SharedString>, action: impl Action) -> MenuItem {
    MenuItem::action(name, action)
}

/// Sets up what the menus and shortcuts do. Forge calls this when an app
/// starts; tests that press shortcuts call it themselves.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
    cx.on_action(|_: &Minimize, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
    });
    // Cmd on macOS, Ctrl elsewhere.
    #[cfg(target_os = "macos")]
    let keys = ["cmd-q", "cmd-w", "cmd-m", "cmd-k"];
    #[cfg(not(target_os = "macos"))]
    let keys = ["ctrl-q", "ctrl-w", "ctrl-m", "ctrl-k"];
    cx.bind_keys([
        KeyBinding::new(keys[0], Quit, None),
        KeyBinding::new(keys[1], CloseWindow, None),
        KeyBinding::new(keys[2], Minimize, None),
        KeyBinding::new(keys[3], CommandPalette, None),
    ]);
}

/// A shortcut with the platform's main modifier: Cmd on macOS, Ctrl elsewhere.
pub fn shortcut(key: &str) -> String {
    format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
}
