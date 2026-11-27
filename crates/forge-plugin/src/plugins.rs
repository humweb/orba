use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context as _, anyhow};
use gpui_kit::{App, Entity, Global, Window};
use gpui_shell::plugin::{MANIFEST_FILE, PluginManager, PluginManifest};
use gpui_shell::{HostModule, ScriptView, ShellRuntime};
use serde_json::Value;

use crate::approvals::{Approvals, describe, fingerprint};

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
}

/// Marks that the script runtime has been set up for this app.
struct ShellReady;

impl Global for ShellReady {}

/// The plugins installed in one folder: discovery, approval, loading.
pub struct ScriptPlugins {
    manager: PluginManager,
    runtime: Rc<ShellRuntime>,
    directory: PathBuf,
    approvals: Approvals,
    entries: Vec<Entry>,
    problems: Vec<String>,
}

impl ScriptPlugins {
    /// Prepares to load plugins from the subfolders of `directory`.
    ///
    /// `data_home` is where each plugin's own data and the record of the
    /// user's approvals are kept. `host_modules` are the Rust functions every
    /// plugin may import; they are the whole of the app's API to plugins.
    pub fn new(
        directory: impl Into<PathBuf>,
        data_home: impl Into<PathBuf>,
        host_modules: Vec<HostModule>,
        cx: &mut App,
    ) -> anyhow::Result<Self> {
        let (directory, data_home) = (directory.into(), data_home.into());
        if !cx.has_global::<ShellReady>() {
            gpui_shell::init(cx);
            cx.set_global(ShellReady);
        }
        let mut manager = PluginManager::new(vec![directory.clone()]).with_data_home(data_home.clone());
        for module in host_modules {
            manager = manager.with_host_module(module).map_err(|error| anyhow!("{error:?}"))?;
        }
        Ok(Self {
            manager,
            runtime: gpui_shell::components::new_isolated_runtime()?,
            directory,
            approvals: Approvals::load(data_home.join("plugin-approvals.json")),
            entries: Vec::new(),
            problems: Vec::new(),
        })
    }

    /// Reads every plugin's manifest and starts the ones the user has already
    /// enabled. Reading manifests runs no plugin code.
    pub fn scan(&mut self, window: &mut Window, cx: &mut App) {
        for id in self.loaded_ids() {
            self.manager.unload(&id);
        }
        self.entries.clear();
        self.problems.clear();

        for result in self.manager.discover() {
            match result {
                Ok(manifest) => match self.read_request(&manifest) {
                    Ok(capabilities) => self.entries.push(Entry {
                        info: PluginInfo {
                            id: manifest.id().to_owned(),
                            name: manifest.name().to_owned(),
                            version: manifest.version().to_owned(),
                            permissions: describe(&capabilities),
                            status: PluginStatus::NeedsApproval,
                        },
                        fingerprint: fingerprint(&capabilities),
                        manifest,
                    }),
                    Err(error) => self.problems.push(format!("{error:#}")),
                },
                Err(error) => self.problems.push(error.to_string()),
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

    /// Finds the request a discovered manifest makes, as written in its file.
    ///
    /// The file is read again here, so it is checked against the manifest the
    /// plugin manager holds: what the user is shown must be what gets granted.
    fn read_request(&self, manifest: &PluginManifest) -> anyhow::Result<Value> {
        let candidates = std::fs::read_dir(&self.directory)
            .with_context(|| format!("could not read {}", self.directory.display()))?
            .flatten()
            .map(|entry| entry.path().join(MANIFEST_FILE))
            .chain([self.directory.join(MANIFEST_FILE)]);
        for path in candidates {
            let Ok(source) = std::fs::read_to_string(&path) else { continue };
            if PluginManifest::parse(&source).ok().as_ref() == Some(manifest) {
                let json: Value = serde_json::from_str(&source)?;
                return Ok(json.get("capabilities").cloned().unwrap_or(Value::Null));
            }
        }
        Err(anyhow!("the manifest of plugin `{}` changed while it was being read; scan again", manifest.id()))
    }

    fn loaded_ids(&self) -> Vec<String> {
        self.manager.loaded().map(|plugin| plugin.id().to_owned()).collect()
    }

    fn entry_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.info.id == id)
    }

    /// Starts an approved plugin, recording the outcome in its status.
    fn load(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        let Some(entry) = self.entries.iter().find(|entry| entry.info.id == id) else { return };
        let allowed = self.approvals.allows(id, &entry.fingerprint);
        let shown = entry.manifest.clone();
        // The manager grants what the manifest it holds asks for, so that must
        // be the very manifest the user's approval was given for.
        let outcome = self.manager.load(&self.runtime, id, |loading| allowed && *loading == shown, window, cx);
        let status = match outcome {
            Ok(()) => PluginStatus::Loaded,
            Err(_) if !allowed => PluginStatus::NeedsApproval,
            Err(error) => PluginStatus::Failed(format!("{error:#}")),
        };
        if let Some(entry) = self.entry_mut(id) {
            entry.info.status = status;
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
        self.manager.unload(id);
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
        self.manager.plugin(id).map(|plugin| plugin.view().clone())
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

impl Drop for ScriptPlugins {
    fn drop(&mut self) {
        for id in self.loaded_ids() {
            self.manager.unload(&id);
        }
    }
}
