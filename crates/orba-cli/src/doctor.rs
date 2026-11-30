//! `orba doctor`: what makes an app's builds bigger or slower than they need
//! to be, and what makes it slower to use, with the fixes.
//!
//! It reads the app's `Cargo.toml` and its source; nothing is built unless
//! asked (`--build`), and nothing is changed unless asked (`--fix`). The
//! fixes it makes are the safe ones: settings in `Cargo.toml`, and Orba
//! features the code plainly does not use. It never turns off `sqlite`,
//! which would move where the app keeps its settings.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Value, value};

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    /// The size of the build that ships.
    Size,
    /// How long builds take, and how big the build folder grows.
    BuildSpeed,
    /// How quick the app is to use.
    Running,
}

impl Area {
    fn title(self) -> &'static str {
        match self {
            Area::Size => "Size of the build you ship",
            Area::BuildSpeed => "Build speed",
            Area::Running => "Speed of the running app",
        }
    }
}

/// How much a finding matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// As it should be.
    Good,
    /// Worth fixing.
    Problem,
    /// Worth considering; it has a cost too.
    Suggestion,
}

/// A change `--fix` can make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Give `[profile.dist]` what a shipping build needs.
    DistProfile,
    /// Build dependencies without debug info in debug builds.
    DependencyDebugInfo,
    /// Set Orba's features to these.
    Features(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub area: Area,
    pub level: Level,
    pub message: String,
    pub fix: Option<Fix>,
}

/// What `orba doctor` found in an app.
#[derive(Clone, Debug)]
pub struct Report {
    pub app: String,
    /// The manifest the profiles live in: the workspace's, for an app in one.
    pub profiles_manifest: PathBuf,
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn problems(&self) -> usize {
        self.findings.iter().filter(|finding| finding.level == Level::Problem).count()
    }

    pub fn fixable(&self) -> usize {
        self.findings.iter().filter(|finding| finding.fix.is_some()).count()
    }
}

/// Orba's features that `full` turns on.
const FULL: &[&str] = &["sqlite", "postgres", "mysql", "sqlserver", "mcp", "agents", "retrieval", "sync", "watch", "code"];

/// Calls that wait on the disk, the network or another program, which must
/// not be made while the window is being drawn.
const SLOW_IN_RENDER: &[(&str, &str)] = &[
    ("std::fs::", "reads or writes a file"),
    ("fs::read", "reads a file"),
    ("File::open", "opens a file"),
    ("read_to_string(", "reads a file"),
    ("block_on(", "waits for a future"),
    ("thread::sleep", "sleeps"),
    ("Command::new(", "runs a program"),
    (".query(", "queries a database"),
    ("reqwest::blocking", "waits on the network"),
    (".recv()", "waits on a channel"),
];

/// Looks the app in `folder` over.
pub fn check(folder: &Path) -> anyhow::Result<Report> {
    let manifest_path = folder.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).context("there is no Cargo.toml here; run this in an app's folder")?;
    let document: DocumentMut = manifest.parse().context("Cargo.toml could not be read")?;
    let app = document["package"]["name"].as_str().unwrap_or("app").to_owned();
    let profiles_manifest = workspace_manifest(folder).unwrap_or_else(|| manifest_path.clone());
    let profiles: DocumentMut = if profiles_manifest == manifest_path {
        document.clone()
    } else {
        std::fs::read_to_string(&profiles_manifest)?.parse().context("the workspace's Cargo.toml could not be read")?
    };
    let source = read_source(&folder.join("src"));
    let mut findings = Vec::new();
    check_dist_profile(&profiles, &profiles_manifest, &manifest_path, &mut findings);
    check_dev_profile(&profiles, &mut findings);
    check_features(&document, &source, &mut findings);
    check_kit_features(&document, &mut findings);
    check_render(&source, folder, &mut findings);
    if cfg!(target_os = "linux") && which("mold").is_none() && which("ld.lld").is_none() {
        findings.push(Finding {
            area: Area::BuildSpeed,
            level: Level::Suggestion,
            message: "Linking is the slowest step of a rebuild. Installing mold (or lld) and adding `-C link-arg=-fuse-ld=mold` to `.cargo/config.toml` makes it several times faster.".into(),
            fix: None,
        });
    }
    findings.sort_by_key(|finding| finding.area);
    Ok(Report { app, profiles_manifest, findings })
}

