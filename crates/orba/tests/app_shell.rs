//! The app shell, driven in a headless window.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use orba::Registry;
use orba::ai::MockModel;
use orba::data::{MemorySecrets, Settings};
use orba::models::{ActiveModel, AppSecrets, AppSettings};
use orba::shell::AppShell;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, TestAppContext, TestSupportExt as _, Window, WindowOptions, div,
};

/// A page with state of its own: a number that goes up when clicked.
struct Counter {
    name: &'static str,
    count: usize,
}

impl Render for Counter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(self.name)
            .test_support()
            .aria_label(format!("{} {}", self.name, self.count))
            .on_click(cx.listener(|this, _, _, cx| {
                this.count += 1;
                cx.notify();
            }))
            .child(format!("{} {}", self.name, self.count))
    }
}

struct Fixture {
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
    /// How many times each page was built.
    built: Rc<Cell<usize>>,
    /// How many times the plugin command ran.
    ran: Rc<Cell<usize>>,
}

fn open(cx: &mut TestAppContext) -> Fixture {
    let built = Rc::new(Cell::new(0));
    let ran = Rc::new(Cell::new(0));
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(AppSecrets(Arc::new(MemorySecrets::default())));
        cx.set_global(ActiveModel::default());
        let mut registry = Registry::default();
        let counter = ran.clone();
        registry.command("export", "Export everything", move |_, _| counter.set(counter.get() + 1));
        cx.set_global(registry);

        let counted = built.clone();
        let page = move |name: &'static str| {
            let counted = counted.clone();
            move |_: &mut Window, cx: &mut App| {
                counted.set(counted.get() + 1);
                cx.new(|_| Counter { name, count: 0 }).into()
            }
        };
        let (window, shell) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                AppShell::new("Studio", window, cx)
                    .page("inbox", "Inbox", page("inbox"))
                    .icon(orba::icons::Lucide::Inbox)
                    .page_in("Library", "notes", "Notes", page("notes"))
                    .page_in("Library", "files", "Files", page("files"))
                    .page("note-settings", "Note settings", page("note-settings"))
                    .hidden()
                    .with_settings()
            })
        })
        .unwrap();
        (window.into(), shell)
    });
    Fixture { window, shell, built, ran }
}

impl Fixture {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap()
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        self.in_window(cx, |window, cx| window.click(id, cx));
        cx.run_until_parked();
    }

    fn label(&self, cx: &mut TestAppContext, id: &'static str) -> String {
        self.in_window(cx, |window, _| window.find(id).label().unwrap_or_default().to_owned())
    }

    fn shown(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        let id = id.into();
        self.in_window(cx, |window, _| !window.find_all(id).is_empty())
    }

    fn active(&self, cx: &mut TestAppContext) -> String {
        self.shell.read_with(cx, |shell, _| shell.active_page().unwrap().to_string())
    }
}

#[gpui_kit::test]
fn pages_are_built_when_first_opened_and_keep_their_state(cx: &mut TestAppContext) {
    let fixture = open(cx);
    // Only the first page exists so far.
    assert_eq!(fixture.active(cx), "inbox");
    assert_eq!(fixture.label(cx, "inbox"), "inbox 0");
    assert_eq!(fixture.built.get(), 1);

    fixture.click(cx, "inbox");
    fixture.click(cx, "inbox");
    assert_eq!(fixture.label(cx, "inbox"), "inbox 2");

    fixture.click(cx, "orba-nav-notes");
    assert_eq!(fixture.active(cx), "notes");
    assert_eq!(fixture.label(cx, "notes"), "notes 0");
    assert!(!fixture.shown(cx, "inbox"));
    fixture.in_window(cx, |window, _| {
        assert_eq!(window.find("orba-nav-notes").selected(), Some(true));
        assert_eq!(window.find("orba-nav-inbox").selected(), Some(false));
    });

    // Coming back finds the page as it was left, not built again.
    fixture.click(cx, "orba-nav-inbox");
    assert_eq!(fixture.label(cx, "inbox"), "inbox 2");
    assert_eq!(fixture.built.get(), 2);

    let opened = cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| (shell.open_page("files", window, cx), shell.open_page("nowhere", window, cx)))
    });
    assert_eq!(opened.unwrap(), (true, false));
    assert_eq!(fixture.active(cx), "files");

    // A hidden page is not listed, but the app can send the user to it.
    assert!(!fixture.shown(cx, "orba-nav-note-settings"));
    cx.update(|cx| orba::app::navigate("note-settings", Some("n1"), cx));
    cx.run_until_parked();
    assert_eq!(fixture.active(cx), "note-settings");
    assert_eq!(fixture.label(cx, "note-settings"), "note-settings 0");
}

