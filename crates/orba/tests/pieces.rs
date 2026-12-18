//! The larger shared pieces: choices with marks and groups, the key/value
//! editor, a set of form fields, document tabs, the tree and the drawer.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _, TestAppContext, Window, WindowOptions, div};
use orba::data::Settings;
use orba::icons::Lucide;
use orba::memory::{self, Split};
use orba::models::AppSettings;
use orba::ui::input::Input;
use orba::ui::{Choice, Drawer, Entry, Fields, FieldsEvent, Pair, Pairs, PairsChanged, TabLabel, TabStrip, Tabs, Tone, TreeItem, TreeState, TreeView, segmented, select};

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

    fn type_into(&self, cx: &mut TestAppContext, id: impl Into<ElementId>, text: &str) {
        let id = id.into();
        self.in_window(cx, |window, cx| {
            window.click(id, cx);
            window.press(&orba::app::shortcut("a"), cx);
            window.input(text, cx);
        });
        cx.run_until_parked();
    }
}

fn open<V: Render + 'static>(cx: &mut TestAppContext, settings: Option<&Settings>, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> Fixture<V> {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        if let Some(settings) = settings {
            cx.set_global(AppSettings(settings.clone()));
        }
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| build(window, cx))).unwrap();
        (AnyWindowHandle::from(window), view)
    });
    Fixture { window, view }
}

struct Choices {
    env: &'static str,
    view: &'static str,
    managed: usize,
}

impl Render for Choices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let envs = [Choice::new("dev", "Development").tone(Tone::Success).group("Safe"), Choice::new("staging", "Staging").tone(Tone::Warning).group("Safe"), Choice::new("prod", "Production").tone(Tone::Danger).group("Careful")];
        let views = [Choice::new("pretty", "Pretty").disabled(true), Choice::new("raw", "Raw"), Choice::new("tree", "Tree").icon(Lucide::ListTree)];
        div()
            .child(
                select("env", envs, &self.env, cx.listener(|this, env: &&'static str, _, cx| {
                    this.env = env;
                    cx.notify();
                }))
                .ghost()
                .item("Manage environments…", cx.listener(|this, _, _, _| this.managed += 1)),
            )
            .child(segmented("view", views, &self.view, cx.listener(|this, view: &&'static str, _, cx| {
                this.view = view;
                cx.notify();
            })))
            .child(select("range", [(1, "1h"), (2, "2h")], &1, |_: &i32, _, _| {}).disabled(true))
    }
}

#[gpui_kit::test]
fn options_can_be_marked_grouped_switched_off_and_followed_by_an_action(cx: &mut TestAppContext) {
    let choices = open(cx, None, |_, _| Choices { env: "dev", view: "raw", managed: 0 });
    // An option that is switched off cannot be chosen.
    choices.click(cx, ("view", 0usize));
    choices.view.read_with(cx, |choices, _| assert_eq!(choices.view, "raw"));
    choices.click(cx, ("view", 2usize));
    choices.view.read_with(cx, |choices, _| assert_eq!(choices.view, "tree"));

    // A marked option still names itself to a test or a screen reader.
    assert_eq!(choices.in_window(cx, |window, _| window.find("env").label().map(str::to_owned)), Some("Development".into()));
    choices.click(cx, "env");
    choices.click(cx, ("env", 2usize));
    choices.view.read_with(cx, |choices, _| assert_eq!(choices.env, "prod"));
    // The item under the options does its own thing and chooses nothing.
    choices.click(cx, "env");
    choices.click(cx, ("env-item", 0usize));
    choices.view.read_with(cx, |choices, _| assert_eq!((choices.env, choices.managed), ("prod", 1)));
    // A dropdown switched off shows its choice and does not open.
    assert_eq!(choices.in_window(cx, |window, _| window.find("range").label().map(str::to_owned)), Some("1h".into()));
    choices.click(cx, "range");
    assert!(!choices.shown(cx, ("range", 1usize)));
}

struct Variables {
    pairs: Entity<Pairs>,
    changes: usize,
}

impl Render for Variables {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.pairs.clone()
    }
}

