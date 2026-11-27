use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::anyhow;
use forge_ai::Tool;
use gpui_kit::{App, Entity, Global, Window};
use gpui_shell::plugin::{MANIFEST_FILE, PluginManager, PluginManifest};
use gpui_shell::{HostModule, ScriptView, ShellRuntime};
use serde_json::Value;

use crate::approvals::{Approvals, describe, fingerprint};
use crate::tools::ToolBridge;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    /// Found, but its code has not run: the user has not enabled it, or it
    /// now asks for something different from what they agreed to.
    NeedsApproval,
    /// Running.
    Loaded,
    /// Enabled, but it could not be started.
    Failed(String),
}

/// What is known about an installed plugin without running it.
#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The system access it requests, one line per kind. Empty if none.
    pub permissions: Vec<String>,
    pub status: PluginStatus,
}

struct Entry {
    info: PluginInfo,
    /// The manifest the permissions shown to the user were read from.
    manifest: PluginManifest,
    fingerprint: String,
    /// Each plugin has its own manager, because a manager's host modules are
    /// shared by everything it loads and each plugin needs modules of its own.
    manager: PluginManager,
}

/// Marks that the script runtime has been set up for this app.
struct ShellReady;

impl Global for ShellReady {}

type HostModules = Box<dyn Fn(&str) -> Vec<HostModule>>;

/// The plugins installed in one folder: discovery, approval, loading.
pub struct ScriptPlugins {
    runtime: Rc<ShellRuntime>,
    directory: PathBuf,
    data_home: PathBuf,
    host_modules: HostModules,
    tools: ToolBridge,
    approvals: Approvals,
    entries: Vec<Entry>,
    problems: Vec<String>,
}

impl ScriptPlugins {
    /// Prepares to load plugins from the subfolders of `directory`.
    ///
    /// `data_home` is where each plugin's own data and the record of the
    /// user's approvals are kept. `host_modules` is called with a plugin's id
    /// and returns the Rust functions that plugin may import; together with
    /// the built-in `forge-tools` module they are the whole of the app's API
    /// to plugins.
    pub fn new(
        directory: impl Into<PathBuf>,
        data_home: impl Into<PathBuf>,
        host_modules: impl Fn(&str) -> Vec<HostModule> + 'static,
        cx: &mut App,
    ) -> anyhow::Result<Self> {
        let (directory, data_home) = (directory.into(), data_home.into());
        if !cx.has_global::<ShellReady>() {
            gpui_shell::init(cx);
            cx.set_global(ShellReady);
        }
        Ok(Self {
            runtime: gpui_shell::components::new_isolated_runtime()?,
            approvals: Approvals::load(data_home.join("plugin-approvals.json")),
            directory,
            data_home,
            host_modules: Box::new(host_modules),
            tools: ToolBridge::new(),
            entries: Vec::new(),
            problems: Vec::new(),
        })
    }