#[gpui_kit::test]
fn the_settings_page_is_part_of_the_shell_and_the_status_line_follows_the_model(cx: &mut TestAppContext) {
    let fixture = open(cx);
    assert_eq!(fixture.label(cx, "orba-shell-model"), "");

    fixture.click(cx, "orba-nav-settings");
    assert_eq!(fixture.active(cx), "settings");
    // The provider is chosen from a dropdown, by its place in the list.
    let offline = cx.read(orba::models::providers).iter().position(|spec| spec.id == "offline").unwrap();
    fixture.click(cx, "orba-settings-provider");
    fixture.click(cx, ("orba-settings-provider", offline));
    fixture.click(cx, "orba-settings-save");

    assert_eq!(fixture.label(cx, "orba-settings-status"), "Saved. Now using mock.");
    assert_eq!(fixture.label(cx, "orba-shell-model"), "mock");

    // An app can put its own word at the other end, such as a sync state.
    assert!(!fixture.shown(cx, "orba-shell-status"));
    fixture.shell.update(cx, |shell, cx| shell.set_status(Some("Offline".into()), cx));
    assert_eq!(fixture.label(cx, "orba-shell-status"), "Offline");
    cx.update(|cx| cx.set_global(ActiveModel(Some(Arc::new(MockModel::default())))));
}

#[gpui_kit::test]
fn parts_of_the_app_put_items_in_the_status_line(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    cx.update(|cx| {
        let item = orba::shell::StatusItem::new("$0.42/h").icon(orba::icons::Lucide::Wallet).tooltip("About $307 a month").on_click(move |_, _| counted.set(counted.get() + 1));
        orba::shell::set_status_item("cost", Some(item), cx);
    });
    cx.run_until_parked();
    assert_eq!(fixture.label(cx, "orba-status-cost"), "$0.42/h");
    fixture.click(cx, "orba-status-cost");
    assert_eq!(clicks.get(), 1);
    // Set again: replaced in place; None: gone.
    cx.update(|cx| orba::shell::set_status_item("cost", Some(orba::shell::StatusItem::new("$0.50/h")), cx));
    cx.run_until_parked();
    assert_eq!(fixture.label(cx, "orba-status-cost"), "$0.50/h");
    cx.update(|cx| orba::shell::set_status_item("cost", None, cx));
    cx.run_until_parked();
    assert!(!fixture.shown(cx, "orba-status-cost"));
}

