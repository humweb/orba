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

/// A page with a long form, a notice with its way out, and Save.
struct LongForm {
    retried: usize,
    dismissed: bool,
    save: Entity<orba::task::Job<usize>>,
    saved: Vec<usize>,
}

impl Render for LongForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _};
        use orba::ui::Notice;
        let busy = self.save.read(cx).is_running();
        let mut page = Page::new("Connection").mark(div().id("mark").test_support().child("PG")).footer(Button::new("save").label("Save").loading(busy).on_click(cx.listener(|form, _, _, cx| {
            form.save.update(cx, |save, cx| save.start(cx, async { anyhow::Ok(3) }));
        })));
        if !self.dismissed {
            page = page.child(
                Notice::error("offline", "Check the address.")
                    .title("Could not reach the server")
                    .action(Button::new("retry").label("Try again").on_click(cx.listener(|form, _, _, _| form.retried += 1)))
                    .on_dismiss(cx.listener(|form, _, _, cx| {
                        form.dismissed = true;
                        cx.notify();
                    })),
            );
        }
        // Far more rows than fit in the window.
        page.children((0..200).map(|row| div().h_8().child(format!("Field {row}"))))
    }
}

#[gpui_kit::test]
fn a_notice_carries_its_way_out_and_a_footer_stays_in_view_under_a_long_page(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| {
                let save = orba::task::Job::new(cx);
                cx.subscribe(&save, |form: &mut LongForm, save, _: &orba::task::Finished, cx| form.saved.extend(save.update(cx, |save, _| save.take()))).detach();
                LongForm { retried: 0, dismissed: false, save, saved: Vec::new() }
            })
        })
        .unwrap();
        (window.into(), view)
    });
    let form = Fixture { window, view };
    // The notice is found by its id and says its title and message.
    assert_eq!(form.in_window(cx, |window, _| window.find("offline").label().map(str::to_owned)), Some("Could not reach the server. Check the address.".into()));
    form.click(cx, "retry");
    form.view.read_with(cx, |form, _| assert_eq!(form.retried, 1));
    form.click(cx, "offline-dismiss");
    assert!(!form.shown(cx, "offline"));

    // Save can be clicked though the content runs far below the window:
    // a click needs its target on screen.
    assert!(form.shown(cx, "mark"));
    form.click(cx, "save");
    form.view.read_with(cx, |form, _| assert_eq!(form.saved, [3]));
}

#[gpui_kit::test]
fn an_action_under_way_is_not_started_again(cx: &mut TestAppContext) {
    use futures::channel::oneshot;
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|cx| LongForm { retried: 0, dismissed: true, save: orba::task::Job::new(cx), saved: Vec::new() })).unwrap();
        (AnyWindowHandle::from(window), view)
    });
    let _ = window;
    let save = view.read_with(cx, |form, _| form.save.clone());
    let (finish, finished) = oneshot::channel::<usize>();
    assert!(save.update(cx, |save, cx| save.start(cx, async move { Ok(finished.await?) })));
    cx.run_until_parked();
    // A second press while the first is running does nothing.
    assert!(!save.update(cx, |save, cx| save.start(cx, async { Ok(99) })));
    assert!(save.read_with(cx, |save, _| save.is_running()));
    finish.send(7).unwrap();
    cx.run_until_parked();
    assert_eq!(save.update(cx, |save, _| save.take()), Some(7));
    // A failure is kept as text, and the job can run again.
    assert!(save.update(cx, |save, cx| save.start(cx, async { Err(anyhow::anyhow!("disk full")) })));
    cx.run_until_parked();
    assert_eq!(save.read_with(cx, |save, _| save.error().cloned()).as_deref(), Some("disk full"));
    assert!(save.update(cx, |save, cx| save.start(cx, async { Ok(1) })));
}

gpui_kit::actions!(ui_kit_test, [SaveNow]);

struct Keys {
    saved: usize,
    focus: gpui_kit::FocusHandle,
}

impl Render for Keys {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        div().size_full().track_focus(&self.focus).key_context("Keys").on_action(cx.listener(|keys, _: &SaveNow, _, _| keys.saved += 1))
    }
}