/// The manifest of the workspace `folder` belongs to, where profiles must
/// be set, if it is not the app's own.
fn workspace_manifest(folder: &Path) -> Option<PathBuf> {
    let output = Command::new("cargo").args(["metadata", "--no-deps", "--format-version", "1"]).current_dir(folder).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let root = PathBuf::from(metadata["workspace_root"].as_str()?);
    let ours = folder.canonicalize().ok()?;
    (root.canonicalize().ok()? != ours).then(|| root.join("Cargo.toml"))
}

fn check_dist_profile(profiles: &DocumentMut, profiles_manifest: &Path, manifest: &Path, findings: &mut Vec<Finding>) {
    let elsewhere = if profiles_manifest != manifest { format!(" (in the workspace's {})", profiles_manifest.display()) } else { String::new() };
    let Some(dist) = profiles.get("profile").and_then(|profile| profile.get("dist")) else {
        findings.push(Finding {
            area: Area::Size,
            level: Level::Problem,
            message: format!("There is no `[profile.dist]`{elsewhere}, the optimised build `orba package` makes. Without it, shipping builds are plain release builds: larger, and a little slower."),
            fix: Some(Fix::DistProfile),
        });
        return;
    };
    let mut missing = Vec::new();
    if !matches!(dist.get("lto").and_then(Item::as_value), Some(lto) if lto.as_str().is_some_and(|lto| lto == "thin" || lto == "fat") || lto.as_bool() == Some(true)) {
        missing.push("link-time optimisation (`lto = \"thin\"`)");
    }
    if dist.get("codegen-units").and_then(Item::as_integer) != Some(1) {
        missing.push("one codegen unit (`codegen-units = 1`)");
    }
    if !matches!(dist.get("strip").and_then(Item::as_value), Some(strip) if strip.as_bool() == Some(true) || strip.as_str() == Some("symbols")) {
        missing.push("stripped symbols (`strip = true`)");
    }
    if dist.get("debug").and_then(Item::as_value).is_some_and(|debug| debug.as_bool() == Some(true) || debug.as_str() == Some("full")) {
        missing.push("no debug info (`debug = true` makes it several times larger)");
    }
    if dist.get("opt-level").and_then(Item::as_value).is_some_and(|level| level.as_integer().is_some_and(|level| level < 2)) {
        missing.push("full optimisation (`opt-level` is below 2)");
    }
    if missing.is_empty() {
        findings.push(Finding { area: Area::Size, level: Level::Good, message: "`[profile.dist]` has link-time optimisation, one codegen unit and stripped symbols.".into(), fix: None });
    } else {
        findings.push(Finding {
            area: Area::Size,
            level: Level::Problem,
            message: format!("`[profile.dist]`{elsewhere} lacks {}.", missing.join(", ")),
            fix: Some(Fix::DistProfile),
        });
    }
}