#[gpui_kit::test]
fn keys_and_values_are_edited_in_rows_with_an_empty_one_always_last(cx: &mut TestAppContext) {
    let variables = open(cx, None, |window, cx| {
        let pairs = cx.new(|cx| Pairs::new(&[Pair::new("region", "eu")], window, cx).secrets());
        cx.subscribe(&pairs, |this: &mut Variables, _, _: &PairsChanged, _| this.changes += 1).detach();
        Variables { pairs, changes: 0 }
    });
    let values = |cx: &mut TestAppContext| variables.view.read_with(cx, |variables, cx| variables.pairs.read(cx).values(cx));
    assert_eq!(values(cx), [Pair::new("region", "eu")]);
    // Typing in the empty row at the end fills it and adds another.
    assert!(!variables.shown(cx, ("orba-pairs-key", 2usize)));
    variables.type_into(cx, ("orba-pairs-key", 1usize), "token");
    variables.type_into(cx, ("orba-pairs-value", 1usize), "s3cret");
    assert!(variables.shown(cx, ("orba-pairs-key", 2usize)));
    assert_eq!(values(cx), [Pair::new("region", "eu"), Pair::new("token", "s3cret")]);

    // A row can be switched off without losing it, and marked secret.
    variables.click(cx, ("orba-pairs-on", 0usize));
    variables.click(cx, ("orba-pairs-secret", 1usize));
    let now = values(cx);
    assert!(!now[0].enabled && now[1].secret && now[1].value == "s3cret");
    // The last, empty row has nothing to switch off or remove.
    assert!(!variables.shown(cx, ("orba-pairs-remove", 2usize)));
    variables.click(cx, ("orba-pairs-remove", 0usize));
    assert_eq!(values(cx).len(), 1);
    assert!(variables.view.read_with(cx, |variables, _| variables.changes) >= 5);

    // Rewriting the table with what it already holds says nothing changed.
    let before = variables.view.read_with(cx, |variables, _| variables.changes);
    let same = values(cx);
    variables.in_window(cx, |window, cx| variables.view.update(cx, |variables, cx| variables.pairs.update(cx, |pairs, cx| pairs.set_values(&same, window, cx))));
    assert_eq!(variables.view.read_with(cx, |variables, _| variables.changes), before);

    // A row the user empties is not taken away while they type, even when
    // the view writes back what the table holds; and one empty row at the
    // end is enough.
    variables.type_into(cx, ("orba-pairs-key", 1usize), "x");
    assert!(variables.shown(cx, ("orba-pairs-key", 2usize)));
    variables.in_window(cx, |window, cx| window.press("backspace", cx));
    cx.run_until_parked();
    assert!(!variables.shown(cx, ("orba-pairs-key", 2usize)), "two empty rows at the end");
    let typed = values(cx);
    variables.in_window(cx, |window, cx| variables.view.update(cx, |variables, cx| variables.pairs.update(cx, |pairs, cx| pairs.set_values(&typed, window, cx))));
    variables.in_window(cx, |window, cx| window.input("y", cx));
    cx.run_until_parked();
    assert_eq!(values(cx).last().map(|pair| pair.key.as_str()), Some("y"), "the row being typed in was rebuilt");
    // The empty last row has no lock.
    assert!(!variables.shown(cx, ("orba-pairs-secret", 2usize)));
}

struct Connection {
    fields: Entity<Fields>,
    events: Vec<FieldsEvent>,
}

impl Render for Connection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = self.fields.read(cx);
        div().child(Input::new(fields.input("host")).id("host")).child(Input::new(fields.input("port")).id("port")).child(Input::new(fields.input("password")).id("password"))
    }
}

#[gpui_kit::test]
fn a_set_of_fields_is_read_and_filled_by_name_and_reports_enter(cx: &mut TestAppContext) {
    let form = open(cx, None, |window, cx| {
        let fields = Fields::new(window, cx, [Entry::text("host"), Entry::text("port").value("5432"), Entry::secret("password")]);
        cx.subscribe(&fields, |this: &mut Connection, _, event: &FieldsEvent, _| this.events.push(event.clone())).detach();
        Connection { fields, events: Vec::new() }
    });
    let fields = form.view.read_with(cx, |form, _| form.fields.clone());
    form.type_into(cx, "host", "  db.example.com ");
    form.type_into(cx, "password", "hunter2");
    fields.read_with(cx, |fields, cx| {
        // Trimmed for use; exactly as typed when that matters.
        assert_eq!(fields.get("host", cx), "db.example.com");
        assert_eq!(fields.raw("host", cx), "  db.example.com ");
        assert_eq!(fields.get("port", cx), "5432");
        // A secret box gives its real text, not the dots.
        assert_eq!(fields.get("password", cx), "hunter2");
        assert!(!fields.is_blank("host", cx));
        assert_eq!(fields.values(cx).len(), 3);
    });
    form.in_window(cx, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    form.view.read_with(cx, |form, _| {
        assert!(form.events.contains(&FieldsEvent::Changed("host")));
        assert_eq!(form.events.last(), Some(&FieldsEvent::Submitted("password")));
    });
    form.in_window(cx, |window, cx| fields.update(cx, |fields, cx| fields.fill([("host", "localhost"), ("port", "3306")], window, cx)));
    fields.read_with(cx, |fields, cx| assert_eq!((fields.get("host", cx), fields.get("port", cx)), ("localhost".to_string(), "3306".to_string())));
    form.in_window(cx, |window, cx| fields.update(cx, |fields, cx| fields.clear(window, cx)));
    fields.read_with(cx, |fields, cx| assert!(fields.is_blank("host", cx) && fields.is_blank("password", cx)));
}

struct Editor {
    tabs: Tabs<String>,
    unsaved: Vec<String>,
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels: Vec<TabLabel> = self.tabs.keys().iter().map(|name| TabLabel::new(name.clone()).icon(Lucide::FileText).unsaved(self.unsaved.contains(name))).collect();
        TabStrip::new("docs", labels, self.tabs.active_index())
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                this.tabs.select(*index);
                this.tabs.remember("editor.tabs", cx);
                cx.notify();
            }))
            .on_close(cx.listener(|this, index: &usize, _, cx| {
                // A tab with unsaved work stays open.
                if this.tabs.keys().get(*index).is_some_and(|name| !this.unsaved.contains(name)) {
                    this.tabs.close(*index);
                    this.tabs.remember("editor.tabs", cx);
                }
                cx.notify();
            }))
    }
}

