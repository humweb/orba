//! Themes shared between apps: the themes folder, importing and exporting,
//! the theme editor, and the schema of theme files.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Colorize as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window, WindowOptions};
use orba::data::Settings;
use orba::density::{self, Density};
use orba::models::AppSettings;
use orba::settings::SettingsPage;
use orba::theme::{self, Appearance, Source};

/// A theme the app ships.
const ACME: &str = r##"{ "name": "Acme", "themes": [{ "name": "Acme Dark", "mode": "dark", "colors": { "background": "#101828", "primary.background": "#7c3aed" } }] }"##;

/// A theme of the user's, with Orba's part.
const OCEAN: &str = r##"{ "name": "Ocean", "themes": [{
  "name": "Ocean", "mode": "dark", "radius": 10,
  "colors": { "background": "#0a2540", "primary.background": "#00d4ff" },
  "orba": { "density": "compact", "look": { "sidebar_width": 260 } }
}] }"##;

/// An empty folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("orba-themes-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

struct App1 {
    window: AnyWindowHandle,
    page: Entity<SettingsPage>,
}

impl App1 {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap()
    }

    fn editor(&self, cx: &mut TestAppContext) -> Entity<theme::ThemeEditor> {
        self.page.read_with(cx, |page, _| page.theme_editor().clone())
    }

    fn edit(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut theme::ThemeEditor, &mut Window, &mut gpui_kit::Context<theme::ThemeEditor>)) {
        let editor = self.editor(cx);
        cx.update_window(self.window, |_, window, cx| editor.update(cx, |editor, cx| f(editor, window, cx))).unwrap();
        cx.run_until_parked();
    }
}

/// An app as `Orba::run` sets one up: its own theme, the themes folder, the
/// user's saved choices, and the settings page open.
fn open(cx: &mut TestAppContext, settings: &Settings, folder: &Path) -> App1 {
    // The folder is watched by the system, from a thread of its own.
    cx.executor().allow_parking();
    let (window, page) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::register(ACME, cx).unwrap();
        theme::use_folder(folder.to_owned(), cx);
        cx.set_global(AppSettings(settings.clone()));
        theme::apply_saved(cx);
        let (window, page) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| SettingsPage::new(window, cx))).unwrap();
        (AnyWindowHandle::from(window), page)
    });
    cx.run_until_parked();
    App1 { window, page }
}

/// Waits for the system to report a change in the folder, up to ten seconds.
fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
    }
    panic!("waited ten seconds for {what}");
}

fn hex(cx: &mut TestAppContext, colour: impl Fn(&App) -> gpui_kit::Hsla) -> String {
    cx.read(|cx| colour(cx).to_hex().to_lowercase())
}

/// Whether a colour on screen is the one a theme file gives as `hex`.
fn shows(cx: &mut TestAppContext, colour: impl Fn(&App) -> gpui_kit::Hsla, hex: &str) -> bool {
    cx.read(|cx| colour(cx)) == gpui_kit::component::try_parse_color(hex).unwrap()
}

#[gpui_kit::test]
fn a_theme_in_the_folder_is_offered_and_used_with_its_density_and_sizes_and_comes_back(cx: &mut TestAppContext, next_launch: &mut TestAppContext) {
    let folder = folder("offered");
    std::fs::write(folder.join("ocean.json"), OCEAN).unwrap();
    let settings = Settings::in_memory();
    let _app = open(cx, &settings, &folder);

    let themes = cx.read(theme::available);
    let ocean = themes.iter().find(|theme| theme.name == "Ocean").expect("the folder's theme is offered");
    assert_eq!(ocean.source, Source::Folder(folder.join("ocean.json")));
    assert!(ocean.dark && ocean.is_users());
    assert_eq!(themes.iter().find(|theme| theme.name == "Acme Dark").unwrap().source, Source::App);

    cx.update(|cx| {
        theme::select("Ocean", cx).unwrap();
        theme::set_appearance(Appearance::Dark, None, cx);
    });
    cx.run_until_parked();
    assert!(shows(cx, |cx| cx.theme().background, "#0a2540"));
    // The theme's density holds until the user picks one; its sidebar is wider.
    assert_eq!(cx.read(density::current), Density::Compact);
    let factor = cx.read(orba::scale::factor);
    assert_eq!(cx.read(orba::look::look).sidebar_width, gpui_kit::px(260.) * factor);
    cx.update(|cx| density::set(Density::Relaxed, cx)).unwrap();
    assert_eq!(cx.read(density::current), Density::Relaxed);
    // In light mode the Default Light theme says nothing, so the app's own sizes return.
    cx.update(|cx| theme::set_appearance(Appearance::Light, None, cx));
    cx.run_until_parked();
    assert_eq!(cx.read(orba::look::look).sidebar_width, gpui_kit::px(210.) * factor);

    // Next launch, the same folder and settings: the user's theme is back.
    cx.update(|cx| theme::set_appearance(Appearance::Dark, None, cx));
    let _again = open(next_launch, &settings, &folder);
    assert_eq!(next_launch.read(|cx| theme::selected(true, cx)), "Ocean");
    assert!(shows(next_launch, |cx| cx.theme().background, "#0a2540"));
}

