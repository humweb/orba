//! IDE-like pieces: the tab menu, groups of tabs split right or down,
//! and tool windows docked at the window's edges.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, WindowOptions, div, px};
use orba::data::Settings;
use orba::icons::Lucide;
use orba::memory;
use orba::models::AppSettings;
use orba::ui::{EditorArea, GroupId, Side, TabCommand, TabLabel, Tabs, ToolWindow, ToolWindows};

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .unwrap()
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) {
    let id = id.into();
    in_window(cx, window, |window, cx| window.click(id, cx));
    cx.run_until_parked();
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    in_window(cx, window, |window, _| !window.find_all(id).is_empty())
}

#[test]
fn the_tab_menu_closes_what_it_says_and_leaves_pinned_tabs() {
    let tabs_of = |names: &[&'static str]| {
        let mut tabs: Tabs<&str> = Tabs::new();
        for name in names {
            tabs.open_at_end(name);
        }
        tabs
    };
    let none = |_: &&str| false;
    let any = |_: &&str| true;

    let mut tabs = tabs_of(&["a", "b", "c", "d", "e"]);
    assert_eq!(tabs.apply(&TabCommand::CloseLeft(2), any, none), ["a", "b"]);
    assert_eq!(tabs.keys(), ["c", "d", "e"]);
    assert_eq!(tabs.apply(&TabCommand::CloseRight(0), any, none), ["d", "e"]);

    // Pinned tabs come first and stay through Close others and Close all.
    let mut tabs = tabs_of(&["a", "b", "c", "d"]);
    tabs.apply(&TabCommand::Pin(2), any, none);
    assert_eq!(tabs.keys(), ["c", "a", "b", "d"]);
    assert!(tabs.is_pinned(0));
    assert_eq!(tabs.apply(&TabCommand::CloseOthers(2), any, none), ["a", "d"]);
    assert_eq!(tabs.keys(), ["c", "b"]);
    assert_eq!(tabs.apply(&TabCommand::CloseAll, any, none), ["b"]);
    assert_eq!(tabs.keys(), ["c"]);
    tabs.apply(&TabCommand::Unpin(0), any, none);
    assert!(!tabs.is_pinned(0));

    // Close unmodified leaves the tabs with unsaved changes; the view's
    // own rule can keep others.
    let mut tabs = tabs_of(&["saved", "edited", "locked"]);
    let closed = tabs.apply(&TabCommand::CloseUnmodified, |name| *name != "locked", |name| *name == "edited");
    assert_eq!(closed, ["saved"]);
    assert_eq!(tabs.keys(), ["edited", "locked"]);

    // A tab dragged to another place keeps showing if it was.
    let mut tabs = tabs_of(&["a", "b", "c"]);
    tabs.select(0);
    tabs.apply(&TabCommand::Moved { from_strip: "docs".into(), from: 0, to: 2 }, any, none);
    assert_eq!((tabs.keys(), tabs.active()), (&["b", "c", "a"][..], Some(&"a")));
    // An unpinned tab cannot be dragged in among the pinned ones.
    tabs.apply(&TabCommand::Pin(0), any, none);
    tabs.apply(&TabCommand::Moved { from_strip: "docs".into(), from: 2, to: 0 }, any, none);
    assert_eq!(tabs.keys()[0], "b");
}

struct Editor {
    area: EditorArea<String>,
    copied: Vec<String>,
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_command = cx.listener(|this, (group, command): &(GroupId, TabCommand), _, cx| {
            if let TabCommand::CopyPath(index) = command {
                let path = this.area.tabs(*group).and_then(|tabs| tabs.keys().get(*index).cloned()).unwrap_or_default();
                this.copied.push(path);
            }
            this.area.apply(*group, command, |_| true, |_| false);
            this.area.remember("editor.area", cx);
            cx.notify();
        });
        div().size_full().child(self.area.element(
            |name, pinned| TabLabel::new(name.clone()).pinned(pinned),
            |name, _, _| div().child(format!("Editing {name}")).into_any_element(),
            || div().child("Nothing open").into_any_element(),
            on_command,
            true,
            window,
            cx,
        ))
    }
}

fn open_editor(cx: &mut TestAppContext, settings: &Settings) -> (AnyWindowHandle, Entity<Editor>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|cx| Editor { area: EditorArea::recall("editor", "editor.area", cx), copied: Vec::new() })).unwrap();
        (window.into(), view)
    })
}

