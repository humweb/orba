//! The app's language: looking text up, plural forms, and the choice the
//! user makes on the settings page.
//!
//! The language is one setting for the whole process, so every test here
//! takes `LANGUAGE` and puts English back when it is done.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::{Mutex, MutexGuard};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowOptions};
use orba::data::Settings;
use orba::locale::{self, LANGUAGE_SETTING, plural, t};
use orba::models::AppSettings;
use orba::settings::SettingsPage;
use orba::shell::AppShell;

static LANGUAGE: Mutex<()> = Mutex::new(());

/// Holds the language for one test and restores English afterwards.
struct English(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for English {
    fn drop(&mut self) {
        locale::use_language("en");
    }
}

fn one_at_a_time() -> English {
    let guard = LANGUAGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    locale::use_language("en");
    English(guard)
}

const NOTES_EN: &str = r#"
[notes]
title = "Notes"
greeting = "Hello, {name}"
count.one = "{count} note"
count.other = "{count} notes"
only_english = "Only in English"
"#;

const NOTES_ES: &str = r#"
[notes]
title = "Notas"
greeting = "Hola, {name}"
count.one = "{count} nota"
count.other = "{count} notas"
"#;

fn add_notes() {
    locale::add("en", NOTES_EN).unwrap();
    locale::add("es", NOTES_ES).unwrap();
}

#[test]
fn text_is_looked_up_in_the_current_language_and_falls_back_to_english() {
    let _language = one_at_a_time();
    add_notes();
    assert_eq!(t("notes.title"), "Notes");
    assert_eq!(orba::t!("notes.greeting", name = "Ada"), "Hello, Ada");
    assert_eq!(plural("notes.count", 1), "1 note");
    assert_eq!(plural("notes.count", 12_480), "12,480 notes");

    locale::use_language("es");
    assert_eq!(locale::current(), "es");
    assert_eq!(t("notes.title"), "Notas");
    assert_eq!(orba::t!("notes.greeting", name = "Ada"), "Hola, Ada");
    assert_eq!(plural("notes.count", 1), "1 nota");
    assert_eq!(plural("notes.count", 12_480), "12.480 notas");
    // Orba's own text is translated too.
    assert_eq!(t("orba.action.cancel"), "Cancelar");
    assert_eq!(orba::format::bytes(2560), "2,5 KB");
    // A string the translation lacks is shown in English, not left blank.
    assert_eq!(t("notes.only_english"), "Only in English");
    // One nobody has is shown as its key, so it is noticed.
    assert_eq!(t("notes.missing"), "notes.missing");
}

#[test]
fn the_closest_offered_language_is_used() {
    let _language = one_at_a_time();
    add_notes();
    locale::add("pt-BR", "").unwrap();
    // A region the app has no strings for uses the language's other region.
    for (asked, used) in [("es-MX", "es"), ("es_ES.UTF-8", "es"), ("pt", "pt-BR"), ("pt-PT", "pt-BR"), ("en-GB", "en"), ("ko", "en")] {
        locale::use_language(asked);
        assert_eq!(locale::current(), used, "asked for {asked}");
    }
    // Japanese is built into Orba, but this app was not given strings for
    // it, so it is not offered: half the app would be in English.
    locale::use_language("ja");
    assert_eq!(locale::current(), "en");
    let offered: Vec<String> = locale::available().into_iter().map(|language| language.name).collect();
    assert_eq!(offered, ["English", "Español", "Português (Brasil)"]);
}

#[test]
fn a_language_file_that_is_not_all_text_is_refused() {
    let _language = one_at_a_time();
    let error = locale::add("es", "[notes]\ncount = 3").unwrap_err();
    assert!(format!("{error:#}").contains("`notes.count` must be text"), "{error:#}");
    assert!(locale::add("es", "not toml at all [").is_err());
}

#[gpui_kit::test]
fn the_user_chooses_a_language_in_settings_and_it_is_kept(cx: &mut TestAppContext) {
    let _language = one_at_a_time();
    add_notes();
    let settings = Settings::in_memory();
    let (window, _page) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| SettingsPage::new(window, cx))).unwrap()
    });
    let window = gpui_kit::AnyWindowHandle::from(window);
    let label = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).label().unwrap_or_default().to_owned()
        })
        .unwrap()
    };
    let pick = |cx: &mut TestAppContext, index: usize| {
        for id in [gpui_kit::ElementId::from("orba-settings-language"), ("orba-settings-language", index).into()] {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    };

    // General is first, as the app has more than one language.
    assert_eq!(label(cx, "orba-settings-language"), "Same as the system");
    // The list is: same as the system, English, then the rest by name.
    let names: Vec<String> = locale::available().into_iter().map(|language| language.code).collect();
    let spanish = 1 + names.iter().position(|code| code == "es").unwrap();
    pick(cx, spanish);
    assert_eq!(locale::current(), "es");
    assert_eq!(settings.get::<String>(LANGUAGE_SETTING).unwrap().as_deref(), Some("es"));
    // The page itself is redrawn in Spanish, and so is the kit's own text.
    assert_eq!(label(cx, "orba-settings-language"), "Español");
    assert_eq!(&*gpui_kit::component::locale(), "es");

    pick(cx, 1);
    assert_eq!(locale::current(), "en");
    assert_eq!(settings.get::<String>(LANGUAGE_SETTING).unwrap().as_deref(), Some("en"));
    // Back to following the system: the choice is forgotten.
    pick(cx, 0);
    assert_eq!(settings.get::<String>(LANGUAGE_SETTING).unwrap(), None);
}

#[gpui_kit::test]
fn a_page_title_given_as_a_key_follows_the_language(cx: &mut TestAppContext) {
    let _language = one_at_a_time();
    add_notes();
    let (window, _shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| AppShell::new("Notes", window, cx).page("notes", "notes.title", |_, cx| cx.new(|_| gpui_kit::Empty).into()).page("plain", "Plain title", |_, cx| cx.new(|_| gpui_kit::Empty).into()))
        })
        .unwrap()
    });
    let window = gpui_kit::AnyWindowHandle::from(window);
    let titles = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            ["notes", "plain"].map(|page| window.find(gpui_kit::SharedString::from(format!("orba-nav-{page}"))).label().unwrap_or_default().to_owned())
        })
        .unwrap()
    };
    assert_eq!(titles(cx), ["Notes", "Plain title"]);
    cx.update(|cx| locale::set(Some("es"), cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(titles(cx), ["Notas", "Plain title"]);
}