#[gpui_kit::test]
fn a_file_changed_on_disk_shows_at_once_and_a_deleted_theme_gives_way(cx: &mut TestAppContext) {
    let folder = folder("changed");
    std::fs::write(folder.join("ocean.json"), OCEAN).unwrap();
    let settings = Settings::in_memory();
    let _app = open(cx, &settings, &folder);
    cx.update(|cx| {
        theme::select("Ocean", cx).unwrap();
        theme::set_appearance(Appearance::Dark, None, cx);
    });
    cx.run_until_parked();

    // Edited by hand, in another program.
    orba::files::write_atomically(&folder.join("ocean.json"), OCEAN.replace("#0a2540", "#123456")).unwrap();
    wait(cx, "the edit to show", |cx| shows(cx, |cx| cx.theme().background, "#123456"));

    std::fs::remove_file(folder.join("ocean.json")).unwrap();
    wait(cx, "the theme to go", |cx| cx.read(|cx| !theme::available(cx).iter().any(|theme| theme.name == "Ocean")));
    // The dark look falls back to GPUI Kit's own.
    let built_in = cx.read(|cx| theme::available(cx).into_iter().find(|theme| theme.dark && theme.source == Source::BuiltIn).unwrap().name);
    assert_eq!(cx.read(|cx| theme::selected(true, cx)), built_in);
}