#[gpui_kit::test]
fn the_command_palette_finds_pages_and_plugin_commands(cx: &mut TestAppContext) {
    let fixture = open(cx);
    assert!(!fixture.shown(cx, "orba-palette"));

    fixture.click(cx, "orba-shell-palette");
    assert!(fixture.shown(cx, "orba-palette"));
    // Everything is offered until something is typed: four pages and a command.
    let all = fixture.in_window(cx, |window, _| window.find_all_by_role(gpui_kit::Role::Button).len());
    assert!(all >= 5);
    assert_eq!(fixture.in_window(cx, |window, _| window.find(("orba-palette-item", 4u64)).label().map(str::to_owned)).as_deref(), Some("Export everything"));

    // Typing narrows it, whatever the case or word order.
    fixture.in_window(cx, |window, cx| {
        window.click("orba-palette-input", cx);
        window.input("NOTES go", cx);
    });
    cx.run_until_parked();
    assert_eq!(fixture.in_window(cx, |window, _| window.find(("orba-palette-item", 0u64)).label().map(str::to_owned)).as_deref(), Some("Go to Notes"));
    assert!(!fixture.shown(cx, ("orba-palette-item", 1u64)));

    // Enter runs the first match and closes the palette.
    fixture.in_window(cx, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(fixture.active(cx), "notes");
    assert!(!fixture.shown(cx, "orba-palette"));

    // A plugin's command runs from the palette too.
    fixture.click(cx, "orba-shell-palette");
    fixture.in_window(cx, |window, cx| {
        window.click("orba-palette-input", cx);
        window.input("export", cx);
    });
    cx.run_until_parked();
    fixture.click(cx, ("orba-palette-item", 0u64));
    assert_eq!(fixture.ran.get(), 1);
    assert!(!fixture.shown(cx, "orba-palette"));
    assert_eq!(fixture.active(cx), "notes");
}

#[gpui_kit::test]
fn the_palette_says_when_nothing_matches_and_closes_without_doing_anything(cx: &mut TestAppContext) {
    let fixture = open(cx);
    fixture.click(cx, "orba-shell-palette");
    fixture.in_window(cx, |window, cx| {
        window.click("orba-palette-input", cx);
        window.input("zzz", cx);
    });
    cx.run_until_parked();
    assert!(fixture.shown(cx, "orba-palette-empty"));

    // Enter with nothing to run does nothing, and Escape closes.
    fixture.in_window(cx, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert!(fixture.shown(cx, "orba-palette"));
    fixture.in_window(cx, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert!(!fixture.shown(cx, "orba-palette"));
    assert_eq!(fixture.active(cx), "inbox");
    assert_eq!(fixture.ran.get(), 0);
}

/// A section of the app's: recent documents, one of them open.
struct Recent {
    open: Rc<Cell<usize>>,
    closed: Rc<Cell<usize>>,
}

impl Render for Recent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use orba::shell::SidebarItem;
        use orba::ui::button::{Button, ButtonVariants as _};
        use orba::ui::Sizable as _;
        let rows = ["Plan", "Notes"].into_iter().enumerate().map(|(index, name)| {
            let (open, closed) = (self.open.clone(), self.closed.clone());
            SidebarItem::new(("recent", index), name)
                .leading(orba::icons::Icon::new(orba::icons::Lucide::FileText))
                .status(orba::ui::Tone::Success)
                .current(self.open.get() == index)
                .on_click(move |_, _, _| open.set(index))
                .action(Button::new(("recent-close", index)).ghost().xsmall().icon(orba::icons::Lucide::X).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    closed.set(closed.get() + 1);
                }))
        });
        div().children(rows)
    }
}

#[gpui_kit::test]
fn an_apps_sidebar_section_has_rows_like_the_pages(cx: &mut TestAppContext) {
    let (open, closed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(AppSecrets(Arc::new(MemorySecrets::default())));
        cx.set_global(ActiveModel::default());
        cx.set_global(Registry::default());
        let (open, closed) = (open.clone(), closed.clone());
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let recent = cx.new(|_| Recent { open, closed });
            cx.new(|cx| AppShell::new("Studio", window, cx).page("inbox", "Inbox", |_, cx| cx.new(|_| Counter { name: "inbox", count: 0 }).into()).section("Recent", recent))
        })
        .unwrap()
        .0
    });
    let row = |cx: &mut TestAppContext, index: usize| cx.update_window(window, |_, window, cx| { window.render_frame(cx); let row = window.find(("recent", index)); (row.label().unwrap_or_default().to_owned(), row.selected()) }).unwrap();
    assert_eq!(row(cx, 0), ("Plan".to_owned(), Some(true)));
    assert_eq!(row(cx, 1), ("Notes".to_owned(), Some(false)));
    cx.update_window(window, |_, window, cx| { window.render_frame(cx); window.click(("recent", 1usize), cx) }).unwrap();
    assert_eq!(open.get(), 1);
    // Its button shows under the pointer, and does its own thing, not the row's.
    cx.update_window(window, |_, window, cx| {
        use gpui_kit::test::TestEventExt as _;
        window.render_frame(cx);
        let over = window.find(("recent", 0usize)).bounds().center();
        window.pointer_move(over, None, cx);
        window.render_frame(cx);
        window.click(("recent-close", 0usize), cx)
    })
    .unwrap();
    assert_eq!((open.get(), closed.get()), (1, 1));
}

