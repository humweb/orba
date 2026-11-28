use std::path::PathBuf;

use anyhow::Context as _;

/// The per-user folder where `app_name` should keep its data, e.g.
/// `~/Library/Application Support/<app_name>` on macOS.
pub fn app_data_dir(app_name: &str) -> anyhow::Result<PathBuf> {
    let base = dirs::data_dir().context("this platform has no user data directory")?;
    Ok(base.join(app_name))
}
