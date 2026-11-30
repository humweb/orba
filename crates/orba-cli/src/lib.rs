//! The `orba` command: start a new app from a working template.
//!
//! ```sh
//! orba new my-app                  # an app with an assistant
//! orba new my-console --template data
//! orba templates                   # what there is to choose from
//! orba skills                      # in an app's folder: add or refresh the guides and AI skills
//! orba package --dmg               # in an app's folder: make it installable
//! ```
//!
//! The templates are real crates in Orba's own workspace, built and
//! checked with everything else, so a new project starts from code that is
//! known to compile against the framework it was made with.

pub mod doctor;
pub mod package;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

/// A starting point for a new app.
pub struct Template {
    pub name: &'static str,
    pub summary: &'static str,
    main_rs: &'static str,
    /// Orba's features the template uses; nothing else is built.
    pub features: &'static [&'static str],
}

/// Every template, the default first.
pub const TEMPLATES: &[Template] = &[
    Template {
        name: "app",
        summary: "An app with pages, an assistant, a tool it can call, and settings. Needs no server.",
        main_rs: include_str!("../bundle/templates/app.rs"),
        features: &[],
    },
    Template {
        name: "data",
        summary: "A table of records with search, sort and a detail panel, plus a live log. No AI.",
        main_rs: include_str!("../bundle/templates/data.rs"),
        // Its records live in the app's own SQLite database.
        features: &["sqlite"],
    },
    Template {
        name: "minimal",
        summary: "One window and one view with a little state. The least there can be.",
        main_rs: include_str!("../bundle/templates/minimal.rs"),
        features: &[],
    },
];

/// The guides, as they are in Orba's `docs/` folder, and the schema of
/// theme files beside them.
const GUIDES: &[(&str, &str)] = &[
    ("README.md", include_str!("../bundle/docs/README.md")),
    ("getting-started.md", include_str!("../bundle/docs/getting-started.md")),
    ("views.md", include_str!("../bundle/docs/views.md")),
    ("app-shell.md", include_str!("../bundle/docs/app-shell.md")),
    ("data-grid.md", include_str!("../bundle/docs/data-grid.md")),
    ("assistant.md", include_str!("../bundle/docs/assistant.md")),
    ("agents-and-mcp.md", include_str!("../bundle/docs/agents-and-mcp.md")),
    ("data.md", include_str!("../bundle/docs/data.md")),
    ("testing.md", include_str!("../bundle/docs/testing.md")),
    ("packaging.md", include_str!("../bundle/docs/packaging.md")),
    ("design.md", include_str!("../bundle/docs/design.md")),
    ("settings.md", include_str!("../bundle/docs/settings.md")),
    ("localization.md", include_str!("../bundle/docs/localization.md")),
    ("themes.md", include_str!("../bundle/docs/themes.md")),
    // Named by theme files, so an editor can check them.
    ("theme.schema.json", include_str!("../bundle/docs/theme.schema.json")),
];

/// The skills for AI coding agents, as they are in Orba's `.claude/skills`.
const SKILLS: &[(&str, &str)] = &[
    ("orba-app", include_str!("../bundle/skills/orba-app.md")),
    ("orba-views", include_str!("../bundle/skills/orba-views.md")),
    ("orba-data-grid", include_str!("../bundle/skills/orba-data-grid.md")),
    ("orba-assistant", include_str!("../bundle/skills/orba-assistant.md")),
    ("orba-data", include_str!("../bundle/skills/orba-data.md")),
    ("orba-testing", include_str!("../bundle/skills/orba-testing.md")),
    ("orba-design", include_str!("../bundle/skills/orba-design.md")),
];

/// Where an app keeps its copy of the guides: apart from its own docs.
const GUIDES_FOLDER: &str = "docs/orba";

/// Notes for an AI coding agent opened in an app.
const AGENT_NOTES: &str = include_str!("../bundle/CLAUDE.md");

/// What [`install_guides`] did.
pub struct Installed {
    pub guides: usize,
    pub skills: usize,
    /// Whether `CLAUDE.md` was written. It is left alone if there is one.
    pub wrote_notes: bool,
}