#[gpui_kit::test]
fn the_sidebar_collapses_and_still_navigates(cx: &mut TestAppContext) {
    let fixture = open(cx);
    assert!(fixture.shown(cx, "orba-shell-palette"));
    fixture.click(cx, "orba-shell-collapse");
    assert!(!fixture.shown(cx, "orba-shell-palette"));
    // The app's mark stays, and is what opens the sidebar again.
    assert!(fixture.shown(cx, "orba-shell-mark"), "the collapsed sidebar lost the app's mark");
    assert_eq!(fixture.label(cx, "orba-shell-collapse"), "Show the sidebar");
    fixture.click(cx, "orba-nav-files");
    assert_eq!(fixture.active(cx), "files");
    fixture.click(cx, "orba-shell-collapse");
    assert!(fixture.shown(cx, "orba-shell-palette"));
}

#[gpui_kit::test]
fn anything_can_send_the_user_to_a_page_with_something_to_show(cx: &mut TestAppContext) {
    use orba::app::{self, Route};
    let fixture = open(cx);
    assert_eq!(fixture.active(cx), "inbox");

    // As a notification or a command would: go to a page, and say what to open there.
    cx.update(|cx| app::navigate("notes", Some("42"), cx));
    cx.run_until_parked();
    assert_eq!(fixture.active(cx), "notes");
    assert_eq!(fixture.label(cx, "notes"), "notes 0");
    assert_eq!(cx.update(|cx| app::route(cx)), Route::new("notes", Some("42".into())));

    // Going somewhere by the sidebar carries nothing with it.
    fixture.click(cx, "orba-nav-files");
    assert_eq!(cx.update(|cx| app::route(cx)), Route::new("files", None));
    // Back to the same page with a different thing to show.
    cx.update(|cx| app::navigate("notes", Some("7"), cx));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| app::route(cx)).param.as_deref(), Some("7"));
    assert_eq!(fixture.active(cx), "notes");

    // A page that does not exist changes nothing on screen.
    cx.update(|cx| app::navigate("nowhere", None, cx));
    cx.run_until_parked();
    assert_eq!(fixture.active(cx), "notes");
}

#[gpui_kit::test]
fn the_palette_opens_from_its_shortcut_and_an_app_can_have_more_windows(cx: &mut TestAppContext) {
    let fixture = open(cx);
    cx.update(orba::app::init);

    fixture.in_window(cx, |window, cx| {
        window.click("inbox", cx);
        window.press(&orba::app::shortcut("k"), cx);
    });
    cx.run_until_parked();
    assert!(fixture.shown(cx, "orba-palette"));
    fixture.in_window(cx, |window, cx| window.press(&orba::app::shortcut("k"), cx));
    cx.run_until_parked();
    assert!(!fixture.shown(cx, "orba-palette"));

    // A second window with a view of its own.
    let before = cx.update(|cx| cx.windows().len());
    let second = cx.update(|cx| orba::app::open_window("Inspector", cx, |_, _| Counter { name: "inspector", count: 5 })).unwrap();
    assert_eq!(cx.update(|cx| cx.windows().len()), before + 1);
    let label = cx
        .update_window(second, |_, window, cx| {
            window.render_frame(cx);
            window.find("inspector").label().map(str::to_owned)
        })
        .unwrap();
    assert_eq!(label.as_deref(), Some("inspector 5"));
    // The first window is as it was.
    assert_eq!(fixture.active(cx), "inbox");
}

