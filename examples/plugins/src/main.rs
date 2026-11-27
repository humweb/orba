//! An app whose features arrive as JavaScript plugins.
//!
//! Plugins live in the `plugins` folder next to this example. Each is listed
//! with the access it asks for and runs only after you enable it. The chat on
//! the right can use the tools that enabled plugins provide: enable Dice,
//! then ask it to use `plugin__dice__roll`.

use std::path::Path;

use forge::ai::{Anthropic, MockModel};
use forge::chat::ChatShell;
use forge::data::app_data_dir;
use forge::kit::component::ActiveTheme as _;
use forge::kit::component::StyledExt as _;
use forge::kit::*;
use forge::{Forge, Plugin, Registry};
use forge_plugin::{HostModule, HostValue, PluginHost, PluginsChanged, ScriptPlugins};

/// The Rust functions plugins may call, imported in a script as `"forge"`.
fn host_module() -> HostModule {
    HostModule::new("forge")
        .function("app_name", |_| Ok(HostValue::from("Forge Plugins")))
        .function("log", |arguments| {
            println!("[plugin] {}", arguments.value(0)?.as_str().unwrap_or_default());
            Ok(HostValue::Null)
        })
}

/// Claude when `ANTHROPIC_API_KEY` is set, otherwise an offline mock.
struct Models;

impl Plugin for Models {
    fn id(&self) -> &'static str {
        "example.models"
    }

    fn register(&self, registry: &mut Registry) {
        match Anthropic::from_env() {
            Ok(claude) => registry.model(claude),
            Err(_) => registry.model(MockModel::default()),
        };
    }
}

struct Workspace {
    plugins: Entity<PluginHost>,
    chat: Entity<ChatShell>,
    _subscription: Subscription,
}

impl Workspace {
    fn new(scripts: ScriptPlugins, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let plugins = cx.new(|cx| PluginHost::new(scripts, window, cx));
        let chat = cx.new(|cx| ChatShell::new(window, cx));
        // Plugins the user enabled on an earlier launch are already running.
        let tools = plugins.read(cx).plugins().tools();
        chat.update(cx, |chat, _| chat.set_extra_tools(tools));
        // Enabling or disabling a plugin changes what the model can call.
        let for_chat = chat.clone();
        let subscription = cx.subscribe(&plugins, move |_, plugins, _: &PluginsChanged, cx| {
            let tools = plugins.read(cx).plugins().tools();
            for_chat.update(cx, |chat, _| chat.set_extra_tools(tools));
        });
        Self { plugins, chat, _subscription: subscription }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h_flex()
            .size_full()
            .child(div().flex_1().min_w_0().h_full().child(self.plugins.clone()))
            .child(
                div()
                    .flex_none()
                    .w(px(560.))
                    .h_full()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .child(self.chat.clone()),
            )
    }
}

fn main() -> anyhow::Result<()> {
    let plugins_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins");
    // `FORGE_PLUGIN_DATA` overrides where approvals and plugin data are kept.
    let data_dir = match std::env::var_os("FORGE_PLUGIN_DATA") {
        Some(path) => path.into(),
        None => app_data_dir("forge-plugins")?,
    };
    Forge::new("Forge Plugins").plugin(Models).run(move |window, cx| {
        let scripts = ScriptPlugins::new(plugins_dir, data_dir, |_| vec![host_module()], cx)
            .expect("the plugin runtime could not start");
        Workspace::new(scripts, window, cx)
    });
    Ok(())
}