fn check_dev_profile(profiles: &DocumentMut, findings: &mut Vec<Finding>) {
    let dependencies = profiles.get("profile").and_then(|profile| profile.get("dev")).and_then(|dev| dev.get("package")).and_then(|package| package.get("*"));
    let debug_off = dependencies.and_then(|all| all.get("debug")).and_then(Item::as_value).is_some_and(|debug| debug.as_bool() == Some(false) || debug.as_integer() == Some(0) || debug.as_str() == Some("none"));
    if debug_off {
        findings.push(Finding { area: Area::BuildSpeed, level: Level::Good, message: "Dependencies are built without debug info in debug builds.".into(), fix: None });
    } else {
        findings.push(Finding {
            area: Area::BuildSpeed,
            level: Level::Problem,
            message: "Dependencies are built with debug info, which is most of the build folder's size and slows linking; they are rarely debugged. (`[profile.dev.package.\"*\"]` `debug = false`)".into(),
            fix: Some(Fix::DependencyDebugInfo),
        });
    }
    let optimised = dependencies.and_then(|all| all.get("opt-level")).and_then(Item::as_integer).is_some_and(|level| level >= 1);
    if !optimised {
        findings.push(Finding {
            area: Area::Running,
            level: Level::Suggestion,
            message: "Debug builds run the UI toolkit unoptimised, so scrolling and resizing can stutter while developing. `opt-level = 1` under `[profile.dev.package.\"*\"]` makes them smooth, at the cost of a slower first build (dependencies are built once and kept).".into(),
            fix: None,
        });
    }
}

/// Orba's dependency entry in `[dependencies]`, and the features it turns on.
fn orba_features(document: &DocumentMut) -> Option<Vec<String>> {
    let entry = document.get("dependencies")?.get("orba")?;
    let features = match entry {
        Item::Value(Value::InlineTable(table)) => table.get("features").and_then(Value::as_array).cloned(),
        Item::Table(table) => table.get("features").and_then(Item::as_array).cloned(),
        _ => None,
    };
    Some(features.map(|features| features.iter().filter_map(|feature| feature.as_str().map(str::to_owned)).collect()).unwrap_or_default())
}

/// The parts of Orba the code names: `orba::db`, and those in
/// `use orba::{db, mcp::Server}`.
fn orba_modules(source: &[(PathBuf, String)]) -> Vec<String> {
    let mut modules = Vec::new();
    for (_, text) in source {
        let mut rest = text.as_str();
        while let Some(at) = rest.find("orba::") {
            rest = &rest[at + "orba::".len()..];
            if let Some(group) = rest.strip_prefix('{') {
                let end = group.find('}').unwrap_or(group.len());
                for part in group[..end].split(',') {
                    let name: String = part.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    if !name.is_empty() {
                        modules.push(name);
                    }
                }
            } else {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !name.is_empty() {
                    modules.push(name);
                }
            }
        }
    }
    modules.sort();
    modules.dedup();
    modules
}

