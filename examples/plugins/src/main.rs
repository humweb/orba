//! An app whose features arrive as JavaScript plugins.
//!
//! Plugins live in the `plugins` folder next to this example. Each is listed
//! with the access it asks for and runs only after you enable it.

use std::path::Path;

use forge::Forge;
use forge::data::app_data_dir;
use forge_plugin::{HostModule, HostValue, PluginHost, ScriptPlugins};

/// The Rust functions plugins may call, imported in a script as `"forge"`.
fn host_module() -> HostModule {
    HostModule::new("forge")
        .function("app_name", |_| Ok(HostValue::from("Forge Plugins")))
        .function("log", |arguments| {
            println!("[plugin] {}", arguments.value(0)?.as_str().unwrap_or_default());
            Ok(HostValue::Null)
        })
}

fn main() -> anyhow::Result<()> {
    let plugins_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins");
    // `FORGE_PLUGIN_DATA` overrides where approvals and plugin data are kept.
    let data_dir = match std::env::var_os("FORGE_PLUGIN_DATA") {
        Some(path) => path.into(),
        None => app_data_dir("forge-plugins")?,
    };
    Forge::new("Forge Plugins").run(move |window, cx| {
        let plugins = ScriptPlugins::new(plugins_dir, data_dir, vec![host_module()], cx)
            .expect("the plugin runtime could not start");
        PluginHost::new(plugins, window, cx)
    });
    Ok(())
}