/// Writes the guides, the skills and, if there is none, a `CLAUDE.md`
/// into the app in `folder`, so that an AI coding agent opened there
/// knows the framework. Guides and skills from an earlier version of
/// Orba are replaced; nothing else in the folder is touched.
pub fn install_guides(folder: &Path, title: &str) -> anyhow::Result<Installed> {
    let write = |path: PathBuf, content: &str| -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("could not create {}", parent.display()))?;
        }
        std::fs::write(&path, content).with_context(|| format!("could not write {}", path.display()))
    };
    // In Orba itself the guides are in `docs/`; in an app they sit in a
    // folder of their own, and what points at them says so.
    let pointed = |text: &str| text.replace("`docs/", &format!("`{GUIDES_FOLDER}/"));
    for (name, guide) in GUIDES {
        write(folder.join(GUIDES_FOLDER).join(name), guide)?;
    }
    for (name, skill) in SKILLS {
        write(folder.join(".claude/skills").join(name).join("SKILL.md"), &pointed(skill))?;
    }
    let notes = folder.join("CLAUDE.md");
    let wrote_notes = !notes.exists();
    if wrote_notes {
        write(notes, &pointed(AGENT_NOTES).replace(TEMPLATE_TITLE, title))?;
    }
    Ok(Installed { guides: GUIDES.len(), skills: SKILLS.len(), wrote_notes })
}

/// The names the templates use for themselves, replaced with the new app's.
const TEMPLATE_TITLE: &str = "Template App";
const TEMPLATE_ID: &str = "template-app";

/// Where Orba itself is, for the new project to depend on.
pub enum OrbaSource {
    /// A checkout on this machine.
    Path(PathBuf),
    /// A git repository.
    Git(String),
    /// The release on crates.io with this version.
    Published(String),
}

impl OrbaSource {
    /// The checkout this command was built from, if it is still there.
    pub fn this_checkout() -> Option<Self> {
        let orba = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.join("orba");
        orba.join("Cargo.toml").is_file().then(|| OrbaSource::Path(orba))
    }

    /// Where a new app should get Orba from when it is not told: the
    /// checkout this command was built from, if there is one, and
    /// otherwise the release this command is part of.
    pub fn default_source() -> Self {
        Self::this_checkout().unwrap_or_else(|| OrbaSource::Published(env!("CARGO_PKG_VERSION").to_owned()))
    }

    /// The `orba = ...` value for a manifest, with Orba's `features` on.
    fn dependency(&self, features: &[&str]) -> String {
        let source = match self {
            // Forward slashes work on every platform, and need no escaping.
            OrbaSource::Path(path) => format!("path = \"{}\"", path.display().to_string().replace('\\', "/")),
            OrbaSource::Git(url) => format!("git = \"{url}\""),
            OrbaSource::Published(version) => format!("version = \"{version}\""),
        };
        if features.is_empty() {
            // A plain version reads best on its own.
            if let OrbaSource::Published(version) = self {
                return format!("\"{version}\"");
            }
            return format!("{{ {source} }}");
        }
        let features: Vec<String> = features.iter().map(|feature| format!("\"{feature}\"")).collect();
        format!("{{ {source}, features = [{}] }}", features.join(", "))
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
    if ["test", "core", "std", "alloc", "proc_macro", "orba"].contains(&name) {
        bail!("`{name}` is taken by Rust or by Orba itself; choose another name");
    }
    Ok(())
}

/// The version of the UI toolkit this Orba was built with, kept beside
/// the templates.
fn kit_version() -> &'static str {
    include_str!("../bundle/kit-version.txt").trim()
}

