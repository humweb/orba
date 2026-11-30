use std::{rc::Rc, sync::Arc};

use gpui_kit::{App, Global, SharedString, Window};

use orba_ai::Tool;
#[cfg(feature = "mcp")]
use orba_mcp::McpServer;

use crate::chat::ChatModel;

/// A unit of functionality compiled into the app.
///
/// `register` declares what the plugin contributes; `activate` runs once after
/// every plugin has registered, with access to the full [`Registry`].
pub trait Plugin: 'static {
    /// Stable identifier, e.g. `"acme.notes"`.
    fn id(&self) -> &'static str;

    fn register(&self, registry: &mut Registry);

    fn activate(&self, _cx: &mut App) {}
}

/// A named action a plugin exposes to menus, palettes and keybindings.
#[derive(Clone)]
#[non_exhaustive]
pub struct Command {
    pub id: SharedString,
    pub title: SharedString,
    /// The plugin that contributed this command.
    pub plugin: &'static str,
    pub run: Rc<dyn Fn(&mut Window, &mut App)>,
}

/// One thing the user can do, said once and offered everywhere: in a
/// menu, by a shortcut, and in the command palette, with the shortcut's
/// text to hand for a hint.
///
/// Define the action with gpui's `actions!` and handle it on the view
/// that does the work (`.on_action(cx.listener(..))`), as for any menu
/// item; then register it from a plugin:
///
/// ```
/// use orba::kit::*;
/// use orba::{MenuCommand, Plugin, Registry};
///
/// actions!(notes, [NewNote]);
///
/// struct Notes;
///
/// impl Plugin for Notes {
///     fn id(&self) -> &'static str {
///         "notes"
///     }
///
///     fn register(&self, registry: &mut Registry) {
///         // In the File menu, on Cmd-N (Ctrl-N off macOS), and in the palette.
///         registry.menu_command(MenuCommand::new("notes.new", "New note", NewNote).keys("cmd-n").menu("File"));
///     }
/// }
/// ```
///
/// `orba::app::hint("notes.new", cx)` is then `⌘N` or `Ctrl+N`, for a
/// tooltip or an empty state.
pub struct MenuCommand {
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
    pub(crate) action: Box<dyn gpui_kit::Action>,
    pub(crate) keys: Option<String>,
    pub(crate) context: Option<String>,
    pub(crate) menu: Option<SharedString>,
    pub(crate) first: bool,
    pub(crate) separated: bool,
    bind: Rc<dyn Fn(&str, Option<&str>) -> gpui_kit::KeyBinding>,
}

impl MenuCommand {
    /// `title` is what the menu and the palette say; it may be a key of
    /// the app's language file.
    pub fn new<A: gpui_kit::Action + Clone>(id: impl Into<SharedString>, title: impl Into<SharedString>, action: A) -> Self {
        let bound = action.clone();
        Self {
            id: id.into(),
            title: title.into(),
            action: Box::new(action),
            keys: None,
            context: None,
            menu: None,
            first: false,
            separated: false,
            bind: Rc::new(move |keys, context| crate::app::bind(keys, bound.clone(), context)),
        }
    }

    /// The shortcut, with the platform's main modifier written `cmd`:
    /// `cmd-n`, `cmd-shift-p`.
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// Limits the shortcut to views with this key context, so the same
    /// keys can mean something else elsewhere.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// The menu to list the command in: `File`, `Edit`, `View`, `Window`
    /// or `Help` for one of the standard menus, or any other name for a
    /// menu of the app's own, which is added before Window.
    pub fn menu(mut self, menu: impl Into<SharedString>) -> Self {
        self.menu = Some(menu.into());
        self
    }

    /// Lists the command at the top of its menu instead of the end.
    /// Several such commands in one menu keep the order they were
    /// registered in.
    pub fn first(mut self) -> Self {
        self.first = true;
        self
    }

    /// Puts a line between the command and the menu's other items: above
    /// it, or, for commands listed first, one line under them all.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }

    pub(crate) fn binding(&self) -> Option<gpui_kit::KeyBinding> {
        self.keys.as_ref().map(|keys| (self.bind)(keys, self.context.as_deref()))
    }
}

/// Everything plugins have contributed. Stored as a GPUI global.
#[derive(Default)]
pub struct Registry {
    current: &'static str,
    models: Vec<Arc<dyn ChatModel>>,
    tools: Vec<Tool>,
    #[cfg(feature = "mcp")]
    mcp_servers: Vec<McpServer>,
    commands: Vec<Command>,
    providers: Vec<crate::models::ProviderSpec>,
    menu_commands: Vec<MenuCommand>,
    settings_pages: Vec<crate::settings::BuildPage>,
    general_settings: Vec<crate::settings::BuildGroup>,
}

impl Global for Registry {}

impl Registry {
    pub(crate) fn begin(&mut self, plugin: &'static str) {
        self.current = plugin;
    }

    pub fn model(&mut self, model: impl ChatModel) -> &mut Self {
        self.models.push(Arc::new(model));
        self
    }

    /// Offers another model provider in the app's settings page. See
    /// [`ProviderSpec`](crate::models::ProviderSpec).
    pub fn provider(&mut self, provider: crate::models::ProviderSpec) -> &mut Self {
        self.providers.retain(|existing| existing.id != provider.id);
        self.providers.push(provider);
        self
    }

    pub fn providers(&self) -> &[crate::models::ProviderSpec] {
        &self.providers
    }

    /// Adds a tool the chat model may call.
    pub fn tool(&mut self, tool: Tool) -> &mut Self {
        self.tools.push(tool);
        self
    }

    #[cfg(feature = "mcp")]
    /// Adds every tool of a connected MCP server, each requiring the user's
    /// approval per call. The app shuts the server down when it quits.
    pub fn mcp_server(&mut self, server: McpServer) -> &mut Self {
        self.tools.extend(server.tools());
        self.mcp_servers.push(server);
        self
    }

    pub fn command(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> &mut Self {
        self.commands.push(Command {
            id: id.into(),
            title: title.into(),
            plugin: self.current,
            run: Rc::new(run),
        });
        self
    }

    /// Adds a page to the app's settings, after Orba's own. `name` is what
    /// `orba::app::navigate("settings", Some(name), cx)` opens it by. The
    /// page is built each time settings are drawn, so text from
    /// [`locale::t`](crate::locale::t) follows the language. See
    /// [`settings`](crate::settings).
    pub fn settings_page(&mut self, name: impl Into<SharedString>, build: impl Fn(&App) -> crate::settings::SettingPage + 'static) -> &mut Self {
        self.settings_pages.push((name.into(), Rc::new(build)));
        self
    }

    /// Adds a group of rows to the General page of the app's settings: the
    /// place for a few preferences that do not need a page of their own.
    pub fn general_settings(&mut self, build: impl Fn(&App) -> crate::settings::SettingGroup + 'static) -> &mut Self {
        self.general_settings.push(Rc::new(build));
        self
    }

    pub(crate) fn settings_pages(&self) -> &[crate::settings::BuildPage] {
        &self.settings_pages
    }

    pub(crate) fn general_settings_built(&self) -> &[crate::settings::BuildGroup] {
        &self.general_settings
    }

    /// Offers a command in a menu, by a shortcut and in the command
    /// palette at once. See [`MenuCommand`].
    pub fn menu_command(&mut self, command: MenuCommand) -> &mut Self {
        self.menu_commands.retain(|existing| existing.id != command.id);
        self.menu_commands.push(command);
        self
    }

    pub(crate) fn menu_commands(&self) -> &[MenuCommand] {
        &self.menu_commands
    }

    pub fn models(&self) -> &[Arc<dyn ChatModel>] {
        &self.models
    }

    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    #[cfg(feature = "mcp")]
    pub fn mcp_servers(&self) -> &[McpServer] {
        &self.mcp_servers
    }

    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
}