#[test]
fn the_default_menus_are_the_ones_each_platform_expects() {
    let menus = orba::app::default_menus("Trip Planner");
    let names: Vec<&str> = menus.iter().map(|menu| menu.name.as_ref()).collect();
    let item_names = |menu: &gpui_kit::Menu| -> Vec<String> {
        menu.items
            .iter()
            .map(|item| match item {
                gpui_kit::MenuItem::Action { name, .. } => name.to_string(),
                gpui_kit::MenuItem::SystemMenu(menu) => format!("[{}]", menu.name),
                gpui_kit::MenuItem::Separator => "-".to_owned(),
                _ => "?".to_owned(),
            })
            .collect()
    };
    if cfg!(target_os = "macos") {
        // The first menu is named after the app, as on every Mac app.
        assert_eq!(names, ["Trip Planner", "File", "Edit", "View", "Window", "Help"]);
        assert_eq!(
            item_names(&menus[0]),
            ["About Trip Planner", "-", "Settings\u{2026}", "-", "[Services]", "-", "Hide Trip Planner", "Hide Others", "Show All", "-", "Quit Trip Planner"]
        );
        assert_eq!(item_names(&menus[1]), ["Close Window"]);
        assert_eq!(item_names(&menus[5]), ["Search Commands\u{2026}"]);
    } else {
        // No app menu: Settings and Exit live in File, About in Help.
        assert_eq!(names, ["File", "Edit", "View", "Window", "Help"]);
        assert_eq!(item_names(&menus[0]), ["Close Window", "-", "Settings\u{2026}", "-", "Exit"]);
        assert_eq!(item_names(&menus[4]), ["Search Commands\u{2026}", "-", "About Trip Planner"]);
    }
    let edit = menus.iter().find(|menu| menu.name.as_ref() == "Edit").unwrap();
    assert_eq!(item_names(edit), ["Undo", "Redo", "-", "Cut", "Copy", "Paste", "Select All"]);
    let view = menus.iter().find(|menu| menu.name.as_ref() == "View").unwrap();
    if cfg!(target_os = "macos") {
        // macOS adds its own Enter Full Screen; a second would show twice.
        assert_eq!(item_names(view), ["Command Palette\u{2026}", "Toggle Sidebar", "-", "Increase Interface Size", "Decrease Interface Size", "Reset Interface Size"]);
    } else {
        assert_eq!(item_names(view), ["Command Palette\u{2026}", "Toggle Sidebar", "-", "Increase Interface Size", "Decrease Interface Size", "Reset Interface Size", "-", "Full Screen"]);
    }
    let window = menus.iter().find(|menu| menu.name.as_ref() == "Window").unwrap();
    assert_eq!(item_names(window), ["Minimize", "Zoom", "-", "Close Window"]);
}

#[gpui_kit::test]
fn the_settings_and_sidebar_menu_items_work_from_their_shortcuts(cx: &mut TestAppContext) {
    let fixture = open(cx);
    cx.update(orba::app::init);
    fixture.click(cx, "inbox");
    fixture.in_window(cx, |window, cx| window.press(&orba::app::shortcut(","), cx));
    cx.run_until_parked();
    assert_eq!(fixture.active(cx), "settings");

    assert!(fixture.shown(cx, "orba-shell-palette"), "the sidebar starts open");
    fixture.in_window(cx, |window, cx| window.press(&orba::app::shortcut("\\"), cx));
    cx.run_until_parked();
    assert!(!fixture.shown(cx, "orba-shell-palette"), "and collapses from its shortcut");
}