fn check_features(document: &DocumentMut, source: &[(PathBuf, String)], findings: &mut Vec<Finding>) {
    let Some(features) = orba_features(document) else { return };
    let modules = orba_modules(source);
    let names = |module: &str| modules.iter().any(|used| used == module);
    let says = |text: &str| source.iter().any(|(_, file)| file.contains(text));
    // Features whose use shows in the code; the rest (sqlite keeps the
    // settings, agents adds providers to settings) cannot be judged by it.
    let unused = |feature: &str| match feature {
        "postgres" | "mysql" | "sqlserver" => !names("db"),
        "mcp" => !names("mcp") && !says("mcp_server("),
        "retrieval" => !names("retrieval"),
        "sync" => !names("sync"),
        "watch" => true,
        "code" if features.iter().any(|feature| feature == "full") => !(says("code_editor(") || says(".language(") || says("EditorState")),
        _ => false,
    };
    let reason = |feature: &str| match feature {
        "postgres" | "mysql" | "sqlserver" => format!("`{feature}` builds a database driver, but nothing uses `orba::db`"),
        "mcp" => "`mcp` builds the MCP client, but nothing uses `orba::mcp`".to_owned(),
        "retrieval" => "`retrieval` builds document search, but nothing uses `orba::retrieval`".to_owned(),
        "sync" => "`sync` builds document syncing, but nothing uses `orba::sync`".to_owned(),
        "watch" => "`watch` does nothing any more (file watching is always there)".to_owned(),
        "code" => "`code` builds code highlighting, but no editor names a language".to_owned(),
        _ => String::new(),
    };
    let expanded: Vec<String> = if features.iter().any(|feature| feature == "full") {
        let mut all: Vec<String> = features.iter().filter(|feature| *feature != "full").cloned().collect();
        all.extend(FULL.iter().map(|feature| (*feature).to_owned()));
        all.dedup();
        all
    } else {
        features.clone()
    };
    let removed: Vec<&String> = expanded.iter().filter(|feature| unused(feature)).collect();
    let mut kept: Vec<String> = expanded.iter().filter(|feature| !unused(feature)).cloned().collect();
    // `retrieval` and `sync` turn on `sqlite`, where settings are kept; it
    // stays on when they go.
    if removed.iter().any(|feature| *feature == "retrieval" || *feature == "sync") && !kept.iter().any(|feature| feature == "sqlite") {
        kept.insert(0, "sqlite".to_owned());
    }
    kept.sort_by_key(|feature| FULL.iter().position(|known| known == feature).unwrap_or(usize::MAX));
    kept.dedup();
    if features.iter().any(|feature| feature == "full") {
        let dropping = if removed.is_empty() { String::new() } else { format!(" The code does not use {}.", removed.iter().map(|feature| format!("`{feature}`")).collect::<Vec<_>>().join(", ")) };
        findings.push(Finding {
            area: Area::Size,
            level: Level::Problem,
            message: format!("Orba's `full` feature builds every database driver, agents, MCP, document search and syncing.{dropping} Listing what the app uses instead: {}.", kept.join(", ")),
            fix: Some(Fix::Features(kept)),
        });
    } else if !removed.is_empty() {
        findings.push(Finding {
            area: Area::Size,
            level: Level::Problem,
            message: format!("{}. Turning {} off makes the build smaller and quicker.", removed.iter().map(|feature| reason(feature)).collect::<Vec<_>>().join("; "), if removed.len() == 1 { "it" } else { "them" }),
            fix: Some(Fix::Features(kept)),
        });
    } else {
        findings.push(Finding { area: Area::Size, level: Level::Good, message: format!("Orba's features ({}) are all ones the app can use.", if features.is_empty() { "none".to_owned() } else { features.join(", ") }), fix: None });
    }
    // A code editor asks for highlighting by naming a language.
    let shows_code = says("code_editor(") || says(".language(") || says("EditorState");
    if expanded.iter().any(|feature| feature == "code") && !shows_code {
        findings.push(Finding {
            area: Area::Size,
            level: Level::Suggestion,
            message: "`code` builds code highlighting, but no editor names a language (`.language(..)`, `code_editor(true)`). If the app shows no code, turning it off saves the parser.".into(),
            fix: None,
        });
    }
}