    /// How long a plugin's script has to answer one tool call. One minute by
    /// default. Set this before the first [`Self::scan`].
    pub fn tool_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.tools = ToolBridge::new().call_timeout(timeout);
        self
    }

    /// Reads every plugin's manifest and starts the ones the user has already
    /// enabled. Reading manifests runs no plugin code.
    pub fn scan(&mut self, window: &mut Window, cx: &mut App) {
        self.unload_all();
        self.entries.clear();
        self.problems.clear();

        let mut roots: Vec<PathBuf> = std::fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.join(MANIFEST_FILE).is_file())
            .collect();
        // Folder order differs between filesystems; a list that reorders
        // itself between launches would be confusing.
        roots.sort();

        let mut seen = BTreeSet::new();
        for root in roots {
            match self.discover(&root) {
                Ok(entry) if seen.insert(entry.info.id.clone()) => self.entries.push(entry),
                Ok(entry) => self.problems.push(format!(
                    "{}: another plugin already uses the id `{}`",
                    root.display(),
                    entry.info.id
                )),
                Err(error) => self.problems.push(format!("{error:#}")),
            }
        }

        let approved: Vec<String> = self
            .entries
            .iter()
            .filter(|entry| self.approvals.allows(&entry.info.id, &entry.fingerprint))
            .map(|entry| entry.info.id.clone())
            .collect();
        for id in approved {
            self.load(&id, window, cx);
        }
    }

    /// Reads one plugin folder without running anything in it.
    fn discover(&self, root: &Path) -> anyhow::Result<Entry> {
        let path = root.join(MANIFEST_FILE);
        let source = std::fs::read_to_string(&path).map_err(|error| anyhow!("{}: {error}", path.display()))?;
        let id = PluginManifest::parse(&source).map_err(|error| anyhow!("{}: {error}", path.display()))?.id().to_owned();

        let mut manager = PluginManager::new(vec![root.to_path_buf()]).with_data_home(self.data_home.clone());
        let modules = (self.host_modules)(&id).into_iter().chain([self.tools.host_module(&id)]);
        for module in modules {
            manager = manager.with_host_module(module).map_err(|error| anyhow!("{error:?}"))?;
        }
        let manifest = match manager.discover().pop() {
            Some(Ok(manifest)) => manifest,
            Some(Err(error)) => return Err(anyhow!("{error}")),
            None => return Err(anyhow!("{}: no plugin found", root.display())),
        };
        // The manager read the file itself. What the user is shown must be
        // what the manager will grant, so the two readings have to agree.
        if PluginManifest::parse(&source).ok().as_ref() != Some(&manifest) {
            return Err(anyhow!("{}: the manifest changed while it was being read; scan again", path.display()));
        }
        let json: Value = serde_json::from_str(&source)?;
        let capabilities = json.get("capabilities").cloned().unwrap_or(Value::Null);
        Ok(Entry {
            info: PluginInfo {
                id: manifest.id().to_owned(),
                name: manifest.name().to_owned(),
                version: manifest.version().to_owned(),
                permissions: describe(&capabilities),
                status: PluginStatus::NeedsApproval,
            },
            fingerprint: fingerprint(&capabilities),
            manifest,
            manager,
        })
    }

    fn entry_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.info.id == id)
    }

    /// Starts an approved plugin, recording the outcome in its status.
    fn load(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        let runtime = self.runtime.clone();
        let Some(index) = self.entries.iter().position(|entry| entry.info.id == id) else { return };
        let allowed = self.approvals.allows(id, &self.entries[index].fingerprint);
        let entry = &mut self.entries[index];
        let shown = entry.manifest.clone();
        // The manager grants what the manifest it holds asks for, so that must
        // be the very manifest the user's approval was given for.
        let outcome = entry.manager.load(&runtime, id, |loading| allowed && *loading == shown, window, cx);
        entry.info.status = match outcome {
            Ok(()) => PluginStatus::Loaded,
            Err(_) if !allowed => PluginStatus::NeedsApproval,
            Err(error) => PluginStatus::Failed(format!("{error:#}")),
        };
    }

    /// Stops one plugin's script and withdraws the tools it provided.
    fn unload(&mut self, id: &str) {
        if let Some(entry) = self.entry_mut(id) {
            entry.manager.unload(id);
        }
        self.tools.remove(id);
    }

    fn unload_all(&mut self) {
        let ids: Vec<String> = self.entries.iter().map(|entry| entry.info.id.clone()).collect();
        for id in ids {
            self.unload(&id);
        }
    }

    /// Records that the user enabled `id` with the permissions currently
    /// shown for it, then starts it.
    pub fn approve(&mut self, id: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
        let entry = self.entries.iter().find(|entry| entry.info.id == id).ok_or_else(|| anyhow!("no plugin `{id}`"))?;
        if entry.info.status == PluginStatus::Loaded {
            return Ok(());
        }
        let fingerprint = entry.fingerprint.clone();
        self.approvals.approve(id, &fingerprint)?;
        self.load(id, window, cx);
        Ok(())
    }

    /// Stops `id` and forgets that the user enabled it.
    pub fn revoke(&mut self, id: &str) -> anyhow::Result<()> {
        self.unload(id);
        if let Some(entry) = self.entry_mut(id) {
            entry.info.status = PluginStatus::NeedsApproval;
        }
        self.approvals.revoke(id)
    }

    /// The installed plugins, in folder order.
    pub fn plugins(&self) -> impl Iterator<Item = &PluginInfo> {
        self.entries.iter().map(|entry| &entry.info)
    }

    pub fn plugin(&self, id: &str) -> Option<&PluginInfo> {
        self.plugins().find(|info| info.id == id)
    }

    /// Plugin folders that could not be read, such as a malformed manifest.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// The view a running plugin draws, for placing in the app's layout.
    pub fn panel(&self, id: &str) -> Option<Entity<ScriptView>> {
        let entry = self.entries.iter().find(|entry| entry.info.id == id)?;
        entry.manager.plugin(id).map(|plugin| plugin.view().clone())
    }

    /// The chat tools provided by running plugins, each requiring the user's
    /// approval per call. Read this again after enabling or disabling a plugin.
    ///
    /// A plugin's tool runs that plugin's script with the access the user
    /// granted it, on input chosen by the model, so approval is the default.
    pub fn tools(&self) -> Vec<Tool> {
        self.tools.tools(true)
    }

    /// The same tools without approval prompts. Use only when every installed
    /// plugin is one you wrote or reviewed.
    pub fn trusted_tools(&self) -> Vec<Tool> {
        self.tools.tools(false)
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

impl Drop for ScriptPlugins {
    fn drop(&mut self) {
        self.unload_all();
    }
}