#[gpui_kit::test]
fn about_opens_a_small_window_with_the_app_s_name_and_version(cx: &mut TestAppContext) {
    let _fixture = open(cx);
    cx.update(|cx| {
        orba::app::init(cx);
        cx.set_global(orba::app::AppInfo::new("Studio", Some("1.2.3".into())));
    });
    let before = cx.update(|cx| cx.windows().len());
    cx.update(|cx| cx.dispatch_action(&orba::app::About));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), before + 1, "About opens its own window");
    cx.update(|cx| cx.dispatch_action(&orba::app::About));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), before + 1, "and asking again brings it forward instead of opening another");
}

#[gpui_kit::test]
fn the_sidebar_rows_follow_the_density(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let height = |cx: &mut TestAppContext| fixture.in_window(cx, |window, _| window.find("orba-nav-inbox").bounds().size.height);
    cx.update(|cx| orba::density::set(orba::density::Density::Compact, cx)).unwrap();
    let compact = height(cx);
    cx.update(|cx| orba::density::set(orba::density::Density::Relaxed, cx)).unwrap();
    let relaxed = height(cx);
    assert!(relaxed > compact, "relaxed rows ({relaxed:?}) are taller than compact ones ({compact:?})");
}

gpui_kit::actions!(app_shell_test, [Bump]);

/// A page that answers an action, as a page answers its menu commands.
struct Bumped {
    count: usize,
    focus: gpui_kit::FocusHandle,
}

impl Render for Bumped {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().id("bumped").track_focus(&self.focus).on_action(cx.listener(|this, _: &Bump, _, cx| {
            this.count += 1;
            cx.notify();
        }))
    }
}

#[gpui_kit::test]
fn a_menu_command_run_from_the_palette_reaches_the_page_that_handles_it(cx: &mut TestAppContext) {
    let (window, page) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(AppSecrets(Arc::new(MemorySecrets::default())));
        cx.set_global(ActiveModel::default());
        orba::app::init(cx);
        let mut registry = Registry::default();
        registry.menu_command(orba::MenuCommand::new("bump", "Bump the count", Bump));
        cx.set_global(registry);
        let page: Rc<std::cell::RefCell<Option<Entity<Bumped>>>> = Rc::default();
        let made = page.clone();
        let (window, _) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                AppShell::new("Studio", window, cx).page("bumped", "Bumped", move |window, cx| {
                    let bumped = cx.new(|cx| {
                        // The page takes the keyboard when it is made.
                        let focus = cx.focus_handle();
                        focus.focus(window, cx);
                        Bumped { count: 0, focus }
                    });
                    *made.borrow_mut() = Some(bumped.clone());
                    bumped.into()
                })
            })
        })
        .unwrap();
        (AnyWindowHandle::from(window), page)
    });
    let act = |cx: &mut TestAppContext, f: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap();
        cx.run_until_parked();
    };
    act(cx, &|_, _| {});
    // Opened from its shortcut while the page has the keyboard, as the
    // user would. The query box has the keyboard while it is open.
    act(cx, &|window, cx| window.press(&orba::app::shortcut("k"), cx));
    act(cx, &|window, cx| window.input("the count", cx));
    let page = page.borrow().clone().expect("the page was made");
    act(cx, &|window, cx| window.press("enter", cx));
    assert_eq!(page.read_with(cx, |page, _| page.count), 1, "the command did not reach the page");
}

#[gpui_kit::test]
fn an_app_s_own_entries_are_offered_by_what_is_typed(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let queries = asked.clone();
    cx.update(|cx| {
        orba::shell::add_palette_source(cx, move |query, _| {
            queries.borrow_mut().push(query.to_owned());
            ["report.csv", "budget.xlsx"]
                .into_iter()
                .map(|name| {
                    let seen = seen.clone();
                    orba::shell::PaletteEntry::new(format!("Open {name}"), move |_, _| seen.borrow_mut().push(name.to_owned())).detail("Documents")
                })
                .collect()
        })
    });
    fixture.click(cx, "orba-shell-palette");
    fixture.in_window(cx, |window, cx| {
        window.click("orba-palette-input", cx);
        window.input("Budget", cx);
    });
    cx.run_until_parked();
    assert_eq!(fixture.in_window(cx, |window, _| window.find(("orba-palette-item", 0u64)).label().map(str::to_owned)).as_deref(), Some("Open budget.xlsx"));
    assert!(!fixture.shown(cx, ("orba-palette-item", 1u64)));
    // The source is told what was typed, in lower case.
    assert_eq!(asked.borrow().last().map(String::as_str), Some("budget"));
    fixture.click(cx, ("orba-palette-item", 0u64));
    assert_eq!(*opened.borrow(), ["budget.xlsx"]);
    assert!(!fixture.shown(cx, "orba-palette"));
}