fn open_editor(cx: &mut TestAppContext, settings: &Settings) -> Fixture<Editor> {
    open(cx, Some(settings), |_, cx| Editor { tabs: Tabs::recall("editor.tabs", cx), unsaved: vec!["b".into()] })
}

#[gpui_kit::test]
fn document_tabs_are_selected_and_closed_by_the_strip_and_come_back_next_time(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let editor = open_editor(first, &settings);
    editor.view.update(first, |editor, cx| {
        for name in ["a", "b", "c"] {
            editor.tabs.open(name.to_string());
        }
        cx.notify();
    });
    let state = |cx: &mut TestAppContext, editor: &Fixture<Editor>| editor.view.read_with(cx, |editor, _| (editor.tabs.keys().to_vec(), editor.tabs.active().cloned()));
    assert_eq!(state(first, &editor), (vec!["a".to_string(), "b".into(), "c".into()], Some("c".into())));

    editor.click(first, ("docs", 0usize));
    assert_eq!(state(first, &editor).1.as_deref(), Some("a"));
    assert_eq!(editor.in_window(first, |window, _| window.find(("docs", 0usize)).selected()), Some(true));
    // Closing a tab does not select it, and the view may refuse.
    editor.click(first, ("docs-close", 2usize));
    assert_eq!(state(first, &editor), (vec!["a".to_string(), "b".into()], Some("a".into())));
    editor.click(first, ("docs-close", 1usize));
    assert_eq!(state(first, &editor).0.len(), 2, "a tab with unsaved changes was closed");
    first.update(memory::flush);

    let again = open_editor(second, &settings);
    assert_eq!(state(second, &again), (vec!["a".to_string(), "b".into()], Some("a".into())));
    // Everything the view's rule lets go can be closed at once.
    again.view.update(second, |editor, _| {
        let unsaved = editor.unsaved.clone();
        let closed = editor.tabs.close_where(|_, name| !unsaved.contains(name));
        assert_eq!(closed, ["a"]);
        assert_eq!(editor.tabs.active().map(String::as_str), Some("b"));
    });
    // When the one showing goes, its neighbour shows, not the last tab.
    let mut tabs: Tabs<&str> = Tabs::new();
    for key in ["a", "b", "c", "d"] {
        tabs.open_at_end(key);
    }
    tabs.select(1);
    assert_eq!(tabs.close_where(|_, key| ["b", "a"].contains(key)), ["a", "b"]);
    assert_eq!(tabs.active(), Some(&"c"));
    tabs.select(1);
    tabs.close_where(|_, key| *key == "d");
    assert_eq!(tabs.active(), Some(&"c"));
}

struct Files {
    tree: TreeState,
    opened: Vec<SharedString>,
}

fn items() -> Vec<TreeItem> {
    vec![
        TreeItem::new("src", "src").icon(Lucide::Folder).count(2).children([TreeItem::new("src/main.rs", "main.rs").detail("rust"), TreeItem::new("src/lib.rs", "lib.rs").detail("rust")]),
        TreeItem::new("docs", "docs").children([TreeItem::new("docs/guide.md", "guide.md")]),
        TreeItem::new("README.md", "README.md"),
    ]
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        TreeView::new("files", self.tree.rows(&items()), self.tree.selected().cloned())
            .on_select(cx.listener(|this, id: &SharedString, _, cx| {
                this.tree.select(Some(id.clone()));
                cx.notify();
            }))
            .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
                this.tree.toggle(id.clone());
                this.tree.remember(cx);
                cx.notify();
            }))
            .on_open(cx.listener(|this, id: &SharedString, _, _| this.opened.push(id.clone())))
    }
}

fn open_files(cx: &mut TestAppContext, settings: &Settings) -> Fixture<Files> {
    open(cx, Some(settings), |_, cx| Files { tree: TreeState::new().remembered("files.open", cx), opened: Vec::new() })
}

