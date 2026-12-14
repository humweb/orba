//! `orba package`: turn an app into something a person can install.
//!
//! On macOS that is an `.app` bundle: the optimized program, an
//! `Info.plist` describing it, an icon, and a code signature, optionally
//! inside a `.dmg` disk image. Other platforms are not implemented yet.
//!
//! What the bundle says about the app comes from the app's `Cargo.toml`:
//!
//! ```toml
//! [package]
//! name = "trip-planner"
//! version = "1.2.0"
//!
//! [package.metadata.orba]
//! name = "Trip Planner"                  # shown under the icon; the title-cased package name if left out
//! identifier = "com.example.tripplanner" # must be yours and must not change between versions
//! url_schemes = ["tripplanner"]          # links it opens (tripplanner://…)
//! icon = "assets/icon.png"               # a square PNG, 1024 pixels a side
//! category = "public.app-category.productivity"
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};
use serde_json::Value;

use crate::title_of;

/// What a bundle says about its app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    /// The Cargo package, which is also the name of the program file.
    pub package: String,
    /// The name people see.
    pub name: String,
    /// A reverse-domain name that identifies the app to the system.
    pub identifier: String,
    pub version: String,
    /// A square PNG to make the icon from, if the app has one.
    pub icon: Option<PathBuf>,
    /// An App Store category, such as `public.app-category.productivity`.
    pub category: Option<String>,
    /// Whether the identifier was made up because none was given.
    pub identifier_assumed: bool,
    /// Link schemes the app opens (`myapp` for `myapp://…` links).
    pub url_schemes: Vec<String>,
}