/// Creates the project `name` in a new folder of that name inside `parent`.
/// Returns the folder. Refuses to write into a folder that has anything in it.
pub fn new_project(parent: &Path, name: &str, template: &str, orba: &OrbaSource) -> anyhow::Result<PathBuf> {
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
         # Turn on more of Orba with `features = [...]`: sqlite, postgres, mysql,\n\
         # sqlserver, mcp, agents, retrieval, sync. Only what is on is built.\n\
         orba = {}\nanyhow = \"1\"\n\
         # The UI toolkit, which Orba already builds on, named so that macros\n\
         # such as `orba::kit::actions!` work in the app. Keep it at Orba's version.\n\
         gpui-kit = \"{kit}\"\n\n\
         # For tests that drive a window. Keep it at the version Orba uses.\n\
         [dev-dependencies]\ngpui-kit = {{ version = \"{kit}\", features = [\"test-support\"] }}\n\n\
         # Dependencies are rarely debugged, and their debug info is most of a build's size.\n\
         [profile.dev.package.\"*\"]\ndebug = false\n\n\
         # For the build you ship: `cargo build --profile dist`.\n\
         [profile.dist]\ninherits = \"release\"\nlto = \"thin\"\ncodegen-units = 1\nstrip = true\n",
        orba.dependency(template.features),
        kit = kit_version()
    );
    let main_rs = template.main_rs.replace(TEMPLATE_TITLE, &title_of(name)).replace(TEMPLATE_ID, name);
    let files = [
        ("Cargo.toml", manifest),
        ("src/main.rs", main_rs),
        (".gitignore", "target\n.DS_Store\n".to_owned()),
        // Orba needs a recent compiler; pinning it spares a confusing error.
        ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.100\"\n".to_owned()),
    ];
    for (path, content) in files {
        std::fs::write(folder.join(path), content).with_context(|| format!("could not write {path}"))?;
    }
    install_guides(&folder, &title_of(name))?;
    Ok(folder)
}

const USAGE: &str = "\
Usage:
  orba new <name> [--template <template>] [--orba <path or git url>]
  orba templates
  orba skills
  orba package [--dmg] [--sign <identity>]
  orba doctor [--fix] [--build]

`new` starts an Orba app in a folder called <name>, with guides and
skills that teach an AI coding agent the framework.
`skills`, run in an app's folder, adds those or brings them up to date.
`package`, run in an app's folder, builds it for release and makes an
installable app from it (macOS only so far).
`doctor`, run in an app's folder, finds what makes its builds bigger or
slower than they need to be, and what makes it slow to use. `--fix` makes
the safe fixes to Cargo.toml; `--build` builds the shipping version and
says how big it is.";

