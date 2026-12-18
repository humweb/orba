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
        /// Makes text, icons and rows one size bigger.
        BiggerInterface,
        /// Makes text, icons and rows one size smaller.
        SmallerInterface,
        /// Puts the interface size back to the system's.
        ResetInterface,
        /// Closes the tab showing in the group of tabs that has the
        /// keyboard: Cmd-W (Ctrl-W off macOS) inside an editor area.
        CloseTab,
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
#[non_exhaustive]
pub struct AppInfo {
    pub name: SharedString,
    pub version: Option<SharedString>,
}

impl Global for AppInfo {}

impl AppInfo {
    pub fn new(name: impl Into<SharedString>, version: Option<SharedString>) -> Self {
        Self { name: name.into(), version }
    }
}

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
#[non_exhaustive]
pub struct Route {
    /// The id the page was added to the shell with.
    pub page: SharedString,
    /// What the page should show, such as a record's id. `None` when the
    /// user came by the sidebar.
    pub param: Option<SharedString>,
}

impl Global for Route {}

impl Route {
    /// A page, and what it should show if anything.
    pub fn new(page: impl Into<SharedString>, param: Option<SharedString>) -> Self {
        Self { page: page.into(), param }
    }
}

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

/// Builds the app's menu bar. Kept so the menus can be built again in
/// another language.
pub(crate) type BuildMenus = std::rc::Rc<dyn Fn(&App) -> Vec<Menu>>;

pub(crate) struct Menus(pub BuildMenus);

impl gpui_kit::Global for Menus {}