#[gpui_kit::test]
fn a_binding_written_with_cmd_is_the_platforms_main_modifier(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([orba::app::bind("cmd-shift-s", SaveNow, Some("Keys"))]);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                Keys { saved: 0, focus }
            })
        })
        .unwrap();
        (AnyWindowHandle::from(window), view)
    });
    let keys = Fixture { window, view };
    let pressed = format!("{}-shift-s", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" });
    keys.in_window(cx, |window, cx| window.press(&pressed, cx));
    cx.run_until_parked();
    keys.view.read_with(cx, |keys, _| assert_eq!(keys.saved, 1));
}

#[gpui_kit::test]
fn an_action_goes_on_to_its_end_after_its_view_is_closed(cx: &mut TestAppContext) {
    use futures::channel::oneshot;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (finish, finished) = oneshot::channel::<()>();
    let done = Arc::new(AtomicBool::new(false));
    let owner = cx.new(|cx| LongForm { retried: 0, dismissed: true, save: orba::task::Job::new(cx), saved: Vec::new() });
    let flag = done.clone();
    owner.update(cx, |form, cx| {
        form.save.update(cx, |save, cx| {
            save.start(cx, async move {
                finished.await?;
                flag.store(true, Ordering::SeqCst);
                Ok(1)
            })
        })
    });
    cx.run_until_parked();
    // The view, and the job with it, go away while the save is under way.
    drop(owner);
    cx.run_until_parked();
    finish.send(()).expect("the work was dropped with its view");
    cx.run_until_parked();
    assert!(done.load(Ordering::SeqCst));
}

struct Chooser {
    zone: Option<String>,
}

impl Render for Chooser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use orba::ui::{Notice, Sizable as _};
        let zones = ["UTC", "Asia/Tokyo"].map(|zone| (Some(zone.to_string()), zone));
        div()
            .child(select("zone", zones, &self.zone, cx.listener(|chooser, zone: &Option<String>, _, cx| {
                chooser.zone = zone.clone();
                cx.notify();
            })).placeholder("Choose a zone…").small().fill())
            .child(Notice::warning("skipped", "Two rows were skipped.").children(["Row 3: no name", "Row 9: no name"].map(|line| div().child(line))))
    }
}

#[gpui_kit::test]
fn a_dropdown_says_its_placeholder_until_something_is_chosen(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Chooser { zone: None })).unwrap();
        (AnyWindowHandle::from(window), view)
    });
    let chooser = Fixture { window, view };
    let label = |cx: &mut TestAppContext| chooser.in_window(cx, |window, _| window.find("zone").label().map(str::to_owned)).unwrap();
    assert_eq!(label(cx), "Choose a zone…");
    chooser.click(cx, "zone");
    chooser.click(cx, ("zone", 1usize));
    assert_eq!(label(cx), "Asia/Tokyo");
    assert!(chooser.shown(cx, "skipped"));
}

#[gpui_kit::test]
fn a_job_says_what_it_is_doing_and_a_loader_can_be_failed_outright(cx: &mut TestAppContext) {
    use futures::channel::oneshot;
    use orba::task::{Job, Loader};
    struct Owner {
        job: Entity<Job<()>>,
        list: Entity<Loader<usize>>,
    }
    let owner = cx.new(|cx| Owner { job: Job::new(cx), list: Loader::new(cx) });
    let (job, list) = owner.read_with(cx, |owner, _| (owner.job.clone(), owner.list.clone()));
    let (finish, finished) = oneshot::channel::<()>();
    job.update(cx, |job, cx| job.start_as("Pulling…", cx, async move { Ok(finished.await?) }));
    assert_eq!(job.read_with(cx, |job, _| job.doing().cloned()).as_deref(), Some("Pulling…"));
    finish.send(()).unwrap();
    cx.run_until_parked();
    assert!(job.read_with(cx, |job, _| job.doing().is_none() && !job.is_running()));

    list.update(cx, |list, cx| list.fail("The file could not be read.", cx));
    list.read_with(cx, |list, _| assert_eq!(list.error().unwrap(), "The file could not be read."));
}

/// A view with a button that asks for a replica count, recording what was given.
struct Scaler {
    given: Vec<String>,
}

impl Render for Scaler {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        div().size_full().child(Button::new("scale").label("Scale").on_click(move |_, window, cx| {
            let this = this.clone();
            orba::dialog::Prompt::new("Scale web")
                .value("2")
                .confirm_label("Scale")
                .check(|text| text.trim().parse::<u32>().is_err().then(|| "A whole number".into()))
                .show(window, cx, move |text, _, cx| this.update(cx, |scaler, _| scaler.given.push(text)));
        }))
    }
}

