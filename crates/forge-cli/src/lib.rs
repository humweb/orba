//! The `forge` command: start a new app from a working template.
//!
//! ```sh
//! forge new my-app                  # an app with an assistant
//! forge new my-console --template data
//! forge templates                   # what there is to choose from
//! forge package --dmg               # in an app's folder: make it installable
//! ```
//!
//! The templates are real crates in Forge's own workspace, built and
//! checked with everything else, so a new project starts from code that is
//! known to compile against the framework it was made with.

pub mod package;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

/// A starting point for a new app.
pub struct Template {
    pub name: &'static str,
    pub summary: &'static str,
    main_rs: &'static str,
}

/// Every template, the default first.
pub const TEMPLATES: &[Template] = &[
    Template {
        name: "app",
        summary: "An app with pages, an assistant, a tool it can call, and settings. Needs no server.",
        main_rs: include_str!("../../../templates/app/src/main.rs"),
    },
    Template {
        name: "data",
        summary: "A table of records with search, sort and a detail panel, plus a live log. No AI.",
        main_rs: include_str!("../../../templates/data/src/main.rs"),
    },
    Template {
        name: "minimal",
        summary: "One window and one view with a little state. The least there can be.",
        main_rs: include_str!("../../../templates/minimal/src/main.rs"),
    },
];

/// The names the templates use for themselves, replaced with the new app's.
const TEMPLATE_TITLE: &str = "Template App";
const TEMPLATE_ID: &str = "template-app";

/// Where Forge itself is, for the new project to depend on.
pub enum ForgeSource {
    /// A checkout on this machine.
    Path(PathBuf),
    /// A git repository.
    Git(String),
}

impl ForgeSource {
    /// The checkout this command was built from, if it is still there.
    pub fn this_checkout() -> Option<Self> {
        let forge = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.join("forge");
        forge.join("Cargo.toml").is_file().then(|| ForgeSource::Path(forge))
    }

    fn dependency(&self) -> String {
        match self {
            // Forward slashes work on every platform, and need no escaping.
            ForgeSource::Path(path) => format!("{{ path = \"{}\" }}", path.display().to_string().replace('\\', "/")),
            ForgeSource::Git(url) => format!("{{ git = \"{url}\" }}"),
        }
    }
}

/// `my-app` as a title: `My App`.
pub fn title_of(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Checks a name can be a Rust package and a folder on every platform.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let starts_well = name.chars().next().is_some_and(|first| first.is_ascii_lowercase());
    let all_plain = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !starts_well || !all_plain || name.len() > 64 {
        bail!("`{name}` cannot be an app name: use lowercase letters, digits, `-` and `_`, starting with a letter");
    }
    if ["test", "core", "std", "alloc", "proc_macro", "forge"].contains(&name) {
        bail!("`{name}` is taken by Rust or by Forge itself; choose another name");
    }
    Ok(())
}

/// Creates the project `name` in a new folder of that name inside `parent`.
/// Returns the folder. Refuses to write into a folder that has anything in it.
pub fn new_project(parent: &Path, name: &str, template: &str, forge: &ForgeSource) -> anyhow::Result<PathBuf> {
    check_name(name)?;
    let Some(template) = TEMPLATES.iter().find(|candidate| candidate.name == template) else {
        let known: Vec<&str> = TEMPLATES.iter().map(|template| template.name).collect();
        bail!("there is no template called `{template}`; choose one of: {}", known.join(", "));
    };
    let folder = parent.join(name);
    if folder.exists() && std::fs::read_dir(&folder).map(|mut entries| entries.next().is_some()).unwrap_or(true) {
        bail!("{} already exists and is not empty", folder.display());
    }
    std::fs::create_dir_all(folder.join("src")).with_context(|| format!("could not create {}", folder.display()))?;

    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n\
         # Forge is not published yet, so this points at where it was found.\n\
         forge = {}\nanyhow = \"1\"\n\n\
         # Dependencies are rarely debugged, and their debug info is most of a build's size.\n\
         [profile.dev.package.\"*\"]\ndebug = false\n\n\
         # For the build you ship: `cargo build --profile dist`.\n\
         [profile.dist]\ninherits = \"release\"\nlto = \"thin\"\ncodegen-units = 1\nstrip = true\n",
        forge.dependency()
    );
    let main_rs = template.main_rs.replace(TEMPLATE_TITLE, &title_of(name)).replace(TEMPLATE_ID, name);
    let files = [
        ("Cargo.toml", manifest),
        ("src/main.rs", main_rs),
        (".gitignore", "target\n.DS_Store\n".to_owned()),
        // Forge needs a recent compiler; pinning it spares a confusing error.
        ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.100\"\n".to_owned()),
    ];
    for (path, content) in files {
        std::fs::write(folder.join(path), content).with_context(|| format!("could not write {path}"))?;
    }
    Ok(folder)
}