#[gpui_kit::test]
fn a_tree_opens_folders_selects_rows_filters_and_remembers_what_was_open(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let files = open_files(first, &settings);
    // Folders start closed.
    assert!(!files.shown(first, "files-src/main.rs"));
    // The chevron opens a folder without selecting it.
    files.click(first, "files-src-toggle");
    assert!(files.shown(first, "files-src/main.rs"));
    files.view.read_with(first, |files, _| assert!(files.tree.selected().is_none()));
    // A row is selected by clicking it.
    files.click(first, "files-src/lib.rs");
    files.view.read_with(first, |files, _| assert_eq!(files.tree.selected().map(|id| id.as_ref()), Some("src/lib.rs")));
    assert_eq!(files.in_window(first, |window, _| window.find("files-src/lib.rs").selected()), Some(true));

    // A filter shows what matches with the folders above it, opened.
    files.view.update(first, |files, cx| {
        files.tree.set_filter("GUIDE");
        cx.notify();
    });
    assert!(files.shown(first, "files-docs/guide.md") && files.shown(first, "files-docs"));
    assert!(!files.shown(first, "files-src") && !files.shown(first, "files-README.md"));
    // A folder the filter holds open stays as the user had it: clicking it
    // now does not quietly open it for later.
    files.click(first, "files-docs");
    files.view.read_with(first, |files, _| assert!(!files.tree.is_open("docs"), "the row's click"));
    files.click(first, "files-docs-toggle");
    files.view.read_with(first, |files, _| assert!(!files.tree.is_open("docs"), "the chevron's click"));
    files.view.update(first, |files, cx| {
        files.tree.set_filter("");
        cx.notify();
    });
    // The filter opened `docs` only while it was typed.
    assert!(!files.shown(first, "files-docs/guide.md"));
    first.update(memory::flush);

    let again = open_files(second, &settings);
    assert!(again.shown(second, "files-src/main.rs"), "the folder that was open did not come back open");
    assert!(!again.shown(second, "files-docs/guide.md"));
}

#[gpui_kit::test]
fn something_about_one_item_of_many_is_kept_for_the_latest_few(cx: &mut TestAppContext) {
    cx.update(|cx| {
        for request in 0..5 {
            memory::remember_for("request.tab", &format!("r{request}"), &request, 3, cx);
        }
        // The oldest fell off; the three latest are there.
        assert_eq!(memory::recall_for::<i32>("request.tab", "r0", cx), None);
        assert_eq!(memory::recall_for::<i32>("request.tab", "r1", cx), None);
        assert_eq!(memory::recall_for::<i32>("request.tab", "r2", cx), Some(2));
        // Remembering one again makes it the latest and changes its value.
        memory::remember_for("request.tab", "r2", &20, 3, cx);
        memory::remember_for("request.tab", "r9", &9, 3, cx);
        assert_eq!(memory::recall_for::<i32>("request.tab", "r2", cx), Some(20));
        assert_eq!(memory::recall_for::<i32>("request.tab", "r3", cx), None);
    });
}

struct Workbench {
    split: Split,
    open: bool,
    beside: bool,
}

impl Render for Workbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::prelude::FluentBuilder as _;
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _};
        div().size_full().child(
            Drawer::new("console", "Console", &self.split)
                .when(self.beside, |drawer| drawer.beside(gpui_kit::px(300.)))
                .open(self.open)
                .on_close(cx.listener(|this, _, _, cx| {
                    this.open = false;
                    cx.notify();
                }))
                .main(div().id("page").test_support().child("The page"))
                .child(div().id("console-line").test_support().child("ready")),
        )
    }
}

#[gpui_kit::test]
fn a_drawer_sits_under_the_page_and_closes(cx: &mut TestAppContext) {
    let bench = open(cx, None, |_, cx| Workbench { split: Split::new("bench.drawer", cx), open: true, beside: false });
    // It slides open first.
    cx.executor().advance_clock(orba::ui::DRAWER_SLIDE * 2);
    assert!(bench.shown(cx, "page") && bench.shown(cx, "console-line"));
    let (page, line) = bench.in_window(cx, |window, _| (window.find("page").bounds(), window.find("console-line").bounds()));
    assert!(line.origin.y > page.origin.y, "under the page: {page:?} {line:?}");
    bench.click(cx, "console-close");
    // And slides closed.
    cx.executor().advance_clock(orba::ui::DRAWER_SLIDE * 2);
    assert!(bench.shown(cx, "page") && !bench.shown(cx, "console-line"));
}