#[gpui_kit::test]
fn broken_files_and_taken_names_are_reported_and_the_rest_still_load(cx: &mut TestAppContext) {
    let folder = folder("broken");
    std::fs::write(folder.join("ocean.json"), OCEAN).unwrap();
    std::fs::write(folder.join("broken.json"), "{ \"themes\": [").unwrap();
    std::fs::write(folder.join("taken.json"), ACME).unwrap();
    std::fs::write(folder.join("colours.json"), r##"{ "themes": [{ "name": "Odd", "mode": "light", "colors": { "border": "not-a-colour" } }] }"##).unwrap();
    std::fs::write(folder.join("notes.txt"), "not a theme").unwrap();
    let settings = Settings::in_memory();
    let app = open(cx, &settings, &folder);

    let problems = cx.read(theme::problems);
    let files: Vec<String> = problems.iter().map(|problem| problem.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(files, ["broken.json", "colours.json", "taken.json"], "{problems:?}");
    assert!(problems[1].message.contains("border: not-a-colour"), "{}", problems[1].message);
    assert!(problems[2].message.contains("Acme Dark"), "{}", problems[2].message);
    let names: Vec<String> = cx.read(theme::available).into_iter().map(|theme| theme.name).collect();
    assert!(names.contains(&"Ocean".to_string()) && names.contains(&"Odd".to_string()), "{names:?}");
    // The app's own Acme Dark is the one offered, not the file's.
    assert_eq!(cx.read(theme::available).into_iter().find(|theme| theme.name == "Acme Dark").unwrap().source, Source::App);

    // The Themes page says so.
    app.page.update(cx, |page, cx| page.open("themes", cx));
    cx.run_until_parked();
    let shown = app.in_window(cx, |window, _| (0..4usize).filter(|index| window.try_find(("orba-themes-problem", *index)).is_some()).count());
    assert_eq!(shown, 3);
}

#[gpui_kit::test]
fn an_exported_theme_imports_into_another_app_and_a_taken_name_is_refused(cx: &mut TestAppContext, other: &mut TestAppContext) {
    let (mine, theirs) = (folder("export-mine"), folder("export-theirs"));
    let settings = Settings::in_memory();
    let _app = open(cx, &settings, &mine);
    let exported = cx.read(|cx| theme::export("Acme Dark", cx)).unwrap();
    assert!(exported.contains(theme::SCHEMA_URL) && !exported.contains("null"), "{exported}");
    let file = std::env::temp_dir().join(format!("orba-themes-{}-acme.json", std::process::id()));
    std::fs::write(&file, &exported).unwrap();

    // Importing the app's own theme into the same app is refused.
    let refused = cx.update(|cx| theme::import(file.clone(), cx));
    cx.run_until_parked();
    let error = futures::executor::block_on(refused).unwrap_err();
    assert!(error.to_string().contains("Acme Dark"), "{error}");

    // Another app without it takes it in, as a theme of the user's.
    let other_settings = Settings::in_memory();
    other.executor().allow_parking();
    other.update(|cx| {
        gpui_kit::init(cx);
        theme::use_folder(theirs.clone(), cx);
        cx.set_global(AppSettings(other_settings.clone()));
    });
    let importing = other.update(|cx| theme::import(file.clone(), cx));
    other.run_until_parked();
    let names = futures::executor::block_on(importing).unwrap();
    assert_eq!(names, ["Acme Dark"]);
    assert_eq!(other.read(|cx| theme::available(cx).into_iter().find(|theme| theme.name == "Acme Dark").unwrap().source), Source::Folder(theirs.join("acme-dark.json")));
    // The same theme, colour for colour.
    assert_eq!(other.read(|cx| theme::export("Acme Dark", cx)).unwrap(), exported);
    // Importing a newer copy replaces it rather than making a second.
    std::fs::write(&file, exported.replace("#7c3aed", "#ff0000")).unwrap();
    let again = other.update(|cx| theme::import(file.clone(), cx));
    other.run_until_parked();
    futures::executor::block_on(again).unwrap();
    assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 1);
    assert!(other.read(|cx| theme::export("Acme Dark", cx)).unwrap().contains("#ff0000"));
}

#[gpui_kit::test]
fn the_editor_shows_changes_live_saves_a_theme_of_the_users_and_another_app_sees_it(cx: &mut TestAppContext, other: &mut TestAppContext) {
    let shared = folder("editor");
    let settings = Settings::in_memory();
    let app = open(cx, &settings, &shared);
    let light = cx.read(|cx| theme::selected(false, cx));
    let untouched = cx.read(|cx| theme::export(&light, cx)).unwrap();
    let primary = hex(cx, |cx| cx.theme().primary);
    let hover = hex(cx, |cx| cx.theme().primary_hover);

    // A second app on the same computer, sharing the folder.
    let other_settings = Settings::in_memory();
    other.executor().allow_parking();
    other.update(|cx| {
        gpui_kit::init(cx);
        theme::use_folder(shared.clone(), cx);
        cx.set_global(AppSettings(other_settings.clone()));
    });

    app.page.update(cx, |page, cx| page.open("themes", cx));
    cx.run_until_parked();
    // Starting from a theme that comes with the app copies it under a new name.
    app.edit(cx, |editor, window, cx| editor.start_from(&light, true, window, cx));
    let red = gpui_kit::component::try_parse_color("#e02020").unwrap();
    app.edit(cx, |editor, window, cx| editor.set_colour("primary.background", red, window, cx));
    // Shown at once, and what follows from it worked out again.
    assert!(shows(cx, |cx| cx.theme().primary, "#e02020"));
    assert_ne!(hex(cx, |cx| cx.theme().primary_hover), hover);
    assert!(app.editor(cx).read_with(cx, |editor, _| editor.is_editing()));

    // Discarding puts the user's theme back.
    app.in_window(cx, |window, cx| window.click("orba-theme-editor-discard", cx));
    cx.run_until_parked();
    assert_eq!(hex(cx, |cx| cx.theme().primary), primary);

    app.edit(cx, |editor, window, cx| {
        editor.set_colour("primary.background", red, window, cx);
        editor.set_name("Ember", window, cx);
    });
    app.in_window(cx, |window, cx| window.click("orba-theme-editor-save", cx));
    cx.run_until_parked();
    let status = app.editor(cx).read_with(cx, |editor, _| editor.status());
    assert_eq!(status.map(|(message, failed)| (message.to_string(), failed)), Some(("Saved Ember. Every Orba app on this computer can use it now.".into(), false)));
    assert!(shared.join("ember.json").exists());
    // A copy of GPUI Kit's own theme is not marked as one of its own.
    assert!(!std::fs::read_to_string(shared.join("ember.json")).unwrap().contains("is_default"));
    assert_eq!(cx.read(|cx| theme::selected(false, cx)), "Ember");
    assert_eq!(settings.get::<String>(theme::LIGHT_THEME_SETTING).unwrap().as_deref(), Some("Ember"));
    assert!(shows(cx, |cx| cx.theme().primary, "#e02020"));
    // The theme it started from is as it was.
    assert_eq!(cx.read(|cx| theme::export(&light, cx)).unwrap(), untouched);

    // The other app sees it, from the folder.
    wait(other, "the other app to see Ember", |other| other.read(|cx| theme::available(cx).iter().any(|theme| theme.name == "Ember")));

    // A theme of the user's is edited under its own name and saved in place.
    app.edit(cx, |editor, window, cx| {
        editor.start_from("Ember", true, window, cx);
        editor.set_colour("background", gpui_kit::hsla(0.6, 0.3, 0.95, 1.), window, cx);
        editor.save(window, cx);
    });
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 1);
    // A name that belongs to a theme of the app's is refused.
    app.edit(cx, |editor, window, cx| {
        editor.set_name("Acme Dark", window, cx);
        editor.save(window, cx);
    });
    let (message, failed) = app.editor(cx).read_with(cx, |editor, _| editor.status()).unwrap();
    assert!(failed && message.contains("Acme Dark"), "{message}");

    // Deleting it removes the file, and the light look gives way.
    let deleting = cx.update(|cx| theme::delete("Ember", cx));
    cx.run_until_parked();
    futures::executor::block_on(deleting).unwrap();
    assert!(!shared.join("ember.json").exists());
    assert_eq!(cx.read(|cx| theme::selected(false, cx)), light);
    // The editor, which was on Ember, starts again from the theme showing.
    cx.run_until_parked();
    assert_eq!(app.editor(cx).read_with(cx, |editor, _| editor.base().to_owned()), light);
}

