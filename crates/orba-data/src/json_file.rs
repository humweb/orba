//! A value kept in a JSON file, written whole on every change: first to a
//! file beside it, then moved into place, so a crash or a full disk never
//! leaves half a file. For small things such as settings and chat indexes.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub(crate) struct JsonFile<T> {
    /// Where it is kept; `None` keeps it in memory only.
    path: Option<PathBuf>,
    value: T,
}

impl<T: Serialize + DeserializeOwned + Default> JsonFile<T> {
    /// Reads `path`, or starts empty if there is no file yet. A file that
    /// cannot be read is an error, and is left as it is.
    pub(crate) fn open(path: PathBuf) -> anyhow::Result<Self> {
        let value = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{} is not valid", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => T::default(),
            Err(error) => return Err(error).with_context(|| format!("could not read {}", path.display())),
        };
        Ok(Self { path: Some(path), value })
    }

    pub(crate) fn in_memory() -> Self {
        Self { path: None, value: T::default() }
    }

    pub(crate) fn value(&self) -> &T {
        &self.value
    }

    /// Changes the value and writes it out. If writing fails, the value in
    /// memory is put back as it was.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut T)) -> anyhow::Result<()> {
        let before = serde_json::to_vec(&self.value)?;
        change(&mut self.value);
        if let Err(error) = self.save() {
            self.value = serde_json::from_slice(&before)?;
            return Err(error);
        }
        Ok(())
    }

    fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        write_atomically(path, &serde_json::to_vec_pretty(&self.value)?)
    }
}

/// Writes `bytes` to `path` by way of a temporary file beside it.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).with_context(|| format!("could not create {}", folder.display()))?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes).with_context(|| format!("could not write {}", temporary.display()))?;
    std::fs::rename(&temporary, path).with_context(|| format!("could not replace {}", path.display()))
}