fn check_kit_features(document: &DocumentMut, findings: &mut Vec<Finding>) {
    let entry = document.get("dependencies").and_then(|dependencies| dependencies.get("gpui-kit"));
    let features: Vec<String> = match entry {
        Some(Item::Value(Value::InlineTable(table))) => table.get("features").and_then(Value::as_array).map(|array| array.iter().filter_map(|feature| feature.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        Some(Item::Table(table)) => table.get("features").and_then(Item::as_array).map(|array| array.iter().filter_map(|feature| feature.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        _ => Vec::new(),
    };
    if features.iter().any(|feature| feature == "tree-sitter-languages") {
        findings.push(Finding {
            area: Area::Size,
            level: Level::Suggestion,
            message: "GPUI Kit's `tree-sitter-languages` builds 35 language grammars. Listing only the languages the app shows (such as `tree-sitter-rust`) makes the build much smaller.".into(),
            fix: None,
        });
    }
    if features.iter().any(|feature| feature == "inspector" || feature == "profiler") {
        findings.push(Finding {
            area: Area::Running,
            level: Level::Suggestion,
            message: "GPUI Kit's `inspector` or `profiler` feature is on in the app's own dependencies, so it ships too. Keep it behind a feature of the app's for development.".into(),
            fix: None,
        });
    }
}

/// Every Rust file under `folder`, with its text.
fn read_source(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                files.push((path, text));
            }
        }
    }
    files.sort();
    files
}

/// The bodies of the `render` functions in a file: where each starts (a
/// line number) and its text.
fn render_bodies(text: &str) -> Vec<(usize, &str)> {
    let mut bodies = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("fn render(") {
        let start = from + at;
        let Some(open) = text[start..].find('{').map(|open| start + open) else { break };
        let mut depth = 0;
        let mut end = text.len();
        for (offset, c) in text[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        bodies.push((text[..open].matches('\n').count() + 1, &text[open..end]));
        from = end.max(start + 1);
    }
    bodies
}

fn check_render(source: &[(PathBuf, String)], folder: &Path, findings: &mut Vec<Finding>) {
    let mut slow = Vec::new();
    for (path, text) in source {
        for (line, body) in render_bodies(text) {
            for (call, what) in SLOW_IN_RENDER {
                // Closures in render (a click handler) run later, not while drawing,
                // so only calls outside `move |` and `cx.listener(` count.
                for (at, _) in body.match_indices(call) {
                    let before = &body[..at];
                    if !inside_closure(before) {
                        let file = path.strip_prefix(folder).unwrap_or(path).display().to_string();
                        let place = format!("{file}:{}", line + before.matches('\n').count());
                        // One report a line, for the first call found on it.
                        if !slow.iter().any(|(at, _): &(String, String)| *at == place) {
                            slow.push((place, format!("{what} (`{}`)", call.trim_end_matches('('))));
                        }
                    }
                }
            }
        }
    }
    slow.sort();
    let slow: Vec<String> = slow.into_iter().map(|(place, what)| format!("{place} {what}")).collect();
    if slow.is_empty() {
        findings.push(Finding { area: Area::Running, level: Level::Good, message: "No `render` waits on the disk, the network or another program.".into(), fix: None });
    } else {
        findings.push(Finding {
            area: Area::Running,
            level: Level::Problem,
            message: format!(
                "Drawing waits here, so the window freezes until each call returns. Load in `cx.spawn` or with `orba::task::Loader` and draw what was loaded:\n{}",
                slow.iter().map(|place| format!("      {place}")).collect::<Vec<_>>().join("\n")
            ),
            fix: None,
        });
    }
}

/// Whether the end of `before` is inside a closure given as an argument
/// (`.on_click(move |..| ..)`, `cx.listener(|..| ..)`, `cx.spawn(async ..)`),
/// which runs later rather than while drawing.
fn inside_closure(before: &str) -> bool {
    // For each open parenthesis, whether a closure starts inside it.
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (index, c) in before.char_indices() {
        match c {
            '(' => open.push((index, false)),
            ')' => {
                open.pop();
            }
            '|' => {
                if let Some((start, closure)) = open.last_mut() {
                    let argument = before[*start + 1..index].trim();
                    if argument.is_empty() || argument == "move" || argument.ends_with(',') || argument.ends_with(", move") {
                        *closure = true;
                    }
                }
            }
            _ => {}
        }
        if c == 'a'
            && before[index..].starts_with("async")
            && let Some((start, closure)) = open.last_mut()
            && before[*start + 1..index].trim().is_empty()
        {
            *closure = true;
        }
    }
    open.iter().any(|(_, closure)| *closure)
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|folder| folder.join(program)).find(|path| path.is_file()))
}