/// A list beside a drawer showing the row chosen.
struct Rows {
    split: Split,
    shown: Option<&'static str>,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{InteractiveElement as _, StatefulInteractiveElement as _, TestSupportExt as _};
        let row = |name: &'static str| {
            div().id(name).test_support().h(gpui_kit::px(30.)).child(name).on_click(cx.listener(move |this, _, _, cx| {
                this.shown = Some(name);
                cx.notify();
            }))
        };
        let view = cx.entity().downgrade();
        div().size_full().child(
            Drawer::new("details", "Details", &self.split)
                .beside(gpui_kit::px(300.))
                .open(self.shown.is_some())
                .on_close(cx.listener(|this, _, _, cx| {
                    this.shown = None;
                    cx.notify();
                }))
                .close_on_click_outside(move |cx| view.upgrade().and_then(|view| view.read(cx).shown).unwrap_or_default().into())
                .main(div().id("list").test_support().size_full().child(row("row-a")).child(row("row-b")).child(div().id("blank").test_support().h(gpui_kit::px(200.))))
                .child(div().id("shown").test_support().child(self.shown.unwrap_or_default())),
        )
    }
}

#[gpui_kit::test]
fn a_click_beside_a_drawer_closes_it_unless_it_opened_something_else_there(cx: &mut TestAppContext) {
    use gpui_kit::MouseButton;
    use gpui_kit::test::TestEventExt as _;
    let bench = open(cx, None, |_, cx| Rows { split: Split::new("bench.rows", cx), shown: Some("row-a") });
    let settle = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(orba::ui::DRAWER_SLIDE * 2);
        cx.run_until_parked();
    };
    settle(cx);

    // Another row: the drawer shows it.
    bench.click(cx, "row-b");
    settle(cx);
    assert_eq!(bench.view.read_with(cx, |rows, _| rows.shown), Some("row-b"));

    // A drag on the page (selecting) leaves it open.
    let blank = bench.in_window(cx, |window, _| window.find("blank").bounds());
    bench.in_window(cx, |window, cx| {
        let from = blank.center();
        let to = gpui_kit::point(from.x + gpui_kit::px(80.), from.y);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    settle(cx);
    assert_eq!(bench.view.read_with(cx, |rows, _| rows.shown), Some("row-b"));

    // A click on nothing in particular closes it.
    bench.click(cx, "blank");
    settle(cx);
    assert_eq!(bench.view.read_with(cx, |rows, _| rows.shown), None);
    assert!(!bench.shown(cx, "shown"));
}

#[gpui_kit::test]
fn a_drawer_can_open_beside_the_page(cx: &mut TestAppContext) {
    let bench = open(cx, None, |_, cx| Workbench { split: Split::new("bench.details", cx), open: true, beside: true });
    cx.executor().advance_clock(orba::ui::DRAWER_SLIDE * 2);
    let (page, line) = bench.in_window(cx, |window, _| (window.find("page").bounds(), window.find("console-line").bounds()));
    // To the right of the page, level with its top, and as wide as asked.
    assert!(line.origin.x > page.origin.x && (line.origin.y - page.origin.y).abs() < gpui_kit::px(60.), "{page:?} {line:?}");
    let drawer = bench.in_window(cx, |window, _| window.find("console-body").bounds());
    assert!((drawer.size.width - gpui_kit::px(300.)).abs() < gpui_kit::px(2.), "{drawer:?}");
}

gpui_kit::actions!(pieces_test, [NewNote, Archive]);

struct Notes {
    made: usize,
    focus: gpui_kit::FocusHandle,
}

impl Render for Notes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        div().size_full().track_focus(&self.focus).on_action(cx.listener(|notes, _: &NewNote, _, _| notes.made += 1))
    }
}

