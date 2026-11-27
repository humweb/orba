//! Forge: a framework for building AI desktop apps on GPUI Kit.
//!
//! An app is a [`Forge`] builder plus a set of [`Plugin`]s. Plugins contribute
//! chat models, tools and commands to a shared [`Registry`]; shells such as
//! [`chat::ChatShell`] read from it.

pub mod chat;
pub mod models;
pub mod notify;
pub mod settings;
pub mod shell;
pub mod ui;
mod plugin;

pub use forge_ai as ai;
pub use forge_data as data;
pub use forge_mcp as mcp;
pub use forge_net as net;
pub use forge_retrieval as retrieval;
pub use forge_sync as sync;
pub use gpui_kit as kit;
pub use plugin::{Command, Plugin, Registry};

use gpui_kit::{AppContext, Context, Render, SharedString, TitlebarOptions, Window, WindowOptions};

/// Application builder: collects plugins, then opens the main window.
pub struct Forge {
    title: SharedString,
    plugins: Vec<Box<dyn Plugin>>,
    chat_history: Option<forge_data::ChatStore>,
    settings: Option<forge_data::Settings>,
    secrets: Option<std::sync::Arc<dyn forge_data::SecretStore>>,
}

impl Forge {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), plugins: Vec::new(), chat_history: None, settings: None, secrets: None }
    }

    /// Adds a plugin. Plugins register in the order they are added.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Saves conversations to `store`. Chat shells created with
    /// [`chat::ChatShell::new`] reload the most recent one on launch.
    pub fn chat_history(mut self, store: forge_data::ChatStore) -> Self {
        self.chat_history = Some(store);
        self
    }

    /// Gives the app a place for its preferences. With this and
    /// [`Self::secrets`], the user picks a model provider and enters its key
    /// in the app's settings page, and no server or environment variable
    /// is needed.
    pub fn settings(mut self, settings: forge_data::Settings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Where credentials are kept: normally a
    /// [`Keychain`](forge_data::Keychain) named after the app.
    pub fn secrets(mut self, secrets: impl forge_data::SecretStore) -> Self {
        self.secrets = Some(std::sync::Arc::new(secrets));
        self
    }

    /// Sets up everything an app needs to run on its own machine with no
    /// server: one database in the user's app-data folder holding settings
    /// and chat history, and the system keychain for credentials.
    /// `app_name` names both the folder and the keychain entries.
    pub fn local_data(self, app_name: &str) -> anyhow::Result<Self> {
        let db = forge_data::Database::open(forge_data::app_data_dir(app_name)?.join("app.db"))?;
        Ok(self
            .settings(forge_data::Settings::new(db.clone())?)
            .secrets(forge_data::Keychain::new(app_name))
            .chat_history(forge_data::ChatStore::new(db)?))
    }

    /// Starts the app and opens one window showing the view `build` returns.
    pub fn run<V, F>(self, build: F)
    where
        V: Render + 'static,
        F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    {
        let Self { title, plugins, chat_history, settings, secrets } = self;
        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(move |cx| {
                gpui_kit::init(cx);

                let mut registry = Registry::default();
                for plugin in &plugins {
                    registry.begin(plugin.id());
                    plugin.register(&mut registry);
                }
                // Child MCP servers must be stopped explicitly: nothing is
                // dropped when the process exits.
                let servers = registry.mcp_servers().to_vec();
                cx.on_app_quit(move |_| {
                    let servers = servers.clone();
                    async move {
                        for server in &servers {
                            server.shutdown().await;
                        }
                    }
                })
                .detach();
                // A Forge app has one main window; closing it ends the app.
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                cx.set_global(registry);
                if let Some(store) = chat_history {
                    cx.set_global(chat::ChatHistory(store));
                }
                if let Some(secrets) = secrets {
                    cx.set_global(models::AppSecrets(secrets));
                }
                if let Some(settings) = settings {
                    cx.set_global(models::AppSettings(settings));
                    settings::apply_saved(cx);
                }
                for plugin in &plugins {
                    plugin.activate(cx);
                }

                let options = WindowOptions {
                    titlebar: Some(TitlebarOptions { title: Some(title), ..Default::default() }),
                    ..Default::default()
                };
                gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))
                    .expect("failed to open window");
                cx.activate(true);
            });
    }
}

/// Shorthand for an app with no plugins.
pub fn run<V, F>(build: F)
where
    V: Render + 'static,
    F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
{
    Forge::new("Forge").run(build)
}