#[gpui_kit::test]
fn a_prompt_hands_on_only_a_value_that_passes_its_check(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Scaler { given: Vec::new() })).unwrap();
        (window.into(), view)
    });
    let scaler = Fixture { window, view };
    let type_and = |cx: &mut TestAppContext, text: &str, key: &str| {
        scaler.in_window(cx, |window, cx| {
            window.press(&orba::app::shortcut("a"), cx);
            window.input(text, cx);
            window.press(key, cx);
        });
        cx.run_until_parked();
    };

    // Cancelling gives nothing.
    scaler.click(cx, "scale");
    scaler.click(cx, "cancel");
    scaler.view.read_with(cx, |scaler, _| assert!(scaler.given.is_empty()));

    // A refused value keeps the dialog open and says why; Enter on a good one submits and closes.
    scaler.click(cx, "scale");
    type_and(cx, "many", "enter");
    assert!(scaler.shown(cx, "orba-prompt-error"));
    scaler.view.read_with(cx, |scaler, _| assert!(scaler.given.is_empty()));
    type_and(cx, "4", "enter");
    scaler.view.read_with(cx, |scaler, _| assert_eq!(scaler.given, ["4"]));
    assert!(!scaler.shown(cx, "orba-prompt"));

    // The button submits too, with the value it started with.
    scaler.click(cx, "scale");
    scaler.click(cx, "ok");
    scaler.view.read_with(cx, |scaler, _| assert_eq!(scaler.given, ["4", "2"]));
}

/// A form with one text box.
struct NoteForm {
    title: Entity<orba::ui::input::InputState>,
}

impl Render for NoteForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(orba::ui::input::Input::new(&self.title))
    }
}

/// A view with a button that opens the form; what was submitted is kept, and how many tries.
struct Notebook {
    saved: Vec<String>,
    tries: usize,
    form: Option<Entity<NoteForm>>,
}

impl Render for Notebook {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        div().size_full().child(Button::new("new").label("New").on_click(move |_, window, cx| {
            let this = this.clone();
            let form = cx.new(|cx| NoteForm { title: cx.new(|cx| orba::ui::input::InputState::new(window, cx)) });
            this.update(cx, |book, _| book.form = Some(form.clone()));
            orba::dialog::Form::new("New note").confirm_label("Create").show(form, window, cx, move |form, _, cx| {
                use orba::dialog::Submit;
                let title = form.read(cx).title.read(cx).value().to_string();
                if title.is_empty() {
                    return Submit::Invalid("A note needs a title".into());
                }
                let first = this.update(cx, |book, _| {
                    book.tries += 1;
                    book.tries == 1
                });
                let this = this.clone();
                // The first try fails on the "server"; the next one saves.
                Submit::Later(cx.spawn(async move |cx| {
                    if first {
                        return Err("The server is busy".into());
                    }
                    let _ = this.update(cx, |book, _| book.saved.push(title));
                    Ok(())
                }))
            });
        }))
    }
}

#[gpui_kit::test]
fn a_form_closes_only_once_what_was_submitted_is_done(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Notebook { saved: Vec::new(), tries: 0, form: None })).unwrap();
        (window.into(), view)
    });
    let book = Fixture { window, view };
    book.click(cx, "new");
    assert!(book.shown(cx, "orba-form"));

    // Nothing typed: refused, and the dialog says why.
    book.click(cx, "ok");
    assert!(book.shown(cx, "orba-form-error"));

    let form = book.view.read_with(cx, |book, _| book.form.clone().unwrap());
    let title = form.read_with(cx, |form, _| form.title.clone());
    book.in_window(cx, |window, cx| title.update(cx, |title, cx| title.set_value("Groceries", window, cx)));
    cx.run_until_parked();

    // The work fails: still open, with its reason.
    book.click(cx, "ok");
    assert!(book.shown(cx, "orba-form") && book.shown(cx, "orba-form-error"));
    book.view.read_with(cx, |book, _| assert!(book.saved.is_empty()));

    // It works: saved, and the dialog is gone.
    book.click(cx, "ok");
    book.view.read_with(cx, |book, _| assert_eq!(book.saved, ["Groceries"]));
    assert!(!book.shown(cx, "orba-form"));
}