/// Right-clicks a tab and chooses an item of its menu by its name.
fn tab_menu(cx: &mut TestAppContext, window: AnyWindowHandle, tab: (&'static str, usize), item: &str) {
    in_window(cx, window, |window, cx| window.right_click(tab, cx));
    cx.run_until_parked();
    click(cx, window, gpui_kit::SharedString::from(format!("{}-menu-{item}", tab.0)));
}

#[gpui_kit::test]
fn tabs_split_right_and_down_move_between_groups_and_come_back(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, editor) = open_editor(first, &settings);
    editor.update(first, |editor, cx| {
        for name in ["main.rs", "lib.rs", "notes.md"] {
            editor.area.open(name.to_string());
        }
        cx.notify();
    });
    // Split right from the menu: lib.rs opens again in a group beside.
    editor.update(first, |editor, cx| {
        let group = editor.area.active_group();
        editor.area.apply(group, &TabCommand::Split { index: 1, down: false, moved: false }, |_| true, |_| false);
        cx.notify();
    });
    assert!(shown(first, window, ("editor-1", 0usize)));
    editor.read_with(first, |editor, _| {
        assert_eq!(editor.area.group_count(), 2);
        assert_eq!(editor.area.active(), Some(&"lib.rs".to_string()));
        assert_eq!(editor.area.tabs(GroupId(0)).unwrap().len(), 3);
    });
    // Split and move down: notes.md leaves the first group for a new one.
    editor.update(first, |editor, cx| {
        editor.area.apply(GroupId(0), &TabCommand::Split { index: 2, down: true, moved: true }, |_| true, |_| false);
        cx.notify();
    });
    editor.read_with(first, |editor, _| {
        assert_eq!(editor.area.group_count(), 3);
        assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["main.rs", "lib.rs"]);
    });
    // Dragging main.rs onto the second group's strip moves it there.
    in_window(first, window, |window, cx| window.drag_to(("editor-0", 0usize), ("editor-1", 0usize), cx));
    first.run_until_parked();
    editor.read_with(first, |editor, _| {
        assert_eq!(editor.area.tabs(GroupId(1)).unwrap().keys(), ["main.rs", "lib.rs"]);
        assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["lib.rs"]);
    });
    // Closing a group's last tab closes the group.
    click(first, window, ("editor-0-close", 0usize));
    editor.read_with(first, |editor, _| assert_eq!(editor.area.group_count(), 2));
    first.update(memory::flush);

    let (window, editor) = open_editor(second, &settings);
    editor.read_with(second, |editor, _| {
        assert_eq!(editor.area.group_count(), 2);
        assert_eq!(editor.area.tabs(GroupId(1)).unwrap().keys(), ["main.rs", "lib.rs"]);
    });
    assert!(shown(second, window, ("editor-2", 0usize)));
}

#[gpui_kit::test]
fn the_tab_menu_offers_every_command_and_copy_path_reaches_the_view(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, editor) = open_editor(cx, &settings);
    editor.update(cx, |editor, cx| {
        for name in ["a.rs", "b.rs", "c.rs"] {
            editor.area.open(name.to_string());
        }
        cx.notify();
    });
    tab_menu(cx, window, ("editor-0", 1), "copy_path");
    editor.read_with(cx, |editor, _| assert_eq!(editor.copied, ["b.rs"]));
    tab_menu(cx, window, ("editor-0", 1), "pin");
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["b.rs", "a.rs", "c.rs"]));
    tab_menu(cx, window, ("editor-0", 1), "close_right");
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["b.rs", "a.rs"]));
    tab_menu(cx, window, ("editor-0", 1), "split_right");
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.group_count(), 2));
    // The list at the end of the strip shows every tab.
    click(cx, window, "editor-0-all");
    click(cx, window, ("editor-0-all", 1usize));
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.active(), Some(&"a.rs".to_string())));
}

struct Panel(&'static str);

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _};
        div().id(self.0).test_support().child(self.0)
    }
}

fn open_ide(cx: &mut TestAppContext, settings: &Settings, built: std::rc::Rc<std::cell::Cell<usize>>) -> (AnyWindowHandle, Entity<ToolWindows>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        let (window, tools) = gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
            cx.new(|cx| {
                let counted = built.clone();
                ToolWindows::new("ide", cx)
                    .tool(ToolWindow::new("project", "Project", Lucide::FolderTree, Side::Left, |_, _| Panel("project-view")).open_at_first())
                    .tool(ToolWindow::new("terminal", "Terminal", Lucide::SquareTerminal, Side::Bottom, move |_, _| {
                        counted.set(counted.get() + 1);
                        Panel("terminal-view")
                    }))
                    .tool(ToolWindow::new("problems", "Problems", Lucide::TriangleAlert, Side::Bottom, |_, _| Panel("problems-view")))
                    .center(cx.new(|_| Panel("editor-view")))
            })
        })
        .unwrap();
        (window.into(), tools)
    })
}

#[gpui_kit::test]
fn tool_windows_open_hide_move_and_are_where_they_were_left(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let built = std::rc::Rc::new(std::cell::Cell::new(0));
    let (window, tools) = open_ide(first, &settings, built.clone());
    // The project opens the first time; the terminal is not built until opened.
    assert!(shown(first, window, "project-view") && shown(first, window, "editor-view"));
    assert!(!shown(first, window, "terminal-view"));
    assert_eq!(built.get(), 0);

    click(first, window, "ide-button-terminal-press");
    assert!(shown(first, window, "terminal-view"));
    // One tool window per side: Problems takes the bottom from the terminal.
    click(first, window, "ide-button-problems-press");
    assert!(shown(first, window, "problems-view") && !shown(first, window, "terminal-view"));
    // Its button again hides it; the terminal was built once and is kept.
    click(first, window, "ide-button-problems-press");
    assert!(!shown(first, window, "problems-view"));
    click(first, window, "ide-button-terminal-press");
    assert_eq!(built.get(), 1);

    // Dragging the terminal's button to the right strip docks it there.
    in_window(first, window, |window, cx| window.drag_to("ide-button-terminal", "ide-strip-right", cx));
    first.run_until_parked();
    tools.read_with(first, |tools, _| {
        assert_eq!(tools.side_of("terminal"), Some(Side::Right));
        assert!(tools.is_open("terminal"));
    });
    // The header's Hide button hides it.
    click(first, window, "ide-hide-project");
    assert!(!shown(first, window, "project-view"));
    tools.update(first, |tools, cx| tools.set_size(Side::Right, px(360.), cx));
    first.update(memory::flush);

    let (window, tools) = open_ide(second, &settings, built);
    tools.read_with(second, |tools, _| {
        assert_eq!(tools.side_of("terminal"), Some(Side::Right));
        assert!(tools.is_open("terminal") && !tools.is_open("project"));
        assert_eq!(tools.size(Side::Right), px(360.));
    });
    // The user hid the project; opening it at first does not undo that.
    assert!(!shown(second, window, "project-view") && shown(second, window, "terminal-view"));
    tools.update(second, |tools, cx| tools.hide_all(cx));
    assert!(!shown(second, window, "terminal-view"));
}
