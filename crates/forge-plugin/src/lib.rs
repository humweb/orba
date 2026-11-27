//! Forge Plugin: JavaScript plugins loaded at runtime, built on `gpui-shell`.
//!
//! A plugin is a folder holding a `gpui-shell.json` manifest and a script.
//! Its script runs sandboxed: it can reach only the Rust functions the app
//! exports to it and the system access its manifest requests. Nothing a
//! plugin contains runs until the user has enabled it after seeing that
//! request, and a plugin that later asks for something different must be
//! enabled again.
//!
//! A plugin can also provide tools for the chat model to call; see the
//! `forge-tools` module described in [`ScriptPlugins::tools`].

mod approvals;
mod host;
mod plugins;
mod tools;

pub use gpui_shell::{HostArguments, HostError, HostModule, HostResult, HostValue, ScriptView};
pub use host::{PluginHost, PluginsChanged};
pub use plugins::{PluginInfo, PluginStatus, ScriptPlugins};