/// Makes the fixes the report offers. Returns what was changed.
pub fn fix(folder: &Path, report: &Report) -> anyhow::Result<Vec<String>> {
    let manifest_path = folder.join("Cargo.toml");
    let mut changed = Vec::new();
    let edit = |path: &Path, change: &mut dyn FnMut(&mut DocumentMut)| -> anyhow::Result<()> {
        let mut document: DocumentMut = std::fs::read_to_string(path)?.parse()?;
        change(&mut document);
        std::fs::write(path, document.to_string())?;
        Ok(())
    };
    for finding in &report.findings {
        match &finding.fix {
            Some(Fix::DistProfile) => {
                edit(&report.profiles_manifest, &mut |document| {
                    let dist = profile_table(document, &["dist"]);
                    if !dist.contains_key("inherits") {
                        dist["inherits"] = value("release");
                    }
                    dist["lto"] = value("thin");
                    dist["codegen-units"] = value(1);
                    dist["strip"] = value(true);
                    dist.remove("debug");
                    if dist.get("opt-level").and_then(Item::as_integer).is_some_and(|level| level < 2) {
                        dist.remove("opt-level");
                    }
                })?;
                changed.push("Set `[profile.dist]` to thin LTO, one codegen unit and stripped symbols.".to_owned());
            }
            Some(Fix::DependencyDebugInfo) => {
                edit(&report.profiles_manifest, &mut |document| {
                    profile_table(document, &["dev", "package", "*"])["debug"] = value(false);
                })?;
                changed.push("Turned off debug info for dependencies in debug builds.".to_owned());
            }
            Some(Fix::Features(features)) => {
                edit(&manifest_path, &mut |document| set_orba_features(document, features))?;
                changed.push(format!("Set Orba's features to: {}.", if features.is_empty() { "none".to_owned() } else { features.join(", ") }));
            }
            None => {}
        }
    }
    Ok(changed)
}