/// Rebuilds what was made from text when the app started: the menu bar.
pub(crate) fn language_changed(cx: &mut App) {
    if let Some(menus) = cx.try_global::<Menus>().map(|menus| menus.0.clone()) {
        let built = menus(cx);
        cx.set_menus(built);
    }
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
    use crate::locale::t;
    let app_name = app_name.into();
    let mac = cfg!(target_os = "macos");
    let mut menus = Vec::new();
    if mac {
        menus.push(Menu::new(app_name.clone()).items([
            MenuItem::action(crate::t!("orba.menu.about", app = app_name), About),
            MenuItem::separator(),
            MenuItem::action(t("orba.menu.settings"), OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(t("orba.menu.services"), gpui_kit::SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(crate::t!("orba.menu.hide", app = app_name), Hide),
            MenuItem::action(t("orba.menu.hide_others"), HideOthers),
            MenuItem::action(t("orba.menu.show_all"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(crate::t!("orba.menu.quit", app = app_name), Quit),
        ]));
    }
    let mut file = vec![MenuItem::action(t("orba.menu.close_window"), CloseWindow)];
    if !mac {
        file.extend([MenuItem::separator(), MenuItem::action(t("orba.menu.settings"), OpenSettings), MenuItem::separator(), MenuItem::action(t("orba.menu.exit"), Quit)]);
    }
    menus.push(Menu::new(t("orba.menu.file")).items(file));
    menus.push(Menu::new(t("orba.menu.edit")).items([
        MenuItem::os_action(t("orba.menu.undo"), Undo, OsAction::Undo),
        MenuItem::os_action(t("orba.menu.redo"), Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action(t("orba.menu.cut"), Cut, OsAction::Cut),
        MenuItem::os_action(t("orba.menu.copy"), Copy, OsAction::Copy),
        MenuItem::os_action(t("orba.menu.paste"), Paste, OsAction::Paste),
        MenuItem::os_action(t("orba.menu.select_all"), SelectAll, OsAction::SelectAll),
    ]));
    let mut view = vec![
        MenuItem::action(t("orba.menu.command_palette"), CommandPalette),
        MenuItem::action(t("orba.menu.toggle_sidebar"), ToggleSidebar),
        MenuItem::separator(),
        MenuItem::action(t("orba.menu.bigger"), BiggerInterface),
        MenuItem::action(t("orba.menu.smaller"), SmallerInterface),
        MenuItem::action(t("orba.menu.reset_size"), ResetInterface),
    ];
    // macOS adds Enter Full Screen to a menu named View by itself.
    if !mac {
        view.extend([MenuItem::separator(), MenuItem::action(t("orba.menu.full_screen"), ToggleFullScreen)]);
    }
    menus.push(Menu::new(t("orba.menu.view")).items(view));
    menus.push(Menu::new(t("orba.menu.window")).items([MenuItem::action(t("orba.menu.minimize"), Minimize), MenuItem::action(t("orba.menu.zoom"), Zoom), MenuItem::separator(), MenuItem::action(t("orba.menu.close_window"), CloseWindow)]));
    let mut help = vec![MenuItem::action(t("orba.menu.search_commands"), CommandPalette)];
    if !mac {
        help.extend([MenuItem::separator(), MenuItem::action(crate::t!("orba.menu.about", app = app_name), About)]);
    }
    menus.push(Menu::new(t("orba.menu.help")).items(help));
    menus
}

/// The menus an app has when it gives none of its own: the standard ones
/// ([`default_menus`]) with the commands plugins registered added.
pub fn menus(app_name: impl Into<SharedString>, cx: &App) -> Vec<Menu> {
    with_commands(default_menus(app_name), cx)
}

/// Adds the commands plugins registered for a menu to the standard menus:
/// each into the menu it named, or into a menu of its own name, put
/// before Window.
pub(crate) fn with_commands(mut menus: Vec<Menu>, cx: &App) -> Vec<Menu> {
    use crate::locale::t;
    let Some(registry) = cx.try_global::<crate::Registry>() else { return menus };
    // What goes at the top of each menu, in the order it was registered.
    let mut tops: Vec<(SharedString, Vec<MenuItem>, bool)> = Vec::new();
    for command in registry.menu_commands() {
        let Some(wanted) = &command.menu else { continue };
        // The standard menus are named in the app's language.
        let name = match wanted.as_ref() {
            "File" => t("orba.menu.file"),
            "Edit" => t("orba.menu.edit"),
            "View" => t("orba.menu.view"),
            "Window" => t("orba.menu.window"),
            "Help" => t("orba.menu.help"),
            other => crate::locale::text(other),
        };
        let item = MenuItem::Action { name: crate::locale::text(&command.title), action: command.action.boxed_clone(), os_action: None, checked: false, disabled: false };
        if command.first {
            match tops.iter_mut().find(|(menu, _, _)| *menu == name) {
                Some((_, items, separated)) => {
                    items.push(item);
                    *separated |= command.separated;
                }
                None => tops.push((name, vec![item], command.separated)),
            }
            continue;
        }
        match menus.iter_mut().find(|menu| menu.name == name) {
            Some(menu) if command.separated => menu.items.extend([MenuItem::separator(), item]),
            Some(menu) => menu.items.push(item),
            None => {
                let window = t("orba.menu.window");
                let at = menus.iter().position(|menu| menu.name == window).unwrap_or(menus.len());
                menus.insert(at, Menu::new(name).items([item]));
            }
        }
    }
    for (name, mut items, separated) in tops {
        let at = match menus.iter().position(|menu| menu.name == name) {
            Some(at) => at,
            None => {
                let window = t("orba.menu.window");
                let at = menus.iter().position(|menu| menu.name == window).unwrap_or(menus.len());
                menus.insert(at, Menu::new(name));
                at
            }
        };
        let rest = std::mem::take(&mut menus[at].items);
        if separated && !rest.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(rest);
        menus[at].items = items;
    }
    menus
}

/// The shortcut of a command registered with
/// [`Registry::menu_command`](crate::Registry::menu_command), written as
/// the platform writes it: `⌘N` or `Ctrl+N`. `None` if the command has no
/// shortcut or there is no such command.
pub fn hint(command: &str, cx: &App) -> Option<String> {
    let registry = cx.try_global::<crate::Registry>()?;
    let keys = registry.menu_commands().iter().find(|known| known.id.as_ref() == command)?.keys.as_ref()?;
    Some(crate::format::shortcut(keys))
}

/// Binds the shortcuts of every command plugins registered. Orba calls
/// this when an app starts; a test that presses those shortcuts calls it
/// after setting the registry.
pub fn bind_commands(cx: &mut App) {
    let bindings: Vec<KeyBinding> = cx.try_global::<crate::Registry>().map(|registry| registry.menu_commands().iter().filter_map(|command| command.binding()).collect()).unwrap_or_default();
    cx.bind_keys(bindings);
}

/// The small window About opens: the app's mark, name and version.
struct AboutView {
    info: AppInfo,
}

impl Render for AboutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
        use gpui_kit::{ParentElement as _, Styled as _, div, rems};
        let initial: String = self.info.name.chars().next().map(|initial| initial.to_uppercase().collect()).unwrap_or_default();
        div()
            .size_full()
            .v_flex()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().size(rems(3.5)).rounded(rems(0.875)).bg(cx.theme().primary).text_color(cx.theme().primary_foreground).text_2xl().font_bold().flex().items_center().justify_center().child(initial))
            .child(div().pt_2().text_lg().font_semibold().child(self.info.name.clone()))
            .children(self.info.version.clone().map(|version| div().text_sm().text_color(cx.theme().muted_foreground).child(crate::t!("orba.about.version", version = version))))
            .child(div().pt_2().text_xs().text_color(cx.theme().muted_foreground).child(crate::locale::t("orba.about.made_with")))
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
    let title = crate::t!("orba.menu.about", app = info.name).to_string();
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
    crate::ui::init_code(cx);
    #[cfg(feature = "terminal")]
    {
        orba_term::init(cx);
        orba_term::set_labels(
            || orba_term::Labels {
                ended: crate::locale::t("orba.term.ended"),
                exit_code: crate::locale::t("orba.term.exit_code"),
                restart: crate::locale::t("orba.term.restart"),
                restart_hint: crate::locale::t("orba.term.restart_hint"),
            },
            cx,
        );
    }
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
    cx.on_action(|_: &About, cx| show_about(cx));
    cx.on_action(|_: &OpenSettings, cx| navigate("settings", None, cx));
    cx.on_action(|_: &BiggerInterface, cx| crate::scale::step(true, cx));
    cx.on_action(|_: &SmallerInterface, cx| crate::scale::step(false, cx));
    cx.on_action(|_: &ResetInterface, cx| crate::scale::set(None, cx));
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
    // As browsers and editors do: Cmd-plus, Cmd-minus, Cmd-0.
    cx.bind_keys([bind("cmd-=", BiggerInterface, None), bind("cmd-+", BiggerInterface, None), bind("cmd--", SmallerInterface, None), bind("cmd-0", ResetInterface, None)]);
    // Inside a group of tabs the same keys close a tab rather than the
    // window, as editors do.
    // A binding without a context counts as matching at the deepest
    // element, so Close Window would win while typing in a text box
    // inside the tabs. The second binding matches there too (anything
    // below the tabs' context), and being bound later, wins the tie.
    cx.bind_keys([
        bind("cmd-w", CloseTab, Some(crate::ui::TABS_CONTEXT)),
        bind("cmd-w", CloseTab, Some(&format!("{} > !OrbaNothing", crate::ui::TABS_CONTEXT))),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-h", Hide, None), KeyBinding::new("alt-cmd-h", HideOthers, None)]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("f11", ToggleFullScreen, None)]);
}

/// Binds keys to an action, for `cx.bind_keys([..])`. Write the
/// platform's main modifier as `cmd`: `bind("cmd-s", Save, None)` is Cmd-S
/// on macOS and Ctrl-S elsewhere. `context` limits the binding to views
/// with that key context.
///
/// Call it once as the app starts: each call keeps its keys for as long
/// as the app runs.
pub fn bind<A: Action>(keys: &str, action: A, context: Option<&str>) -> KeyBinding {
    let keys = if cfg!(target_os = "macos") { keys.to_string() } else { keys.split('-').map(|part| if part == "cmd" { "ctrl" } else { part }).collect::<Vec<_>>().join("-") };
    // The keymap keeps the text for as long as the app runs.
    KeyBinding::new(Box::leak(keys.into_boxed_str()), action, context)
}

/// The keys for a shortcut with the platform's main modifier, as text:
/// `cmd-s` on macOS, `ctrl-s` elsewhere. For pressing keys in a test;
/// to bind keys to an action use [`bind`].
pub fn shortcut(key: &str) -> String {
    format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
}