/// Runs the command with `arguments` (without the program's own name) in
/// the folder `here`, returning what to print.
pub fn run(arguments: &[String], here: &Path) -> anyhow::Result<String> {
    let mut words = arguments.iter().map(String::as_str);
    match words.next() {
        Some("templates") => Ok(TEMPLATES.iter().map(|template| format!("{:<8} {}", template.name, template.summary)).collect::<Vec<_>>().join("\n")),
        Some("new") => {
            let (mut name, mut template, mut orba) = (None, "app", None);
            while let Some(word) = words.next() {
                match word {
                    "--template" | "-t" => template = words.next().context("--template needs a name; see `orba templates`")?,
                    "--orba" => {
                        let given = words.next().context("--orba needs a path or a git URL")?;
                        let is_git = given.starts_with("http://") || given.starts_with("https://") || given.starts_with("git@") || given.ends_with(".git");
                        orba = Some(if is_git { OrbaSource::Git(given.to_owned()) } else { OrbaSource::Path(std::path::absolute(given)?) });
                    }
                    flag if flag.starts_with('-') => bail!("unknown option `{flag}`\n\n{USAGE}"),
                    word if name.is_none() => name = Some(word),
                    extra => bail!("unexpected `{extra}`\n\n{USAGE}"),
                }
            }
            let name = name.with_context(|| format!("say what to call the app\n\n{USAGE}"))?;
            let orba = orba.unwrap_or_else(OrbaSource::default_source);
            let folder = new_project(here, name, template, &orba)?;
            Ok(format!("Created {} from the `{template}` template.\n\n  cd {name}\n  cargo run", folder.display()))
        }
        Some("skills") => {
            if let Some(extra) = words.next() {
                bail!("unexpected `{extra}`\n\n{USAGE}");
            }
            let manifest = std::fs::read_to_string(here.join("Cargo.toml")).context("there is no Cargo.toml here; run this in an app's folder")?;
            // The package's name, for the title of the notes.
            let name = manifest.lines().skip_while(|line| line.trim() != "[package]").find_map(|line| line.trim().strip_prefix("name").and_then(|rest| rest.trim_start().strip_prefix('='))).map(|name| name.trim().trim_matches('"').to_owned()).unwrap_or_else(|| "app".to_owned());
            let done = install_guides(here, &title_of(&name))?;
            Ok(format!(
                "Wrote {} guides to {GUIDES_FOLDER}/ and {} skills to .claude/skills/.\n{}",
                done.guides,
                done.skills,
                if done.wrote_notes { "Wrote CLAUDE.md." } else { "CLAUDE.md is yours and was left as it is." }
            ))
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
        Some("doctor") => {
            let (mut fix, mut build) = (false, false);
            for word in words {
                match word {
                    "--fix" => fix = true,
                    "--build" => build = true,
                    other => bail!("unexpected `{other}`\n\n{USAGE}"),
                }
            }
            let report = doctor::check(here)?;
            let mut text = doctor::render(&report);
            if fix && report.fixable() > 0 {
                let changed = doctor::fix(here, &report)?;
                text.push_str("\n\nFixed:\n");
                text.push_str(&changed.iter().map(|change| format!("  {change}")).collect::<Vec<_>>().join("\n"));
            }
            if build {
                text.push_str("\n\n");
                text.push_str(&doctor::measure(here, &report.app)?);
            }
            Ok(text)
        }
        Some("help" | "--help" | "-h") | None => Ok(USAGE.to_owned()),
        Some(other) => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orba() -> OrbaSource {
        OrbaSource::this_checkout().expect("the tests run from an Orba checkout")
    }

    fn arguments(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn a_new_project_is_named_throughout_and_depends_on_orba() {
        let dir = tempfile::tempdir().unwrap();
        let message = run(&arguments(&["new", "trip-planner"]), dir.path()).unwrap();
        assert!(message.contains("cd trip-planner") && message.contains("`app` template"), "{message}");

        let folder = dir.path().join("trip-planner");
        let manifest = std::fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("name = \"trip-planner\""));
        assert!(manifest.contains("orba = { path = \"") && manifest.contains("/crates/orba\" }"), "{manifest}");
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
            new_project(dir.path(), &name, template.name, &orba()).unwrap();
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

        let error = new_project(dir.path(), "mine", "minimal", &orba()).unwrap_err().to_string();
        assert!(error.contains("already exists and is not empty"), "{error}");
        assert_eq!(std::fs::read_to_string(dir.path().join("mine/notes.txt")).unwrap(), "keep me");
        assert!(!dir.path().join("mine/Cargo.toml").exists());

        // An empty folder of that name is fine.
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        new_project(dir.path(), "empty", "minimal", &orba()).unwrap();
    }

    #[test]
    fn names_that_would_not_build_are_refused_with_the_rule() {
        for bad in ["", "My App", "9lives", "-x", "caf\u{e9}", "a/b", "orba", "test"] {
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
    fn orba_can_come_from_git_and_mistakes_get_the_usage() {
        let dir = tempfile::tempdir().unwrap();
        run(&arguments(&["new", "from-git", "--orba", "https://example.com/orba.git", "-t", "minimal"]), dir.path()).unwrap();
        let manifest = std::fs::read_to_string(dir.path().join("from-git/Cargo.toml")).unwrap();
        assert!(manifest.contains("orba = { git = \"https://example.com/orba.git\" }"));

        assert!(run(&arguments(&["new"]), dir.path()).unwrap_err().to_string().contains("say what to call the app"));
        assert!(run(&arguments(&["build"]), dir.path()).unwrap_err().to_string().contains("unknown command `build`"));
        assert!(run(&arguments(&["new", "a", "b"]), dir.path()).unwrap_err().to_string().contains("unexpected `b`"));
        assert!(run(&[], dir.path()).unwrap().starts_with("Usage:"));
    }

    /// Builds a generated project for real. It compiles the whole
    /// framework, so it only runs when asked for:
    /// `cargo test -p orba-cli -- --ignored`.
    #[test]
    #[ignore = "compiles a whole generated project"]
    fn a_generated_project_compiles() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let dir = tempfile::tempdir().unwrap();
        for template in TEMPLATES {
            let name = format!("gen-{}", template.name);
            let folder = new_project(dir.path(), &name, template.name, &orba()).unwrap();
            // The same dependency versions and build folder as the
            // workspace, so this checks the project and not the network.
            std::fs::copy(workspace.join("Cargo.lock"), folder.join("Cargo.lock")).unwrap();
            // An app declares actions for its menus; the guide shows how.
            let main = folder.join("src/main.rs");
            let mut code = std::fs::read_to_string(&main).unwrap();
            code.push_str("\n/// An action of the app's own, as the guide shows for menus.\norba::kit::actions!(app, [Probe]);\n\n#[allow(dead_code)]\nfn probe_item() -> orba::kit::MenuItem {\n    orba::app::menu_item(\"Probe\", Probe)\n}\n");
            std::fs::write(&main, code).unwrap();
            let status = std::process::Command::new("cargo")
                .args(["check", "--offline"])
                .current_dir(&folder)
                .env("CARGO_TARGET_DIR", workspace.join("target/generated"))
                .status()
                .unwrap();
            assert!(status.success(), "the `{}` template did not compile once generated", template.name);
        }
    }

    #[test]
    fn a_new_app_comes_with_guides_and_skills_for_an_ai_agent() {
        let dir = tempfile::tempdir().unwrap();
        run(&arguments(&["new", "trip-planner"]), dir.path()).unwrap();
        let app = dir.path().join("trip-planner");

        // What a window test needs is already in the manifest, at Orba's version,
        // and the toolkit is named among the app's own dependencies too, so
        // its macros (`actions!`) work in the app.
        let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("\norba = ") && manifest.contains(&format!("\ngpui-kit = \"{}\"\n", kit_version())), "{manifest}");
        assert!(manifest.contains(&format!("gpui-kit = {{ version = \"{}\", features = [\"test-support\"] }}", kit_version())), "{manifest}");
        assert!(kit_version().starts_with(|first: char| first.is_ascii_digit()));

        // Notes that name the app and point at where its guides are.
        let notes = std::fs::read_to_string(app.join("CLAUDE.md")).unwrap();
        assert!(notes.starts_with("# Trip Planner"), "{notes}");
        assert!(notes.contains("`docs/orba/views.md`") && !notes.contains("`docs/views.md`"), "{notes}");

        // Every guide, each linking only to guides that are there.
        for (name, _) in GUIDES {
            let guide = std::fs::read_to_string(app.join("docs/orba").join(name)).unwrap();
            for link in guide.split("](").skip(1).filter_map(|rest| rest.split(')').next()).filter(|link| link.ends_with(".md") && !link.contains("://")) {
                assert!(app.join("docs/orba").join(link).is_file(), "{name} links to {link}, which is not there");
            }
        }

        // Every skill, in the form an agent reads: a name that matches its
        // folder, a description of when to use it, and guides that exist.
        for (name, _) in SKILLS {
            let skill = std::fs::read_to_string(app.join(".claude/skills").join(name).join("SKILL.md")).unwrap();
            let mut lines = skill.lines();
            assert_eq!(lines.next(), Some("---"), "{name}");
            assert_eq!(lines.next(), Some(format!("name: {name}").as_str()));
            let description = lines.next().unwrap().strip_prefix("description: ").unwrap_or_else(|| panic!("{name} has no description"));
            assert!(description.len() > 80 && description.len() <= 1024 && description.contains("Use "), "{name}: {description}");
            assert_eq!(lines.next(), Some("---"), "{name}");
            for mention in skill.split("`docs/").skip(1).filter_map(|rest| rest.split('`').next()) {
                assert!(app.join("docs").join(mention).is_file(), "{name} points at docs/{mention}, which is not there");
            }
            assert!(skill.contains("`docs/orba/"), "{name} points at no guide");
        }
    }

    #[test]
    fn skills_are_refreshed_in_an_app_without_touching_its_own_notes() {
        let dir = tempfile::tempdir().unwrap();
        run(&arguments(&["new", "ledger", "-t", "minimal"]), dir.path()).unwrap();
        let app = dir.path().join("ledger");
        // The app's own notes, an out-of-date guide, and a skill of the app's own.
        std::fs::write(app.join("CLAUDE.md"), "# Ledger\nOur own notes.\n").unwrap();
        std::fs::write(app.join("docs/orba/views.md"), "old").unwrap();
        std::fs::remove_dir_all(app.join(".claude/skills/orba-data")).unwrap();
        std::fs::create_dir_all(app.join(".claude/skills/ours")).unwrap();
        std::fs::write(app.join(".claude/skills/ours/SKILL.md"), "ours").unwrap();

        let said = run(&arguments(&["skills"]), &app).unwrap();
        assert!(said.contains("left as it is"), "{said}");
        assert_eq!(std::fs::read_to_string(app.join("CLAUDE.md")).unwrap(), "# Ledger\nOur own notes.\n");
        assert!(std::fs::read_to_string(app.join("docs/orba/views.md")).unwrap().starts_with("# Views and state"));
        assert!(app.join(".claude/skills/orba-data/SKILL.md").is_file());
        assert_eq!(std::fs::read_to_string(app.join(".claude/skills/ours/SKILL.md")).unwrap(), "ours");

        // With no notes there, they are written, named for the app.
        std::fs::remove_file(app.join("CLAUDE.md")).unwrap();
        let said = run(&arguments(&["skills"]), &app).unwrap();
        assert!(said.contains("Wrote CLAUDE.md"), "{said}");
        assert!(std::fs::read_to_string(app.join("CLAUDE.md")).unwrap().starts_with("# Ledger"));
        // Outside an app there is nothing to add them to.
        assert!(run(&arguments(&["skills"]), dir.path()).unwrap_err().to_string().contains("no Cargo.toml"));
    }

    #[test]
    fn an_installed_command_points_new_apps_at_the_published_release() {
        let dir = tempfile::tempdir().unwrap();
        let app = new_project(dir.path(), "from-release", "minimal", &OrbaSource::Published("1.2.3".into())).unwrap();
        let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("\norba = \"1.2.3\"\n"), "{manifest}");
        // A template that needs more of Orba turns it on, and only that.
        let data = new_project(dir.path(), "records", "data", &OrbaSource::Published("1.2.3".into())).unwrap();
        let manifest = std::fs::read_to_string(data.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("\norba = { version = \"1.2.3\", features = [\"sqlite\"] }\n"), "{manifest}");
        // Built from a checkout, as here, it points at the checkout.
        assert!(matches!(OrbaSource::default_source(), OrbaSource::Path(_)));
    }

    /// What the command writes into new apps is kept inside its own folder,
    /// because a published crate holds nothing from outside it. This checks
    /// those copies against the templates, guides and skills they are
    /// copies of. Run with `ORBA_UPDATE_BUNDLE=1` to bring them up to date.
    #[test]
    fn the_bundle_matches_the_templates_guides_and_skills() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        // A published copy of this crate has no repository around it.
        if !root.join("docs").is_dir() {
            return;
        }
        let bundle = Path::new(env!("CARGO_MANIFEST_DIR")).join("bundle");
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for template in TEMPLATES {
            pairs.push((root.join("templates").join(template.name).join("src/main.rs"), bundle.join("templates").join(format!("{}.rs", template.name))));
        }
        for (name, _) in GUIDES {
            pairs.push((root.join("docs").join(name), bundle.join("docs").join(name)));
        }
        for (name, _) in SKILLS {
            pairs.push((root.join(".claude/skills").join(name).join("SKILL.md"), bundle.join("skills").join(format!("{name}.md"))));
        }
        let update = std::env::var_os("ORBA_UPDATE_BUNDLE").is_some();
        let mut stale = Vec::new();
        for (source, copy) in &pairs {
            let wanted = std::fs::read_to_string(source).unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            if std::fs::read_to_string(copy).ok().as_deref() != Some(wanted.as_str()) {
                if update {
                    std::fs::write(copy, &wanted).unwrap();
                } else {
                    stale.push(copy.strip_prefix(&bundle).unwrap().display().to_string());
                }
            }
        }
        // Every guide and skill in the repository is one the command knows of.
        let guides = std::fs::read_dir(root.join("docs")).unwrap().count();
        let skills = std::fs::read_dir(root.join(".claude/skills")).unwrap().count();
        assert_eq!((guides, skills), (GUIDES.len(), SKILLS.len()), "a guide or skill was added without adding it to orba-cli");
        // And the toolkit's version is the workspace's.
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let kit = manifest.lines().find_map(|line| line.strip_prefix("gpui-kit = \"")).and_then(|rest| rest.split('"').next()).unwrap();
        assert_eq!(kit_version(), kit, "bundle/kit-version.txt is not the workspace's gpui-kit version");
        assert!(stale.is_empty(), "out of date in crates/orba-cli/bundle: {stale:?}\nRun: ORBA_UPDATE_BUNDLE=1 cargo test -p orba-cli bundle");
    }
}
