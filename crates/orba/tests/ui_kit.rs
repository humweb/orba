//! The shared pieces an app's screens are built from: choices, the states
//! of a view, confirmation, and an app's own settings.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, WindowOptions, div};
use orba::data::Settings;
use orba::icons::Lucide;
use orba::models::AppSettings;
use orba::settings::{Changed, Setting, SettingGroup, SettingItem, SettingPage, SettingsPage};
use orba::ui::button::Button;
use orba::ui::{EmptyState, Loading, Page, Section, segmented, select};
use orba::{Plugin, Registry};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Metric,
    Imperial,
}

/// A view using each piece, recording what the user did.
struct Kit {
    unit: Unit,
    zone: String,
    created: usize,
    cancelled: usize,
    deleted: Vec<String>,
}

impl Render for Kit {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let zones = ["UTC", "Europe/Paris", "Asia/Tokyo"].map(|zone| (zone.to_string(), zone));
        Page::new("Kit")
            .description("Every piece once.")
            .action(Button::new("delete").label("Delete").on_click(move |_, window, cx| {
                let this = this.clone();
                orba::dialog::confirm_delete("Quarterly report", window, cx, move |_, cx| this.update(cx, |kit, _| kit.deleted.push("Quarterly report".into())));
            }))
            .child(Section::new("Choices").child(segmented("unit", [(Unit::Metric, "Metric"), (Unit::Imperial, "Imperial")], &self.unit, cx.listener(|kit, unit: &Unit, _, cx| {
                kit.unit = *unit;
                cx.notify();
            }))).child(select("zone", zones, &self.zone, cx.listener(|kit, zone: &String, _, cx| {
                kit.zone = zone.clone();
                cx.notify();
            }))))
            .child(div().h_40().child(EmptyState::new(Lucide::Inbox, "No notes yet").description("Notes are kept here.").action(
                Button::new("create").label("New note").on_click(cx.listener(|kit, _, _, _| kit.created += 1)),
            )))
            .child(div().h_40().child(Loading::new("Connecting…").on_cancel(cx.listener(|kit, _, _, _| kit.cancelled += 1))))
    }
}

struct Fixture<V> {
    window: AnyWindowHandle,
    view: Entity<V>,
}

impl<V: 'static> Fixture<V> {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap()
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        self.in_window(cx, |window, cx| window.click(id, cx));
        cx.run_until_parked();
    }

    fn shown(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        self.in_window(cx, |window, _| !window.find_all(id).is_empty())
    }
}

fn open_kit(cx: &mut TestAppContext) -> Fixture<Kit> {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| Kit { unit: Unit::Metric, zone: "UTC".into(), created: 0, cancelled: 0, deleted: Vec::new() })
        })
        .unwrap();
        (window.into(), view)
    });
    Fixture { window, view }
}

#[gpui_kit::test]
fn a_segmented_control_and_a_dropdown_change_the_value_they_are_bound_to(cx: &mut TestAppContext) {
    let kit = open_kit(cx);
    kit.click(cx, ("unit", 1usize));
    kit.view.read_with(cx, |kit, _| assert_eq!(kit.unit, Unit::Imperial));
    kit.click(cx, ("unit", 0usize));
    kit.view.read_with(cx, |kit, _| assert_eq!(kit.unit, Unit::Metric));

    // The dropdown's options are there only once it is opened.
    assert!(!kit.shown(cx, ("zone", 2usize)));
    kit.click(cx, "zone");
    kit.click(cx, ("zone", 2usize));
    kit.view.read_with(cx, |kit, _| assert_eq!(kit.zone, "Asia/Tokyo"));
    assert_eq!(kit.in_window(cx, |window, _| window.find("zone").label().map(str::to_owned)), Some("Asia/Tokyo".into()));
}

#[gpui_kit::test]
fn empty_and_waiting_states_offer_their_way_out(cx: &mut TestAppContext) {
    let kit = open_kit(cx);
    kit.click(cx, "create");
    kit.click(cx, "orba-loading-cancel");
    kit.view.read_with(cx, |kit, _| assert_eq!((kit.created, kit.cancelled), (1, 1)));
}

#[gpui_kit::test]
fn a_delete_happens_only_once_it_is_confirmed(cx: &mut TestAppContext) {
    let kit = open_kit(cx);
    // Cancelling leaves the thing alone.
    kit.click(cx, "delete");
    kit.click(cx, "cancel");
    kit.view.read_with(cx, |kit, _| assert!(kit.deleted.is_empty()));

    kit.click(cx, "delete");
    assert_eq!(kit.in_window(cx, |window, _| window.find("ok").label().map(str::to_owned)), Some("Delete".into()));
    kit.click(cx, "ok");
    kit.view.read_with(cx, |kit, _| assert_eq!(kit.deleted, ["Quarterly report"]));
}

const AUTOSAVE: Setting<bool> = Setting::new("notes.autosave", || true);
const FONT_SIZE: Setting<f64> = Setting::new("notes.font_size", || 14.0);
const SPELLING: Setting<bool> = Setting::new("notes.spelling", || false);

struct Notes;

impl Plugin for Notes {
    fn id(&self) -> &'static str {
        "notes"
    }

    fn register(&self, registry: &mut Registry) {
        registry.settings_page("editor", |_| {
            SettingPage::new("Editor").group(SettingGroup::new().title("Writing").item(SettingItem::new("Save as you type", AUTOSAVE.switch())).item(SettingItem::new("Text size", FONT_SIZE.number(10.0, 28.0, 1.0))))
        });
        registry.general_settings(|_| SettingGroup::new().title("Checking").item(SettingItem::new("Check spelling", SPELLING.checkbox())));
    }
}

fn open_settings(cx: &mut TestAppContext, settings: Settings) -> Fixture<SettingsPage> {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings));
        let mut registry = Registry::default();
        Notes.register(&mut registry);
        cx.set_global(registry);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| SettingsPage::new(window, cx))).unwrap();
        (window.into(), view)
    });
    Fixture { window, view }
}

#[gpui_kit::test]
fn an_apps_own_settings_are_on_the_page_change_at_once_and_are_kept(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let page = open_settings(cx, settings.clone());
    assert!(cx.read(|cx| AUTOSAVE.get(cx)));
    assert_eq!(cx.read(|cx| FONT_SIZE.get(cx)), 14.0);

    // The app's group is on General, which is the page shown first.
    page.click(cx, "check");
    assert!(cx.read(|cx| SPELLING.get(cx)));
    assert_eq!(settings.get::<bool>("notes.spelling").unwrap(), Some(true));

    // Its own page is opened by the name it was added with.
    page.view.update(cx, |page, cx| page.open("editor", cx));
    cx.run_until_parked();
    page.click(cx, "check");
    assert!(!cx.read(|cx| AUTOSAVE.get(cx)));
    assert_eq!(settings.get::<bool>("notes.autosave").unwrap(), Some(false));
    // Anything watching is told which setting changed.
    assert_eq!(cx.read(|cx| cx.global::<Changed>().key), "notes.autosave");

    // A second launch over the same store has the user's choices.
    let again = open_settings(cx, settings);
    again.in_window(cx, |_, cx| assert!(!AUTOSAVE.get(cx) && SPELLING.get(cx)));
    cx.update(|cx| AUTOSAVE.reset(cx));
    assert!(cx.read(|cx| AUTOSAVE.get(cx)));
}

#[gpui_kit::test]
fn an_app_without_a_settings_store_still_changes_settings_for_the_session(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert!(cx.try_global::<AppSettings>().is_none());
        SPELLING.set(true, cx);
        assert!(SPELLING.get(cx));
    });
}