const USAGE: &str = "\
Usage:
  forge new <name> [--template <template>] [--forge <path or git url>]
  forge templates
  forge package [--dmg] [--sign <identity>]

`new` starts a Forge app in a folder called <name>.
`package`, run in an app's folder, builds it for release and makes an
installable app from it (macOS only so far).";

/// Runs the command with `arguments` (without the program's own name) in
/// the folder `here`, returning what to print.
pub fn run(arguments: &[String], here: &Path) -> anyhow::Result<String> {
    let mut words = arguments.iter().map(String::as_str);
    match words.next() {
        Some("templates") => Ok(TEMPLATES.iter().map(|template| format!("{:<8} {}", template.name, template.summary)).collect::<Vec<_>>().join("\n")),
        Some("new") => {
            let (mut name, mut template, mut forge) = (None, "app", None);
            while let Some(word) = words.next() {
                match word {
                    "--template" | "-t" => template = words.next().context("--template needs a name; see `forge templates`")?,
                    "--forge" => {
                        let given = words.next().context("--forge needs a path or a git URL")?;
                        let is_git = given.starts_with("http://") || given.starts_with("https://") || given.starts_with("git@") || given.ends_with(".git");
                        forge = Some(if is_git { ForgeSource::Git(given.to_owned()) } else { ForgeSource::Path(std::path::absolute(given)?) });
                    }
                    flag if flag.starts_with('-') => bail!("unknown option `{flag}`\n\n{USAGE}"),
                    word if name.is_none() => name = Some(word),
                    extra => bail!("unexpected `{extra}`\n\n{USAGE}"),
                }
            }
            let name = name.with_context(|| format!("say what to call the app\n\n{USAGE}"))?;
            let forge = match forge.or_else(ForgeSource::this_checkout) {
                Some(forge) => forge,
                None => bail!("could not find Forge on this machine; say where it is with --forge <path or git url>"),
            };
            let folder = new_project(here, name, template, &forge)?;
            Ok(format!("Created {} from the `{template}` template.\n\n  cd {name}\n  cargo run", folder.display()))
        }
        Some("package") => {
            let (mut signing, mut dmg) = (package::Signing::AdHoc, false);
            while let Some(word) = words.next() {
                match word {
                    "--dmg" => dmg = true,
                    "--sign" => signing = package::Signing::Identity(words.next().context("--sign needs the name of a signing certificate")?.to_owned()),
                    other => bail!("unexpected `{other}`\n\n{USAGE}"),
                }
            }
            package::package(here, signing, dmg)
        }
        Some("help" | "--help" | "-h") | None => Ok(USAGE.to_owned()),
        Some(other) => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forge() -> ForgeSource {
        ForgeSource::this_checkout().expect("the tests run from a Forge checkout")
    }

    fn arguments(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn a_new_project_is_named_throughout_and_depends_on_forge() {
        let dir = tempfile::tempdir().unwrap();
        let message = run(&arguments(&["new", "trip-planner"]), dir.path()).unwrap();
        assert!(message.contains("cd trip-planner") && message.contains("`app` template"), "{message}");

        let folder = dir.path().join("trip-planner");
        let manifest = std::fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("name = \"trip-planner\""));
        assert!(manifest.contains("forge = { path = \"") && manifest.contains("/crates/forge\" }"), "{manifest}");
        let main_rs = std::fs::read_to_string(folder.join("src/main.rs")).unwrap();
        assert!(main_rs.contains("const APP_NAME: &str = \"Trip Planner\";"));
        // The app's data folder and keychain entries are its own.
        assert!(main_rs.contains("const APP_ID: &str = \"trip-planner\";"));
        assert!(!main_rs.contains("Template App") && !main_rs.contains("template-app"));
        assert!(folder.join(".gitignore").is_file() && folder.join("rust-toolchain.toml").is_file());
        // A new app can be built for shipping from the start.
        assert!(manifest.contains("[profile.dist]") && manifest.contains("lto = \"thin\""));
    }

    #[test]
    fn each_template_can_be_chosen_and_an_unknown_one_lists_the_choices() {
        let dir = tempfile::tempdir().unwrap();
        for template in TEMPLATES {
            let name = format!("try-{}", template.name);
            new_project(dir.path(), &name, template.name, &forge()).unwrap();
            let main_rs = std::fs::read_to_string(dir.path().join(&name).join("src/main.rs")).unwrap();
            assert!(main_rs.contains("fn main()"), "{}", template.name);
            assert!(!main_rs.contains("Template App"), "{}", template.name);
        }
        let listed = run(&arguments(&["templates"]), dir.path()).unwrap();
        assert!(listed.lines().count() == 3 && listed.starts_with("app "));

        let error = run(&arguments(&["new", "x", "--template", "game"]), dir.path()).unwrap_err().to_string();
        assert_eq!(error, "there is no template called `game`; choose one of: app, data, minimal");
    }

    #[test]
    fn nothing_already_there_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("mine")).unwrap();
        std::fs::write(dir.path().join("mine/notes.txt"), "keep me").unwrap();

        let error = new_project(dir.path(), "mine", "minimal", &forge()).unwrap_err().to_string();
        assert!(error.contains("already exists and is not empty"), "{error}");
        assert_eq!(std::fs::read_to_string(dir.path().join("mine/notes.txt")).unwrap(), "keep me");
        assert!(!dir.path().join("mine/Cargo.toml").exists());

        // An empty folder of that name is fine.
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        new_project(dir.path(), "empty", "minimal", &forge()).unwrap();
    }

    #[test]
    fn names_that_would_not_build_are_refused_with_the_rule() {
        for bad in ["", "My App", "9lives", "-x", "caf\u{e9}", "a/b", "forge", "test"] {
            assert!(check_name(bad).is_err(), "{bad:?} should be refused");
        }
        for good in ["a", "my-app", "crm_2", "x9"] {
            check_name(good).unwrap();
        }
        assert_eq!(title_of("my-crm_2"), "My Crm 2");
        let dir = tempfile::tempdir().unwrap();
        assert!(run(&arguments(&["new", "Bad Name"]), dir.path()).is_err());
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none(), "nothing should have been created");
    }

    #[test]
    fn forge_can_come_from_git_and_mistakes_get_the_usage() {
        let dir = tempfile::tempdir().unwrap();
        run(&arguments(&["new", "from-git", "--forge", "https://example.com/forge.git", "-t", "minimal"]), dir.path()).unwrap();
        let manifest = std::fs::read_to_string(dir.path().join("from-git/Cargo.toml")).unwrap();
        assert!(manifest.contains("forge = { git = \"https://example.com/forge.git\" }"));

        assert!(run(&arguments(&["new"]), dir.path()).unwrap_err().to_string().contains("say what to call the app"));
        assert!(run(&arguments(&["build"]), dir.path()).unwrap_err().to_string().contains("unknown command `build`"));
        assert!(run(&arguments(&["new", "a", "b"]), dir.path()).unwrap_err().to_string().contains("unexpected `b`"));
        assert!(run(&[], dir.path()).unwrap().starts_with("Usage:"));
    }

    /// Builds a generated project for real. It compiles the whole
    /// framework, so it only runs when asked for:
    /// `cargo test -p forge-cli -- --ignored`.
    #[test]
    #[ignore = "compiles a whole generated project"]
    fn a_generated_project_compiles() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let dir = tempfile::tempdir().unwrap();
        for template in TEMPLATES {
            let name = format!("gen-{}", template.name);
            let folder = new_project(dir.path(), &name, template.name, &forge()).unwrap();
            // The same dependency versions and build folder as the
            // workspace, so this checks the project and not the network.
            std::fs::copy(workspace.join("Cargo.lock"), folder.join("Cargo.lock")).unwrap();
            let status = std::process::Command::new("cargo")
                .args(["check", "--offline"])
                .current_dir(&folder)
                .env("CARGO_TARGET_DIR", workspace.join("target/generated"))
                .status()
                .unwrap();
            assert!(status.success(), "the `{}` template did not compile once generated", template.name);
        }
    }
}