#[gpui_kit::test]
fn a_command_registered_once_has_a_shortcut_a_menu_item_and_a_hint(cx: &mut TestAppContext) {
    use orba::{MenuCommand, Registry};
    let notes = open(cx, None, |window, cx| {
        let mut registry = Registry::default();
        registry.menu_command(MenuCommand::new("notes.new", "New note", NewNote).keys("cmd-shift-n").menu("File"));
        registry.menu_command(MenuCommand::new("notes.archive", "Archive", Archive).menu("Notes"));
        registry.menu_command(MenuCommand::new("view.first", "Refresh", Archive).menu("View").first());
        registry.menu_command(MenuCommand::new("view.second", "Reload all", Archive).menu("View").first().separated());
        cx.set_global(registry);
        orba::app::bind_commands(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Notes { made: 0, focus }
    });
    // The shortcut does it.
    let keys = format!("{}-shift-n", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" });
    notes.in_window(cx, |window, cx| window.press(&keys, cx));
    cx.run_until_parked();
    notes.view.read_with(cx, |notes, _| assert_eq!(notes.made, 1));

    cx.update(|cx| {
        // The hint is the shortcut as the platform writes it.
        let hint = orba::app::hint("notes.new", cx).unwrap();
        assert_eq!(hint, if cfg!(target_os = "macos") { "\u{21e7}\u{2318}N" } else { "Ctrl+Shift+N" });
        assert_eq!(orba::app::hint("notes.archive", cx), None);

        // The menus hold it: in File, and in a menu of the app's own
        // that sits before Window.
        let menus = orba::app::menus("Notes app", cx);
        let names: Vec<String> = menus.iter().map(|menu| menu.name.to_string()).collect();
        let (notes_menu, window_menu) = (names.iter().position(|name| name == "Notes").unwrap(), names.iter().position(|name| name == "Window").unwrap());
        assert!(notes_menu < window_menu, "{names:?}");
        let file = menus.iter().find(|menu| menu.name.as_ref() == "File").unwrap();
        let listed = file.items.iter().any(|item| matches!(item, gpui_kit::MenuItem::Action { name, .. } if name.as_ref() == "New note"));
        assert!(listed);
        // Commands listed first keep the order they were registered in,
        // with one line under them.
        let view = menus.iter().find(|menu| menu.name.as_ref() == "View").unwrap();
        let start: Vec<String> = view.items.iter().take(3).map(|item| match item {
            gpui_kit::MenuItem::Action { name, .. } => name.to_string(),
            gpui_kit::MenuItem::Separator => "-".into(),
            _ => "?".into(),
        }).collect();
        assert_eq!(start, ["Refresh", "Reload all", "-"]);
    });
}

#[gpui_kit::test]
fn the_app_is_told_when_files_in_a_watched_folder_change_until_the_watch_is_dropped(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;
    let folder = std::env::temp_dir().join(format!("orba-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    // The system may report the folder by another name (/private/tmp).
    let folder = folder.canonicalize().unwrap();
    let calls: Rc<RefCell<Vec<Vec<std::path::PathBuf>>>> = Rc::default();
    let seen = calls.clone();
    // The names of the files reported so far.
    fn reported(calls: &[Vec<std::path::PathBuf>]) -> Vec<String> {
        let mut names: Vec<String> = calls.iter().flatten().filter_map(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned()).collect();
        names.sort();
        names.dedup();
        names
    }
    let watch = cx.update(|cx| orba::files::watch(&folder, cx, move |paths, _| seen.borrow_mut().push(paths))).unwrap();

    // One save that writes two files in quick succession.
    orba::files::write_atomically(&folder.join("a.txt"), "one").unwrap();
    orba::files::write_atomically(&folder.join("b.txt"), "two").unwrap();
    // The system reports changes in its own time; give it up to ten seconds.
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        if reported(&calls.borrow()).len() >= 2 {
            break;
        }
    }
    let told = calls.borrow().clone();
    let names = reported(&told);
    assert!(names.contains(&"a.txt".to_string()) && names.contains(&"b.txt".to_string()), "{told:?}");
    // Changes are gathered: far fewer calls than the system's own events
    // (each file is written, renamed and so on).
    assert!(told.len() <= 2, "{} calls for one burst: {told:?}", told.len());
    let before = told.len();

    // Once the watch is dropped, nothing more is reported.
    drop(watch);
    std::fs::write(folder.join("c.txt"), "three").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(calls.borrow().len(), before);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui_kit::test]
fn a_tree_can_open_folders_at_first_and_keep_some_shut_while_filtering(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let tables = || vec![TreeItem::new("tables", "Tables").children([TreeItem::new("orders", "orders").detail("table").children([TreeItem::new("orders.id", "id")]).closed_while_filtering()])];
    let labels = |tree: &TreeState| tree.rows(&tables()).iter().map(|row| row.label.to_string()).collect::<Vec<_>>();
    first.update(|cx| {
        cx.set_global(AppSettings(settings.clone()));
        // The first time, the folders named are open.
        let mut tree = TreeState::new().remembered("schema.tree", cx).open_at_first(["tables"]).filter_labels_only();
        assert_eq!(labels(&tree), ["Tables", "orders"]);
        // A folder that is itself the thing looked for stays shut while
        // filtering, and detail text is not searched.
        tree.set_filter("ord");
        assert_eq!(labels(&tree), ["Tables", "orders"]);
        tree.set_filter("table");
        assert_eq!(labels(&tree), ["Tables", "orders"], "the folder's own label matches");
        // A folder that is only a heading does not match by its own name.
        tree.set_filter("tab");
        let headed = [TreeItem::new("tables", "Tables").heading().children([TreeItem::new("orders", "orders"), TreeItem::new("tabs", "tabs")])];
        let shown: Vec<String> = tree.rows(&headed).iter().map(|row| row.label.to_string()).collect();
        assert_eq!(shown, ["Tables", "tabs"]);
        tree.set_filter("");
        // The user closes it.
        tree.toggle("tables");
        tree.remember(cx);
        memory::flush(cx);
    });
    second.update(|cx| {
        cx.set_global(AppSettings(settings.clone()));
        // Their choice stands: it is not opened again.
        let tree = TreeState::new().remembered("schema.tree", cx).open_at_first(["tables"]);
        assert_eq!(labels(&tree), ["Tables"]);
    });
    let mut tabs: Tabs<&str> = Tabs::new();
    tabs.open("a");
    tabs.open("b");
    tabs.select(0);
    tabs.open_at_end("c");
    assert_eq!((tabs.keys(), tabs.active()), (&["a", "b", "c"][..], Some(&"c")));
}

struct Schema {
    tree: TreeState,
    opened: Vec<SharedString>,
}

impl Render for Schema {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [TreeItem::new("orders", "orders").children([TreeItem::new("orders.id", "id")])];
        TreeView::new("schema", self.tree.rows(&items), None)
            .toggle_on_click(false)
            .on_select(cx.listener(|this, id: &SharedString, _, _| this.opened.push(id.clone())))
            .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
                this.tree.toggle(id.clone());
                cx.notify();
            }))
    }
}

