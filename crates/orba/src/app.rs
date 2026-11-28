//! The parts of an app that sit above any one window: where the user is,
//! extra windows, and the menu bar.

use gpui_kit::{Action, App, AppContext as _, Context, Global, KeyBinding, Menu, MenuItem, OsAction, Render, SharedString, TitlebarOptions, Window, WindowOptions, actions};

actions!(
    orba,
    [
        /// Ends the app.
        Quit,
        /// Closes the window in front.
        CloseWindow,
        /// Sends the window in front to the dock or taskbar.
        Minimize,
        /// Opens the app shell's command palette.
        CommandPalette,
        /// Shows the app's name and version in a small window.
        About,
        /// Goes to the app shell's settings page.
        OpenSettings,
        /// Hides the app (macOS).
        Hide,
        /// Hides every other app (macOS).
        HideOthers,
        /// Shows every app again (macOS).
        ShowAll,
        /// Fills the screen with the window in front, or gives it back its size.
        Zoom,
        /// Enters or leaves full screen.
        ToggleFullScreen,
        /// Collapses or expands the app shell's sidebar.
        ToggleSidebar
    ]
);

/// The app's name and version, for the About window.
#[derive(Clone, Debug, Default)]
pub struct AppInfo {
    pub name: SharedString,
    pub version: Option<SharedString>,
}

impl Global for AppInfo {}

/// Where the user is in the app: a page of the [`AppShell`](crate::shell::AppShell)
/// and, optionally, what that page should show.
///
/// The shell follows this, so anything can send the user somewhere: a
/// command, a notification, another page.
///
/// ```no_run
/// # fn open(cx: &mut orba::kit::App) {
/// orba::app::navigate("notes", Some("42"), cx);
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

/// The menus every app starts with, laid out as each platform expects.
///
/// On macOS the first menu is named after the app and holds About,
/// Settings, Services, Hide, Hide Others, Show All and Quit; File, Edit,
/// View, Window and Help follow (macOS adds Enter Full Screen to View). Windows and Linux have no app menu, so
/// Settings and Exit go in File and About in Help.
///
/// To add menus of the app's own, insert them into this list and pass it to
/// [`Orba::menus`](crate::Orba::menus).
pub fn default_menus(app_name: impl Into<SharedString>) -> Vec<Menu> {
    use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    let app_name = app_name.into();
    let mac = cfg!(target_os = "macos");
    let mut menus = Vec::new();
    if mac {
        menus.push(Menu::new(app_name.clone()).items([
            MenuItem::action(format!("About {app_name}"), About),
            MenuItem::separator(),
            MenuItem::action("Settings\u{2026}", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", gpui_kit::SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(format!("Hide {app_name}"), Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {app_name}"), Quit),
        ]));
    }
    let mut file = vec![MenuItem::action("Close Window", CloseWindow)];
    if !mac {
        file.extend([MenuItem::separator(), MenuItem::action("Settings\u{2026}", OpenSettings), MenuItem::separator(), MenuItem::action("Exit", Quit)]);
    }
    menus.push(Menu::new("File").items(file));
    menus.push(Menu::new("Edit").items([
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", Cut, OsAction::Cut),
        MenuItem::os_action("Copy", Copy, OsAction::Copy),
        MenuItem::os_action("Paste", Paste, OsAction::Paste),
        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
    ]));
    let mut view = vec![MenuItem::action("Command Palette\u{2026}", CommandPalette), MenuItem::action("Toggle Sidebar", ToggleSidebar)];
    // macOS adds Enter Full Screen to a menu named View by itself.
    if !mac {
        view.extend([MenuItem::separator(), MenuItem::action("Full Screen", ToggleFullScreen)]);
    }
    menus.push(Menu::new("View").items(view));
    menus.push(Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom), MenuItem::separator(), MenuItem::action("Close Window", CloseWindow)]));
    let mut help = vec![MenuItem::action("Search Commands\u{2026}", CommandPalette)];
    if !mac {
        help.extend([MenuItem::separator(), MenuItem::action(format!("About {app_name}"), About)]);
    }
    menus.push(Menu::new("Help").items(help));
    menus
}