/// An app's sidebar section: its items, or their initials when the sidebar is a rail.
struct Pinned;

impl Render for Pinned {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = if orba::shell::sidebar_collapsed(cx) { "R" } else { "report.csv" };
        div().id("pinned-item").test_support().aria_label(text).child(text)
    }
}

#[gpui_kit::test]
fn an_app_s_section_sits_under_the_pages_and_follows_the_sidebar(cx: &mut TestAppContext) {
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(ActiveModel::default());
        cx.set_global(Registry::default());
        let (window, shell) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let pinned = cx.new(|_| Pinned);
            cx.new(|cx| AppShell::new("Studio", window, cx).page("inbox", "Inbox", |_, cx| cx.new(|_| Counter { name: "inbox", count: 0 }).into()).section("Pinned", pinned))
        })
        .unwrap();
        (AnyWindowHandle::from(window), shell)
    });
    let fixture = Fixture { window, shell, built: Rc::default(), ran: Rc::default() };
    assert_eq!(fixture.label(cx, "pinned-item"), "report.csv");
    // Under the pages.
    let (page, item) = fixture.in_window(cx, |window, _| (window.find("orba-nav-inbox").bounds(), window.find("pinned-item").bounds()));
    assert!(item.origin.y > page.origin.y, "{page:?} {item:?}");

    // Collapsed to a rail, the section draws itself for it.
    fixture.click(cx, "orba-shell-collapse");
    assert_eq!(fixture.label(cx, "pinned-item"), "R");
    fixture.click(cx, "orba-shell-collapse");
    assert_eq!(fixture.label(cx, "pinned-item"), "report.csv");
}

/// A page with a long tree in a side column, as an app's workspace has.
struct Workspace;

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::Styled as _;
        let items: Vec<orba::ui::TreeItem> = (0..500).map(|index| orba::ui::TreeItem::new(format!("t{index}"), format!("table_{index:04}"))).collect();
        let rows = orba::ui::TreeState::new().rows(&items);
        div()
            .flex()
            .size_full()
            .child(div().w(gpui_kit::px(220.)).h_full().flex().flex_col().child(div().flex_1().min_h_0().child(orba::ui::TreeView::new("side", rows, None))))
            .child(div().flex_1().child("main"))
    }
}

#[gpui_kit::test]
fn a_page_s_long_tree_scrolls_inside_the_shell(cx: &mut TestAppContext) {
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(ActiveModel::default());
        cx.set_global(Registry::default());
        let (window, shell) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| AppShell::new("Studio", window, cx).page("work", "Work", |_, cx| cx.new(|_| Workspace).into()))
        })
        .unwrap();
        (AnyWindowHandle::from(window), shell)
    });
    let fixture = Fixture { window, shell, built: Rc::default(), ran: Rc::default() };
    let drawn = |cx: &mut TestAppContext| fixture.in_window(cx, |window, _| (0..500).filter(|index| !window.find_all(format!("side-t{index}")).is_empty()).count());
    // Only what fits is built: the tree is as tall as the page, not as its rows.
    assert!(drawn(cx) < 100, "{} rows were built", drawn(cx));
    fixture.in_window(cx, |window, cx| window.scroll("side-t3", gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -40.)), cx));
    cx.run_until_parked();
    assert!(fixture.in_window(cx, |window, _| window.find_all("side-t0").is_empty()), "the first row is still in view");
}
