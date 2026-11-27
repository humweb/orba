//! Icons: the full Lucide set, and icon libraries of your own.
//!
//! Every Forge app can use any of the 1,800 or so [Lucide](https://lucide.dev)
//! icons by name:
//!
//! ```
//! use forge::icons::{Icon, Lucide};
//!
//! let icon = Icon::new(Lucide::Database);
//! ```
//!
//! An app adds its own icons, or a whole other library, as an
//! [`IconSet`] of SVG files, and uses them with [`custom`]:
//!
//! ```
//! use forge::icons::{self, IconSet};
//!
//! let set = IconSet::new().icon("brand/logo", "<svg xmlns='http://www.w3.org/2000/svg'/>");
//! let app = forge::Forge::new("Acme").icons(set);
//! let logo = icons::custom("brand/logo");
//! ```
//!
//! Icons are drawn in the current text colour, so one set serves both the
//! light and the dark theme. SVGs should use `currentColor` or plain black
//! strokes and fills.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context as _;
use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, SharedString};

pub use gpui_kit::assets::IconName as Lucide;
pub use gpui_kit::component::{Icon, IconName, IconNamed};

/// The path an icon called `name` is served at.
fn path_of(name: &str) -> String {
    format!("icons/{name}.svg")
}

/// An icon from one of the app's own [`IconSet`]s.
pub fn custom(name: &str) -> Icon {
    Icon::default().path(path_of(name))
}

/// SVG icons an app brings with it, each under a name.
///
/// Names may contain `/` to keep libraries apart, such as `phosphor/cube`.
/// A name that matches a Lucide icon (their names are kebab-case, such as
/// `database`) replaces it throughout the app.
#[derive(Clone, Default)]
pub struct IconSet {
    icons: BTreeMap<String, Cow<'static, [u8]>>,
}

impl IconSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one icon from SVG text or bytes.
    pub fn icon(mut self, name: impl Into<String>, svg: impl Into<Vec<u8>>) -> Self {
        self.icons.insert(name.into(), Cow::Owned(svg.into()));
        self
    }

    /// Adds one icon compiled into the app, as from `include_bytes!`.
    pub fn embedded(mut self, name: impl Into<String>, svg: &'static [u8]) -> Self {
        self.icons.insert(name.into(), Cow::Borrowed(svg));
        self
    }

    /// Adds every `.svg` file in a folder and the folders inside it. A file
    /// `cube.svg` becomes `prefix/cube`, or just `cube` if `prefix` is
    /// empty; files in a subfolder keep it in their name.
    pub fn dir(mut self, prefix: &str, folder: impl AsRef<Path>) -> anyhow::Result<Self> {
        fn walk(set: &mut IconSet, prefix: &str, folder: &Path) -> anyhow::Result<()> {
            for entry in std::fs::read_dir(folder).with_context(|| format!("could not read {}", folder.display()))? {
                let path = entry?.path();
                let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
                let name = if prefix.is_empty() { stem } else { format!("{prefix}/{stem}") };
                if path.is_dir() {
                    walk(set, &name, &path)?;
                } else if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("svg")) {
                    let svg = std::fs::read(&path).with_context(|| format!("could not read {}", path.display()))?;
                    set.icons.insert(name, Cow::Owned(svg));
                }
            }
            Ok(())
        }
        walk(&mut self, prefix, folder.as_ref())?;
        Ok(self)
    }

    /// Adds another set's icons to this one. Where both have a name, the
    /// other set's icon is used.
    pub fn with(mut self, other: IconSet) -> Self {
        self.icons.extend(other.icons);
        self
    }

    /// The names in the set, in order.
    pub fn names(&self) -> Vec<&str> {
        self.icons.keys().map(String::as_str).collect()
    }
}

/// What a Forge app draws from: the app's own icons first, then everything
/// the kit bundles, which includes every Lucide icon.
pub(crate) struct ForgeAssets {
    pub(crate) icons: IconSet,
}

impl AssetSource for ForgeAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|rest| rest.strip_suffix(".svg"));
        if let Some(svg) = name.and_then(|name| self.icons.icons.get(name)) {
            return Ok(Some(svg.clone()));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = AllAssets.list(path)?;
        paths.extend(self.icons.icons.keys().map(|name| path_of(name)).filter(|own| own.starts_with(path)).map(SharedString::from));
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGO: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><circle cx='12' cy='12' r='10'/></svg>";

    #[test]
    fn an_apps_own_icons_are_served_ahead_of_the_bundled_ones() {
        let assets = ForgeAssets { icons: IconSet::new().icon("brand/logo", LOGO).icon("database", LOGO) };

        assert_eq!(assets.load("icons/brand/logo.svg").unwrap().as_deref(), Some(LOGO.as_bytes()));
        // Every Lucide icon is there without registering anything.
        let server = assets.load("icons/server.svg").unwrap().expect("the Lucide server icon");
        assert!(String::from_utf8_lossy(&server).contains("<svg"));
        // An app's icon with a Lucide name takes its place.
        assert_eq!(assets.load("icons/database.svg").unwrap().as_deref(), Some(LOGO.as_bytes()));
        // A path nothing has is not found, whichever way the kit says so.
        assert!(!matches!(assets.load("icons/no-such-icon.svg"), Ok(Some(_))));

        let listed = assets.list("icons/").unwrap();
        assert!(listed.iter().any(|path| path.as_ref() == "icons/brand/logo.svg"));
        assert!(listed.iter().any(|path| path.as_ref() == "icons/terminal.svg"));
    }

    #[test]
    fn a_folder_of_svgs_becomes_an_icon_set() {
        let dir = std::env::temp_dir().join(format!("forge-icons-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("solid")).unwrap();
        std::fs::write(dir.join("cube.svg"), LOGO).unwrap();
        std::fs::write(dir.join("solid/star.SVG"), LOGO).unwrap();
        std::fs::write(dir.join("readme.txt"), "not an icon").unwrap();

        let set = IconSet::new().dir("phosphor", &dir).unwrap().with(IconSet::new().embedded("mark", LOGO.as_bytes()));

        assert_eq!(set.names(), ["mark", "phosphor/cube", "phosphor/solid/star"]);
        assert!(IconSet::new().dir("", dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