/// The small window About opens: the app's mark, name and version.
struct AboutView {
    info: AppInfo,
}

impl Render for AboutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
        use gpui_kit::{ParentElement as _, Styled as _, div, px};
        let initial: String = self.info.name.chars().next().map(|initial| initial.to_uppercase().collect()).unwrap_or_default();
        div()
            .size_full()
            .v_flex()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().size(px(56.)).rounded(px(14.)).bg(cx.theme().primary).text_color(cx.theme().primary_foreground).text_2xl().font_bold().flex().items_center().justify_center().child(initial))
            .child(div().pt_2().text_lg().font_semibold().child(self.info.name.clone()))
            .children(self.info.version.clone().map(|version| div().text_sm().text_color(cx.theme().muted_foreground).child(format!("Version {version}"))))
            .child(div().pt_2().text_xs().text_color(cx.theme().muted_foreground).child("Made with Orba"))
    }
}

/// The open About window, so asking again brings it forward rather than
/// opening another.
struct AboutWindow(gpui_kit::AnyWindowHandle);

impl Global for AboutWindow {}

fn show_about(cx: &mut App) {
    if let Some(window) = cx.try_global::<AboutWindow>().map(|about| about.0)
        && window.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    let info = cx.try_global::<AppInfo>().cloned().unwrap_or_default();
    let title = format!("About {}", info.name);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
        window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::centered(None, gpui_kit::size(gpui_kit::px(320.), gpui_kit::px(240.)), cx))),
        is_resizable: false,
        ..Default::default()
    };
    if let Ok((window, _)) = gpui_kit::open_window(options, cx, move |_, cx| cx.new(|_| AboutView { info })) {
        let _ = window.update(cx, |_, window, cx| crate::theme::follow_system(window, cx));
        cx.set_global(AboutWindow(window.into()));
    }
}

/// A menu item that runs an action of the app's own. Define the action
/// with gpui's `actions!` and handle it with `cx.on_action` or on a view.
pub fn menu_item(name: impl Into<SharedString>, action: impl Action) -> MenuItem {
    MenuItem::action(name, action)
}

/// Sets up what the menus and shortcuts do. Orba calls this when an app
/// starts; tests that press shortcuts call it themselves.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
    cx.on_action(|_: &About, cx| show_about(cx));
    cx.on_action(|_: &OpenSettings, cx| navigate("settings", None, cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Zoom, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.zoom_window());
        }
    });
    cx.on_action(|_: &ToggleFullScreen, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.toggle_fullscreen());
        }
    });
    cx.on_action(|_: &Minimize, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
    });
    // Cmd on macOS, Ctrl elsewhere.
    #[cfg(target_os = "macos")]
    let keys = ["cmd-q", "cmd-w", "cmd-m", "cmd-k", "cmd-,", "cmd-\\"];
    #[cfg(not(target_os = "macos"))]
    let keys = ["ctrl-q", "ctrl-w", "ctrl-m", "ctrl-k", "ctrl-,", "ctrl-\\"];
    cx.bind_keys([
        KeyBinding::new(keys[0], Quit, None),
        KeyBinding::new(keys[1], CloseWindow, None),
        KeyBinding::new(keys[2], Minimize, None),
        KeyBinding::new(keys[3], CommandPalette, None),
        KeyBinding::new(keys[4], OpenSettings, None),
        KeyBinding::new(keys[5], ToggleSidebar, None),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-h", Hide, None), KeyBinding::new("alt-cmd-h", HideOthers, None)]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("f11", ToggleFullScreen, None)]);
}

/// A shortcut with the platform's main modifier: Cmd on macOS, Ctrl elsewhere.
pub fn shortcut(key: &str) -> String {
    format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
}
