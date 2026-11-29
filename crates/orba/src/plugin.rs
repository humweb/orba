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
pub struct Command {
    pub id: SharedString,
    pub title: SharedString,
    /// The plugin that contributed this command.
    pub plugin: &'static str,
    pub run: Rc<dyn Fn(&mut Window, &mut App)>,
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