#[gpui_kit::test]
fn a_folder_that_is_a_thing_to_open_is_opened_by_its_row_and_unfolded_by_its_chevron(cx: &mut TestAppContext) {
    let schema = open(cx, None, |_, _| Schema { tree: TreeState::new(), opened: Vec::new() });
    schema.click(cx, "schema-orders");
    schema.view.read_with(cx, |schema, _| assert_eq!(schema.opened, [SharedString::from("orders")]));
    assert!(!schema.shown(cx, "schema-orders.id"), "clicking the row unfolded it");
    schema.click(cx, "schema-orders-toggle");
    assert!(schema.shown(cx, "schema-orders.id"));
    schema.view.read_with(cx, |schema, _| assert_eq!(schema.opened.len(), 1));
}

#[test]
fn a_badge_is_drawn_before_a_label_and_is_not_searched() {
    let green = gpui_kit::hsla(0.33, 0.6, 0.4, 1.);
    let items = [TreeItem::new("shop", "Shop").children([TreeItem::new("list", "List orders").badge("GET", Some(green)), TreeItem::new("make", "Make an order").badge("POST", None)])];
    let mut tree = TreeState::new();
    tree.toggle("shop");
    let rows = tree.rows(&items);
    assert_eq!(rows[1].badge, Some(("GET".into(), Some(green))));
    assert_eq!(rows[2].badge, Some(("POST".into(), None)));
    assert_eq!(rows[0].badge, None);
    // Typing a method finds nothing: the filter looks at what the user named.
    tree.set_filter("get");
    assert!(tree.rows(&items).is_empty());
    tree.set_filter("order");
    assert_eq!(tree.rows(&items).len(), 3);
    // A tab carries one too.
    let _ = TabLabel::new("List orders").badge("GET", Some(green));
}

/// A tree of a thousand tables, in a side panel of the height a window gives it.
struct Catalog {
    scroll: gpui_kit::UniformListScrollHandle,
}

fn catalog_items() -> Vec<TreeItem> {
    (0..1000).map(|index| TreeItem::new(format!("t{index}"), format!("table_{index:04}"))).collect()
}

impl Render for Catalog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = TreeState::new().rows(&catalog_items());
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(TreeView::new("catalog", rows, None).track_scroll(&self.scroll)))
    }
}

#[gpui_kit::test]
fn a_long_tree_builds_only_the_rows_in_view_and_can_be_scrolled_to_any(cx: &mut TestAppContext) {
    let tree = open(cx, None, |_, _| Catalog { scroll: gpui_kit::UniformListScrollHandle::new() });
    let drawn = |cx: &mut TestAppContext| tree.in_window(cx, |window, _| (0..1000).filter(|index| !window.find_all(format!("catalog-t{index}")).is_empty()).collect::<Vec<_>>());
    let first = drawn(cx);
    assert!(first.contains(&0) && !first.contains(&999), "{first:?}");
    // Only about a window's worth: not the thousand.
    assert!(first.len() < 100, "{} rows were built", first.len());

    let scroll = tree.view.read_with(cx, |catalog, _| catalog.scroll.clone());
    scroll.scroll_to_item(999, gpui_kit::ScrollStrategy::Center);
    cx.run_until_parked();
    tree.in_window(cx, |window, _| window.refresh());
    let last = drawn(cx);
    assert!(last.contains(&999) && !last.contains(&0), "{last:?}");
}