#[gpui_kit::test]
fn a_theme_can_be_used_and_edited_from_the_themes_page(cx: &mut TestAppContext) {
    let folder = folder("page");
    std::fs::write(folder.join("ocean.json"), OCEAN).unwrap();
    let settings = Settings::in_memory();
    let app = open(cx, &settings, &folder);
    app.page.update(cx, |page, cx| page.open("themes", cx));
    cx.run_until_parked();
    let index = cx.read(theme::available).iter().position(|theme| theme.name == "Ocean").unwrap();

    app.in_window(cx, |window, cx| window.click(("orba-themes-use", index), cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| theme::selected(true, cx)), "Ocean");

    app.in_window(cx, |window, cx| window.click(("orba-themes-edit", index), cx));
    cx.run_until_parked();
    assert_eq!(app.editor(cx).read_with(cx, |editor, _| editor.base().to_owned()), "Ocean");
    assert!(cx.read(|cx| cx.theme().mode.is_dark()), "the editor shows a dark theme in dark mode");
}

#[test]
fn the_published_schema_is_current_and_covers_orbas_part() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/theme.schema.json");
    let schema = theme::schema();
    if std::env::var_os("ORBA_UPDATE_SCHEMA").is_some() {
        std::fs::write(&path, &schema).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), schema, "docs/theme.schema.json is out of date: run with ORBA_UPDATE_SCHEMA=1");
    let value: serde_json::Value = serde_json::from_str(&schema).unwrap();
    assert_eq!(value["$id"], theme::SCHEMA_URL);
    assert!(value["$defs"]["ThemeConfig"]["properties"]["orba"].is_object());
    assert!(value["$defs"]["OrbaExtras"]["properties"]["density"].is_object());
    assert!(value["$defs"]["Density"].is_object());
}
