//! Forge: a framework for building AI desktop apps on GPUI Kit.
//!
//! An app is a [`Forge`] builder plus a set of [`Plugin`]s. Plugins contribute
//! chat models, tools and commands to a shared [`Registry`]; shells such as
//! [`chat::ChatShell`] read from it.

pub mod chat;
pub mod ui;
mod plugin;

pub use forge_ai as ai;
pub use forge_data as data;
pub use forge_mcp as mcp;
pub use forge_net as net;
pub use forge_retrieval as retrieval;
pub use gpui_kit as kit;
pub use plugin::{Command, Plugin, Registry};

use gpui_kit::{AppContext, Context, Render, SharedString, TitlebarOptions, Window, WindowOptions};

/// Application builder: collects plugins, then opens the main window.
pub struct Forge {
    title: SharedString,
    plugins: Vec<Box<dyn Plugin>>,
    chat_history: Option<forge_data::ChatStore>,
}

impl Forge {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), plugins: Vec::new(), chat_history: None }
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

    /// Starts the app and opens one window showing the view `build` returns.
    pub fn run<V, F>(self, build: F)
    where
        V: Render + 'static,
        F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    {
        let Self { title, plugins, chat_history } = self;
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