/// A short tree in a box whose height follows its content is as tall as its rows.
#[gpui_kit::test]
fn a_tree_in_a_box_without_a_height_shows_all_its_rows(cx: &mut TestAppContext) {
    struct Short;
    impl Render for Short {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = TreeState::new().rows(&[TreeItem::new("a", "A"), TreeItem::new("b", "B"), TreeItem::new("c", "C")]);
            div().flex().flex_col().child(div().p_2().child(TreeView::new("short", rows, None))).child("below")
        }
    }
    let short = open(cx, None, |_, _| Short);
    let (a, c) = short.in_window(cx, |window, _| (window.find("short-a").bounds(), window.find("short-c").bounds()));
    // Every row is laid out, one under another, rather than squeezed to nothing.
    assert!(a.size.height > gpui_kit::px(0.) && c.size.height == a.size.height && c.origin.y > a.origin.y, "{a:?} {c:?}");
}

#[gpui_kit::test]
fn a_long_tree_scrolls_with_the_wheel(cx: &mut TestAppContext) {
    let tree = open(cx, None, |_, _| Catalog { scroll: gpui_kit::UniformListScrollHandle::new() });
    let drawn = |cx: &mut TestAppContext| tree.in_window(cx, |window, _| (0..1000).filter(|index| !window.find_all(format!("catalog-t{index}")).is_empty()).collect::<Vec<_>>());
    assert!(drawn(cx).contains(&0));
    tree.in_window(cx, |window, cx| window.scroll("catalog-t3", gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -40.)), cx));
    cx.run_until_parked();
    tree.in_window(cx, |window, _| window.refresh());
    let after = drawn(cx);
    assert!(!after.contains(&0), "the first row is still in view: {after:?}");
}

/// A drawer holding a view that fills it (a terminal, a details pane).
struct Filled {
    split: Split,
}

impl Render for Filled {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _};
        div().size_full().child(Drawer::new("dock", "Dock", &self.split).main(div().child("page")).child(div().id("filler").test_support().size_full()))
    }
}

#[gpui_kit::test]
fn what_fills_a_drawer_is_as_tall_as_the_drawer(cx: &mut TestAppContext) {
    let bench = open(cx, None, |_, cx| Filled { split: Split::new("bench.fill", cx) });
    let (body, filler) = bench.in_window(cx, |window, _| (window.find("dock-body").bounds(), window.find("filler").bounds()));
    assert!(body.size.height > gpui_kit::px(100.), "{body:?}");
    assert!((filler.size.height - body.size.height).abs() < gpui_kit::px(2.), "the filler is {filler:?} in a body of {body:?}");
}

/// A long tree with no scroll handle of the app's: the tree keeps its own.
struct BareCatalog;

impl Render for BareCatalog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = TreeState::new().rows(&catalog_items());
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(TreeView::new("catalog", rows, None)))
    }
}

#[gpui_kit::test]
fn a_long_tree_scrolls_with_the_wheel_without_a_handle_of_the_app_s(cx: &mut TestAppContext) {
    let tree = open(cx, None, |_, _| BareCatalog);
    let drawn = |cx: &mut TestAppContext| tree.in_window(cx, |window, _| (0..1000).filter(|index| !window.find_all(format!("catalog-t{index}")).is_empty()).collect::<Vec<_>>());
    assert!(drawn(cx).contains(&0));
    tree.in_window(cx, |window, cx| window.scroll("catalog-t3", gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -40.)), cx));
    cx.run_until_parked();
    tree.in_window(cx, |window, _| window.refresh());
    let after = drawn(cx);
    assert!(!after.contains(&0), "the first row is still in view: {after:?}");
}

struct Zones {
    zone: String,
}

impl Render for Zones {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut zones: Vec<String> = (0..28).map(|n| format!("Zone/{n:02}")).collect();
        zones.extend(["Asia/Tokyo".to_owned(), "Europe/Paris".to_owned()]);
        div().w(gpui_kit::px(400.)).child(select("zone", zones.into_iter().map(|zone| (zone.clone(), zone)), &self.zone, cx.listener(|this, zone: &String, _, cx| {
            this.zone = zone.clone();
            cx.notify();
        }))
        .searchable(true))
    }
}

#[gpui_kit::test]
fn a_long_list_of_options_is_narrowed_by_typing(cx: &mut TestAppContext) {
    let zones = open(cx, None, |_, _| Zones { zone: "Zone/00".into() });
    zones.click(cx, "zone");
    cx.simulate_input(zones.window, "tok");
    cx.run_until_parked();
    cx.simulate_keystrokes(zones.window, "enter");
    cx.run_until_parked();
    zones.view.read_with(cx, |zones, _| assert_eq!(zones.zone, "Asia/Tokyo"));
    // Chosen from outside, the list follows.
    zones.view.update(cx, |zones, cx| {
        zones.zone = "Europe/Paris".into();
        cx.notify();
    });
    cx.run_until_parked();
    // Opened again, the highlighted option is the new choice: Enter keeps it.
    zones.click(cx, "zone");
    cx.simulate_keystrokes(zones.window, "enter");
    cx.run_until_parked();
    zones.view.read_with(cx, |zones, _| assert_eq!(zones.zone, "Europe/Paris"));
}