/// `[profile.<path>]`, made if it is not there, with the tables above it
/// left out of the file (`[profile.dist]`, not `[profile]`).
fn profile_table<'a>(document: &'a mut DocumentMut, path: &[&str]) -> &'a mut toml_edit::Table {
    let mut table = document.as_table_mut().entry("profile").or_insert_with(|| {
        let mut table = toml_edit::Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    for (index, key) in path.iter().enumerate() {
        let last = index == path.len() - 1;
        let current = table.as_table_mut().expect("profiles are tables");
        table = current.entry(key).or_insert_with(|| {
            let mut table = toml_edit::Table::new();
            table.set_implicit(!last);
            Item::Table(table)
        });
    }
    table.as_table_mut().expect("profiles are tables")
}

fn set_orba_features(document: &mut DocumentMut, features: &[String]) {
    let array: Array = features.iter().map(String::as_str).collect();
    let Some(entry) = document.get_mut("dependencies").and_then(|dependencies| dependencies.get_mut("orba")) else { return };
    match entry {
        Item::Value(Value::InlineTable(table)) => {
            if features.is_empty() {
                table.remove("features");
            } else {
                table.insert("features", Value::Array(array));
            }
        }
        Item::Table(table) => {
            if features.is_empty() {
                table.remove("features");
            } else {
                table["features"] = value(array);
            }
        }
        Item::Value(Value::String(version)) if !features.is_empty() => {
            let mut table = InlineTable::new();
            table.insert("version", Value::from(version.value().as_str()));
            table.insert("features", Value::Array(array));
            *entry = Item::Value(Value::InlineTable(table));
        }
        _ => {}
    }
}

/// Builds the shipping version and reports its size, and the crates that
/// take the most room if `cargo bloat` is installed.
pub fn measure(folder: &Path, app: &str) -> anyhow::Result<String> {
    let status = Command::new("cargo").args(["build", "--profile", "dist"]).current_dir(folder).status().context("cargo could not be run")?;
    if !status.success() {
        bail!("the build failed");
    }
    let output = Command::new("cargo").args(["metadata", "--no-deps", "--format-version", "1"]).current_dir(folder).output()?;
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let target = PathBuf::from(metadata["target_directory"].as_str().context("cargo did not say where it builds")?);
    let program = target.join("dist").join(if cfg!(windows) { format!("{app}.exe") } else { app.to_owned() });
    let size = std::fs::metadata(&program).with_context(|| format!("{} was not built", program.display()))?.len();
    let mut text = format!("The shipping build ({}) is {:.1} MB.", program.display(), size as f64 / 1_000_000.0);
    if which("cargo-bloat").is_some() {
        let bloat = Command::new("cargo").args(["bloat", "--profile", "dist", "--crates", "-n", "12"]).current_dir(folder).output();
        if let Ok(bloat) = bloat
            && bloat.status.success()
        {
            text.push_str("\n\nThe crates that take the most room:\n");
            text.push_str(&String::from_utf8_lossy(&bloat.stdout));
        }
    } else {
        text.push_str("\nInstall cargo-bloat (`cargo install cargo-bloat`) to see which crates take the most room.");
    }
    Ok(text)
}

/// The report as text to print.
pub fn render(report: &Report) -> String {
    let mut text = format!("Build doctor for {}\n", report.app);
    let mut area = None;
    for finding in &report.findings {
        if area != Some(finding.area) {
            area = Some(finding.area);
            text.push_str(&format!("\n{}\n", finding.area.title()));
        }
        let mark = match finding.level {
            Level::Good => "✓",
            Level::Problem => "✗",
            Level::Suggestion => "·",
        };
        let fixable = if finding.fix.is_some() { " [--fix]" } else { "" };
        text.push_str(&format!("  {mark} {}{fixable}\n", finding.message));
    }
    let problems = report.problems();
    text.push('\n');
    text.push_str(&match (problems, report.fixable()) {
        (0, 0) => "Nothing to fix.".to_owned(),
        (0, fixable) => format!("No problems; `orba doctor --fix` makes {fixable} small improvement{}.", if fixable == 1 { "" } else { "s" }),
        (problems, 0) => format!("{problems} problem{} to fix by hand.", if problems == 1 { "" } else { "s" }),
        (problems, fixable) => format!("{problems} problem{}; `orba doctor --fix` fixes {fixable} of the findings.", if problems == 1 { "" } else { "s" }),
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_are_found_in_paths_and_use_groups() {
        let source = vec![(PathBuf::from("a.rs"), "use orba::{db::Connection, mcp};\nfn f() { orba::sync::go(); }".to_owned())];
        assert_eq!(orba_modules(&source), ["db", "mcp", "sync"]);
    }

    #[test]
    fn render_bodies_are_found_and_handlers_are_not_drawing() {
        let text = "impl Render for A {\n    fn render(&mut self) -> impl IntoElement {\n        let text = std::fs::read_to_string(\"x\");\n        div().on_click(move |_, _, _| { std::fs::write(\"y\", \"\"); })\n    }\n}\n";
        let bodies = render_bodies(text);
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].0, 2);
        let mut findings = Vec::new();
        check_render(&[(PathBuf::from("src/a.rs"), text.to_owned())], Path::new(""), &mut findings);
        assert_eq!(findings[0].level, Level::Problem);
        assert!(findings[0].message.contains("src/a.rs:3 reads or writes a file"), "{}", findings[0].message);
        // The click handler's write is not counted.
        assert!(!findings[0].message.contains(":4"), "{}", findings[0].message);
    }

    fn new_app(parent: &Path) -> PathBuf {
        let orba = crate::OrbaSource::this_checkout().expect("the tests run from an Orba checkout");
        crate::new_project(parent, "trip-planner", "minimal", &orba).unwrap()
    }

    #[test]
    fn a_new_app_has_nothing_to_fix() {
        let dir = tempfile::tempdir().unwrap();
        let app = new_app(dir.path());
        let report = check(&app).unwrap();
        assert_eq!(report.problems(), 0, "{}", render(&report));
        assert_eq!(report.fixable(), 0, "{}", render(&report));
        assert!(render(&report).ends_with("Nothing to fix."));
    }

    #[test]
    fn a_neglected_app_is_found_out_and_the_safe_fixes_are_made() {
        let dir = tempfile::tempdir().unwrap();
        let app = new_app(dir.path());
        let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        // Everything turned on, and the profiles taken out.
        let orba_line = manifest.lines().find(|line| line.starts_with("orba = ")).unwrap().to_owned();
        let everything = orba_line.replace("}", ", features = [\"full\"] }");
        let neglected = manifest.replace(&orba_line, &everything);
        let neglected = neglected[..neglected.find("# Dependencies are rarely debugged").unwrap()].to_owned() + "# A comment of the developer's.\n";
        std::fs::write(app.join("Cargo.toml"), &neglected).unwrap();
        std::fs::write(
            app.join("src/main.rs"),
            "use orba::kit::*;\nstruct Notes;\nimpl Render for Notes {\n    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {\n        let text = std::fs::read_to_string(\"notes.txt\").unwrap_or_default();\n        div().child(text)\n    }\n}\nfn main() {}\n",
        )
        .unwrap();

        let report = check(&app).unwrap();
        let text = render(&report);
        assert_eq!(report.problems(), 4, "{text}");
        assert!(text.contains("There is no `[profile.dist]`"), "{text}");
        assert!(text.contains("built with debug info"), "{text}");
        assert!(text.contains("`full` feature"), "{text}");
        assert!(text.contains("src/main.rs:5 reads or writes a file"), "{text}");

        let changed = fix(&app, &report).unwrap();
        assert_eq!(changed.len(), 3, "{changed:?}");
        let fixed = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        assert!(fixed.contains("# A comment of the developer's."), "{fixed}");
        assert!(fixed.contains("[profile.dist]") && fixed.contains("lto = \"thin\"") && fixed.contains("codegen-units = 1") && fixed.contains("strip = true"), "{fixed}");
        assert!(fixed.contains("[profile.dev.package.\"*\"]") && fixed.contains("debug = false"), "{fixed}");
        assert!(!fixed.contains("[profile]\n"), "{fixed}");
        // What the code may use stays (sqlite keeps the settings; agents adds
        // providers by itself); drivers, MCP, search, syncing and highlighting go.
        assert!(fixed.contains("features = [\"sqlite\", \"agents\"]"), "{fixed}");

        // Only what has to be fixed by hand is left.
        let again = check(&app).unwrap();
        assert_eq!(again.problems(), 1, "{}", render(&again));
        assert_eq!(again.fixable(), 0, "{}", render(&again));
    }

    #[test]
    fn unused_search_goes_but_the_settings_database_it_brought_stays() {
        let dir = tempfile::tempdir().unwrap();
        let app = new_app(dir.path());
        let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        let orba_line = manifest.lines().find(|line| line.starts_with("orba = ")).unwrap().to_owned();
        std::fs::write(app.join("Cargo.toml"), manifest.replace(&orba_line, &orba_line.replace("}", ", features = [\"retrieval\", \"watch\"] }"))).unwrap();
        let report = check(&app).unwrap();
        assert!(render(&report).contains("nothing uses `orba::retrieval`"), "{}", render(&report));
        fix(&app, &report).unwrap();
        assert!(std::fs::read_to_string(app.join("Cargo.toml")).unwrap().contains("features = [\"sqlite\"]"));
    }

    #[test]
    fn an_app_in_a_workspace_has_its_profiles_fixed_in_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[workspace]\nmembers = [\"trip-planner\"]\nresolver = \"3\"\n").unwrap();
        let app = new_app(dir.path());
        let report = check(&app).unwrap();
        assert_eq!(report.profiles_manifest.canonicalize().unwrap(), dir.path().join("Cargo.toml").canonicalize().unwrap());
        // The app's own profiles are ignored by cargo in a workspace.
        assert!(render(&report).contains("in the workspace's"), "{}", render(&report));
        fix(&app, &report).unwrap();
        let root = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
        assert!(root.contains("[profile.dist]") && root.contains("[workspace]"), "{root}");
        assert_eq!(check(&app).unwrap().problems(), 0);
    }
}