impl AppInfo {
    /// Reads an app's details from `cargo metadata` output, for the
    /// package whose manifest is `manifest`.
    pub fn from_metadata(metadata: &Value, manifest: &Path) -> anyhow::Result<Self> {
        let packages = metadata["packages"].as_array().context("cargo reported no packages")?;
        let package = packages
            .iter()
            .find(|package| package["manifest_path"].as_str().is_some_and(|path| Path::new(path) == manifest))
            .with_context(|| format!("{} is not a package cargo knows about", manifest.display()))?;
        let name = package["name"].as_str().context("the package has no name")?.to_owned();
        let has_program = package["targets"].as_array().into_iter().flatten().any(|target| {
            target["name"] == name.as_str() && target["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        });
        if !has_program {
            bail!("`{name}` builds no program of its own name, so there is nothing to package");
        }
        let orba = &package["metadata"]["orba"];
        let text = |key: &str| orba[key].as_str().map(str::to_owned).filter(|value| !value.trim().is_empty());
        let identifier = text("identifier");
        let folder = manifest.parent().unwrap_or(Path::new("."));
        Ok(Self {
            name: text("name").unwrap_or_else(|| title_of(&name)),
            identifier_assumed: identifier.is_none(),
            // Letters, digits, hyphens and dots only, as the system requires.
            identifier: identifier.unwrap_or_else(|| format!("dev.orba.{}", name.replace('_', "-"))),
            version: package["version"].as_str().unwrap_or("0.1.0").to_owned(),
            icon: text("icon").map(|icon| folder.join(icon)),
            category: text("category"),
            url_schemes: orba["url_schemes"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(str::to_owned).collect(),
            package: name,
        })
    }

    /// The bundle's `Info.plist`.
    pub fn info_plist(&self) -> String {
        fn escape(text: &str) -> String {
            text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        }
        let mut entries = vec![
            ("CFBundleName", self.name.clone()),
            ("CFBundleDisplayName", self.name.clone()),
            ("CFBundleIdentifier", self.identifier.clone()),
            ("CFBundleExecutable", self.package.clone()),
            ("CFBundleVersion", self.version.clone()),
            ("CFBundleShortVersionString", self.version.clone()),
            ("CFBundlePackageType", "APPL".to_owned()),
            ("CFBundleInfoDictionaryVersion", "6.0".to_owned()),
            ("LSMinimumSystemVersion", "11.0".to_owned()),
        ];
        if self.icon.is_some() {
            entries.push(("CFBundleIconFile", "AppIcon".to_owned()));
        }
        if let Some(category) = &self.category {
            entries.push(("LSApplicationCategoryType", category.clone()));
        }
        let mut plist = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n",
        );
        for (key, value) in entries {
            plist.push_str(&format!("\t<key>{key}</key>\n\t<string>{}</string>\n", escape(&value)));
        }
        if !self.url_schemes.is_empty() {
            let schemes: String = self.url_schemes.iter().map(|s| format!("\t\t\t\t<string>{}</string>\n", escape(s))).collect();
            plist.push_str(&format!(
                "\t<key>CFBundleURLTypes</key>\n\t<array>\n\t\t<dict>\n\t\t\t<key>CFBundleURLName</key>\n\t\t\t<string>{}</string>\n\t\t\t<key>CFBundleURLSchemes</key>\n\t\t\t<array>\n{schemes}\t\t\t</array>\n\t\t</dict>\n\t</array>\n",
                escape(&self.identifier)
            ));
        }
        // Sharp on high-density displays, and willing to use the faster of two graphics cards.
        plist.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n\t<key>NSSupportsAutomaticGraphicsSwitching</key>\n\t<true/>\n</dict>\n</plist>\n");
        plist
    }
}

/// Runs a command to its end, with its output shown only if it fails.
fn run(command: &mut Command, doing: &str) -> anyhow::Result<()> {
    let output = command.output().with_context(|| format!("could not start the tool for {doing}"))?;
    if !output.status.success() {
        bail!("{doing} failed:\n{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }
    Ok(())
}

/// Makes a macOS icon file from a square PNG, in every size the system asks for.
fn make_icon(png: &Path, icns: &Path, scratch: &Path) -> anyhow::Result<()> {
    if !png.is_file() {
        bail!("the icon {} does not exist", png.display());
    }
    let iconset = scratch.join("AppIcon.iconset");
    let _ = std::fs::remove_dir_all(&iconset);
    std::fs::create_dir_all(&iconset)?;
    for size in [16u32, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let pixels = (size * scale).to_string();
            let out = iconset.join(format!("icon_{size}x{size}{suffix}.png"));
            run(Command::new("sips").args(["-z", &pixels, &pixels]).arg(png).arg("--out").arg(&out), "resizing the icon")?;
        }
    }
    run(Command::new("iconutil").args(["-c", "icns"]).arg(&iconset).arg("-o").arg(icns), "building the icon")?;
    let _ = std::fs::remove_dir_all(&iconset);
    Ok(())
}

/// How the bundle is signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signing {
    /// Signed with no identity. The app runs on the machine that built it
    /// and on others once their owner allows it, but cannot be notarized.
    AdHoc,
    /// Signed with a certificate from the keychain, named as `codesign`
    /// names it, such as `Developer ID Application: Acme Inc (ABCDE12345)`.
    Identity(String),
}

/// Builds `<out>/<Name>.app` around an already built program. Returns the
/// bundle's path. Anything already at that path is replaced.
pub fn bundle(info: &AppInfo, program: &Path, out: &Path, signing: &Signing) -> anyhow::Result<PathBuf> {
    if !cfg!(target_os = "macos") {
        bail!("packaging is only implemented for macOS so far");
    }
    if !program.is_file() {
        bail!("the built program {} is missing", program.display());
    }
    let app = out.join(format!("{}.app", info.name));
    let _ = std::fs::remove_dir_all(&app);
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS"))?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    std::fs::copy(program, contents.join("MacOS").join(&info.package)).context("could not copy the program into the bundle")?;
    std::fs::write(contents.join("Info.plist"), info.info_plist())?;
    if let Some(icon) = &info.icon {
        make_icon(icon, &contents.join("Resources/AppIcon.icns"), out)?;
    }

    let mut sign = Command::new("codesign");
    sign.args(["--force", "--sign"]);
    match signing {
        Signing::AdHoc => sign.arg("-"),
        // The hardened runtime and a timestamp are what notarization asks for.
        Signing::Identity(identity) => sign.arg(identity).args(["--options", "runtime", "--timestamp"]),
    };
    run(sign.arg(&app), "signing the app")?;
    run(Command::new("codesign").args(["--verify", "--strict"]).arg(&app), "checking the signature")?;
    Ok(app)
}

/// Puts a bundle in a compressed disk image beside it, with a shortcut to
/// the Applications folder to drag it onto. Returns the image's path.
pub fn disk_image(app: &Path, info: &AppInfo) -> anyhow::Result<PathBuf> {
    let out = app.parent().context("the bundle has no folder")?;
    let staging = out.join("dmg");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    // Copied with `ditto`, which keeps the signature and permissions intact.
    run(Command::new("ditto").arg(app).arg(staging.join(app.file_name().unwrap_or_default())), "copying the app")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("/Applications", staging.join("Applications"))?;
    let image = out.join(format!("{}-{}.dmg", info.name.replace(' ', "-"), info.version));
    let _ = std::fs::remove_file(&image);
    run(
        Command::new("hdiutil").args(["create", "-volname", &info.name, "-srcfolder"]).arg(&staging).args(["-ov", "-format", "UDZO"]).arg(&image),
        "making the disk image",
    )?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(image)
}

/// Builds and packages the app in `folder`. Returns a message saying what
/// was made and what, if anything, is still needed before giving it to others.
pub fn package(folder: &Path, signing: Signing, with_disk_image: bool) -> anyhow::Result<String> {
    if !cfg!(target_os = "macos") {
        bail!("packaging is only implemented for macOS so far");
    }
    let manifest = folder.join("Cargo.toml").canonicalize().with_context(|| format!("there is no Cargo.toml in {}", folder.display()))?;
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps", "--manifest-path"])
        .arg(&manifest)
        .output()
        .context("could not run cargo")?;
    if !output.status.success() {
        bail!("cargo could not read the project:\n{}", String::from_utf8_lossy(&output.stderr));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).context("cargo's description of the project could not be read")?;
    let info = AppInfo::from_metadata(&metadata, &manifest)?;
    let target = PathBuf::from(metadata["target_directory"].as_str().context("cargo reported no build folder")?);
    let workspace = PathBuf::from(metadata["workspace_root"].as_str().unwrap_or_default());

    // The shipping profile if the project defines it, otherwise a plain release build.
    let has_dist = std::fs::read_to_string(workspace.join("Cargo.toml")).is_ok_and(|manifest| manifest.contains("[profile.dist]"));
    let profile = if has_dist { "dist" } else { "release" };
    let status = Command::new("cargo")
        .args(["build", "--profile", profile, "--bin", &info.package, "--manifest-path"])
        .arg(&manifest)
        .status()
        .context("could not run cargo")?;
    if !status.success() {
        bail!("the app did not build");
    }

    let out = target.join("package");
    std::fs::create_dir_all(&out)?;
    let app = bundle(&info, &target.join(profile).join(&info.package), &out, &signing)?;
    let mut message = format!("Packaged {}", app.display());
    if with_disk_image {
        message.push_str(&format!("\n     and {}", disk_image(&app, &info)?.display()));
    }
    if info.identifier_assumed {
        message.push_str(&format!(
            "\n\nNo identifier is set, so `{}` was used. Before giving the app to anyone, set your own under\n[package.metadata.orba] in Cargo.toml; it must not change between versions.",
            info.identifier
        ));
    }
    if signing == Signing::AdHoc {
        message.push_str(
            "\n\nThe app is signed without an identity. It runs on this Mac; on another, macOS will refuse to open it\n\
             until its owner allows it in System Settings. To distribute it, sign with a Developer ID certificate\n\
             (`orba package --sign \"Developer ID Application: ...\"`) and have Apple notarize the result.",
        );
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn metadata(orba: Value) -> Value {
        json!({
            "packages": [
                {"name": "other", "version": "9.9.9", "manifest_path": "/work/other/Cargo.toml", "targets": [{"name": "other", "kind": ["bin"]}], "metadata": null},
                {"name": "trip_planner", "version": "1.2.0", "manifest_path": "/work/app/Cargo.toml",
                 "targets": [{"name": "trip_planner", "kind": ["bin"]}, {"name": "helper", "kind": ["lib"]}],
                 "metadata": {"orba": orba}},
            ],
        })
    }

    #[test]
    fn an_apps_details_come_from_its_manifest_with_sensible_defaults() {
        let given = AppInfo::from_metadata(
            &metadata(json!({"name": "Trip & Plan", "identifier": "com.acme.trips", "icon": "assets/icon.png", "category": "public.app-category.travel"})),
            Path::new("/work/app/Cargo.toml"),
        )
        .unwrap();
        assert_eq!(given.name, "Trip & Plan");
        assert_eq!((given.identifier.as_str(), given.identifier_assumed), ("com.acme.trips", false));
        assert_eq!(given.version, "1.2.0");
        assert_eq!(given.icon.as_deref(), Some(Path::new("/work/app/assets/icon.png")));

        let bare = AppInfo::from_metadata(&metadata(Value::Null), Path::new("/work/app/Cargo.toml")).unwrap();
        assert_eq!(bare.name, "Trip Planner");
        assert_eq!((bare.identifier.as_str(), bare.identifier_assumed), ("dev.orba.trip-planner", true));
        assert_eq!((bare.icon, bare.category), (None, None));

        assert!(AppInfo::from_metadata(&metadata(Value::Null), Path::new("/work/nowhere/Cargo.toml")).is_err());
        let library_only = json!({"packages": [{"name": "lib", "version": "1.0.0", "manifest_path": "/l/Cargo.toml", "targets": [{"name": "lib", "kind": ["lib"]}]}]});
        let error = AppInfo::from_metadata(&library_only, Path::new("/l/Cargo.toml")).unwrap_err().to_string();
        assert!(error.contains("nothing to package"), "{error}");
    }

    fn info() -> AppInfo {
        AppInfo {
            package: "trip_planner".into(),
            name: "Trip & Plan <2>".into(),
            identifier: "com.acme.trips".into(),
            version: "1.2.0".into(),
            icon: None,
            category: Some("public.app-category.travel".into()),
            identifier_assumed: false,
            url_schemes: Vec::new(),
        }
    }

    #[test]
    fn links_the_app_opens_are_declared_to_the_system() {
        let plist = AppInfo { url_schemes: vec!["trips".into()], ..info() }.info_plist();
        assert!(plist.contains("<key>CFBundleURLSchemes</key>"));
        assert!(plist.contains("<string>trips</string>"));
        assert!(!info().info_plist().contains("CFBundleURLTypes"));
    }

    #[test]
    fn the_info_plist_names_the_program_and_escapes_what_it_must() {
        let plist = info().info_plist();
        assert!(plist.contains("<key>CFBundleExecutable</key>\n\t<string>trip_planner</string>"));
        assert!(plist.contains("<key>CFBundleIdentifier</key>\n\t<string>com.acme.trips</string>"));
        assert!(plist.contains("<string>Trip &amp; Plan &lt;2&gt;</string>"));
        assert!(plist.contains("<key>LSApplicationCategoryType</key>"));
        // No icon was given, so none is promised.
        assert!(!plist.contains("CFBundleIconFile"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bundle_has_the_layout_macos_expects_and_a_valid_signature() {
        let dir = tempfile::tempdir().unwrap();
        // Any real program will do to stand in for the app's.
        let program = dir.path().join("trip_planner");
        std::fs::copy("/usr/bin/true", &program).unwrap();
        // A 1024-pixel icon, made by enlarging one of the system's.
        let icon = dir.path().join("icon.png");
        let made = Command::new("sips").args(["-s", "format", "png", "-z", "1024", "1024", "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericApplicationIcon.icns", "--out"]).arg(&icon).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let info = AppInfo { icon: Some(icon), name: "Trip Planner".into(), ..info() };

        let app = bundle(&info, &program, dir.path(), &Signing::AdHoc).unwrap();

        assert_eq!(app, dir.path().join("Trip Planner.app"));
        assert!(app.join("Contents/MacOS/trip_planner").is_file());
        assert!(std::fs::metadata(app.join("Contents/Resources/AppIcon.icns")).unwrap().len() > 10_000);
        // The system's own tools accept the plist and the signature.
        let lint = Command::new("plutil").arg("-lint").arg(app.join("Contents/Info.plist")).output().unwrap();
        assert!(lint.status.success(), "{}", String::from_utf8_lossy(&lint.stdout));
        let verify = Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&app).output().unwrap();
        assert!(verify.status.success(), "{}", String::from_utf8_lossy(&verify.stderr));
        let described = Command::new("codesign").args(["-dv"]).arg(&app).output().unwrap();
        let described = String::from_utf8_lossy(&described.stderr).to_string();
        assert!(described.contains("Identifier=com.acme.trips") && described.contains("Signature=adhoc"), "{described}");

        // Packaging again replaces the bundle rather than piling up.
        bundle(&info, &program, dir.path(), &Signing::AdHoc).unwrap();
        let image = disk_image(&app, &info).unwrap();
        assert_eq!(image.file_name().unwrap(), "Trip-Planner-1.2.0.dmg");
        let checked = Command::new("hdiutil").arg("verify").arg(&image).output().unwrap();
        assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));

        // A missing program or icon is reported, not packaged around.
        assert!(bundle(&info, &dir.path().join("absent"), dir.path(), &Signing::AdHoc).is_err());
        let no_icon = AppInfo { icon: Some(dir.path().join("absent.png")), ..info.clone() };
        assert!(bundle(&no_icon, &program, dir.path(), &Signing::AdHoc).unwrap_err().to_string().contains("does not exist"));
    }
}
