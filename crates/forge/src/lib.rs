//! Forge: a framework for building AI desktop apps on GPUI Kit.
//!
//! An app is a [`Forge`] builder plus a set of [`Plugin`]s. Plugins contribute
//! chat models and commands to a shared [`Registry`]; shells such as
//! [`chat::ChatShell`] read from it.

pub mod chat;
pub mod ui;
mod plugin;

pub use forge_ai as ai;
pub use gpui_kit as kit;
pub use plugin::{Command, Plugin, Registry};

use gpui_kit::{AppContext, Context, Render, SharedString, TitlebarOptions, Window, WindowOptions};

/// Application builder: collects plugins, then opens the main window.
pub struct Forge {
    title: SharedString,
    plugins: Vec<Box<dyn Plugin>>,
}

impl Forge {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), plugins: Vec::new() }
    }

    /// Adds a plugin. Plugins register in the order they are added.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Starts the app and opens one window showing the view `build` returns.
    pub fn run<V, F>(self, build: F)
    where
        V: Render + 'static,
        F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    {
        let Self { title, plugins } = self;
        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(move |cx| {
                gpui_kit::init(cx);

                let mut registry = Registry::default();
                for plugin in &plugins {
                    registry.begin(plugin.id());
                    plugin.register(&mut registry);
                }
                cx.set_global(registry);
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
