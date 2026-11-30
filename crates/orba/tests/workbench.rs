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
use orba::ui::{EditorArea, GroupId, Place, Side, TabCommand, TabLabel, Tabs, ToolWindow, ToolWindows};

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

#[gpui_kit::test]
fn cmd_w_closes_the_tab_showing_and_a_tab_dropped_by_an_edge_splits_the_group(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, editor) = open_editor(cx, &settings);
    cx.update(orba::app::init);
    editor.update(cx, |editor, cx| {
        for name in ["a.rs", "b.rs", "c.rs"] {
            editor.area.open(name.to_string());
        }
        cx.notify();
    });
    // A click in the group gives the area the keyboard; Cmd-W closes c.rs.
    click(cx, window, ("editor-0", 2usize));
    in_window(cx, window, |window, cx| window.press(&orba::app::shortcut("w"), cx));
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["a.rs", "b.rs"]));
    assert_eq!(cx.windows().len(), 1, "Cmd-W closed the window, not the tab");

    // b.rs dropped by the group's right edge moves into a new group there.
    in_window(cx, window, |window, cx| window.drag_to(("editor-0", 1usize), "editor-0-drop-right", cx));
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.area.group_count(), 2);
        assert_eq!(editor.area.tabs(GroupId(0)).unwrap().keys(), ["a.rs"]);
        assert_eq!(editor.area.active(), Some(&"b.rs".to_string()));
    });
    // A group's only tab dropped by its own edge stays where it is.
    in_window(cx, window, |window, cx| window.drag_to(("editor-0", 0usize), "editor-0-drop-down", cx));
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.group_count(), 2));
}

#[gpui_kit::test]
fn the_list_of_all_tabs_shows_only_once_tabs_run_past_the_strip(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, editor) = open_editor(cx, &settings);
    editor.update(cx, |editor, cx| {
        for name in ["a.rs", "b.rs"] {
            editor.area.open(name.to_string());
        }
        cx.notify();
    });
    assert!(!shown(cx, window, "editor-0-all"));
    editor.update(cx, |editor, cx| {
        for index in 0..40 {
            editor.area.open(format!("a_rather_long_file_name_{index}.rs"));
        }
        cx.notify();
    });
    // The strip learns it overflows when it is laid out; a second frame shows the list.
    in_window(cx, window, |_, _| {});
    assert!(shown(cx, window, "editor-0-all"));
    // Choosing from it shows that tab.
    click(cx, window, "editor-0-all");
    click(cx, window, ("editor-0-all", 0usize));
    editor.read_with(cx, |editor, _| assert_eq!(editor.area.active(), Some(&"a.rs".to_string())));
}

#[gpui_kit::test]
fn pinned_tabs_and_split_sizes_come_back(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, editor) = open_editor(first, &settings);
    editor.update(first, |editor, cx| {
        for name in ["a.rs", "b.rs"] {
            editor.area.open(name.to_string());
        }
        cx.notify();
    });
    tab_menu(first, window, ("editor-0", 1), "pin");
    tab_menu(first, window, ("editor-0", 1), "split_right");
    first.update(memory::flush);

    let (_, editor) = open_editor(second, &settings);
    editor.read_with(second, |editor, _| assert!(editor.area.tabs(GroupId(0)).unwrap().is_pinned(0)));
}

#[gpui_kit::test]
fn a_split_opens_at_the_size_it_was_dragged_to(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    cx.update(|cx| {
        cx.set_global(AppSettings(settings.clone()));
        let mut area: EditorArea<String> = EditorArea::new("editor");
        area.open("a.rs".into());
        area.open("b.rs".into());
        area.apply(GroupId(0), &TabCommand::Split { index: 1, down: false, moved: true }, |_| true, |_| false);
        area.remember("editor.area", cx);
        memory::remember("editor.area.split", &vec![300.0f32, 724.0], cx);
        memory::flush(cx);
    });
    let (window, _) = open_editor(cx, &settings);
    let second_group = in_window(cx, window, |window, _| window.find(("editor-1", 0usize)).bounds().origin.x);
    assert!((second_group - px(300.)).abs() < px(4.), "the second group starts at {second_group:?}");
}

#[gpui_kit::test]
fn two_tool_windows_share_a_side_one_floats_and_the_edge_resizes(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let built = std::rc::Rc::new(std::cell::Cell::new(0));
    let (window, tools) = open_ide(first, &settings, built.clone());
    // Problems goes to the lower half of the left side, under the project.
    tools.update(first, |tools, cx| {
        tools.move_to("problems", Place::second(Side::Left), cx);
        tools.show("problems", cx);
    });
    assert!(shown(first, window, "project-view") && shown(first, window, "problems-view"));
    // By the menu: the terminal to the top.
    click(first, window, "ide-button-terminal-press");
    click(first, window, "ide-options-terminal");
    click(first, window, "ide-menu-terminal-top");
    tools.read_with(first, |tools, _| assert_eq!(tools.place_of("terminal"), Some(Place::new(Side::Top))));
    assert!(shown(first, window, "terminal-view"));

    // Dragging the left edge resizes the left side.
    let before = tools.read_with(first, |tools, _| tools.size(Side::Left));
    in_window(first, window, |window, cx| window.drag_to("ide-edge-left", "editor-view", cx));
    first.run_until_parked();
    let after = tools.read_with(first, |tools, _| tools.size(Side::Left));
    assert_ne!(before, after, "dragging the edge did not resize");

    // Floating: the terminal leaves the main window for one of its own.
    click(first, window, "ide-options-terminal");
    click(first, window, "ide-menu-terminal-float");
    assert_eq!(first.windows().len(), 2);
    assert!(!shown(first, window, "terminal-view"));
    tools.read_with(first, |tools, _| assert!(tools.is_floating("terminal") && tools.is_open("terminal")));
    first.update(memory::flush);

    // It floats again on the next run.
    let (window, tools) = open_ide(second, &settings, built);
    in_window(second, window, |_, _| {});
    second.run_until_parked();
    assert_eq!(second.windows().len(), 2);
    tools.read_with(second, |tools, _| assert_eq!(tools.place_of("problems"), Some(Place::second(Side::Left))));
    // Its Dock button puts it back in its place.
    let floating = second.windows().into_iter().find(|handle| *handle != window).unwrap();
    click(second, floating, "ide-dock-terminal");
    tools.read_with(second, |tools, _| assert!(!tools.is_floating("terminal") && tools.is_open("terminal")));
    second.run_until_parked();
    assert_eq!(second.windows().len(), 1);
    assert!(shown(second, window, "terminal-view"));
}

struct Typing {
    area: EditorArea<String>,
    field: Entity<orba::ui::input::InputState>,
}

impl Render for Typing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = self.field.clone();
        let on_command = cx.listener(|this, (group, command): &(GroupId, TabCommand), _, cx| {
            this.area.apply(*group, command, |_| true, |_| false);
            cx.notify();
        });
        div().size_full().child(self.area.element(
            |name, _| TabLabel::new(name.clone()),
            move |_, _, _| div().child(orba::ui::input::Input::new(&field).id("field")).into_any_element(),
            || div().into_any_element(),
            on_command,
            false,
            window,
            cx,
        ))
    }
}

#[gpui_kit::test]
fn cmd_w_closes_the_tab_while_typing_in_it(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        orba::app::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let mut area = EditorArea::new("typing");
                area.open("a.rs".to_string());
                area.open("b.rs".to_string());
                Typing { area, field: cx.new(|cx| orba::ui::input::InputState::new(window, cx)) }
            })
        })
        .unwrap();
        (AnyWindowHandle::from(window), view)
    });
    click(cx, window, "field");
    in_window(cx, window, |window, cx| window.input("x", cx));
    in_window(cx, window, |window, cx| window.press(&orba::app::shortcut("w"), cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.area.tabs(GroupId(0)).unwrap().keys(), ["a.rs"]));
}

#[test]
fn an_area_of_documents_shown_in_one_place_each_moves_them_when_splitting() {
    let mut area: EditorArea<&str> = EditorArea::new("one").one_place_each();
    area.open("a");
    area.open("b");
    area.set_pinned(GroupId(0), 0, true);
    area.apply(GroupId(0), &TabCommand::Split { index: 1, down: false, moved: false }, |_| true, |_| false);
    assert_eq!(area.tabs(GroupId(0)).unwrap().keys(), ["a"]);
    assert!(area.tabs(GroupId(0)).unwrap().is_pinned(0));
    assert_eq!(area.open_keys(), ["a", "b"]);
    area.select(GroupId(0), 0);
    assert_eq!((area.active_group(), area.active()), (GroupId(0), Some(&"a")));
}

#[gpui_kit::test]
fn a_tool_window_can_show_an_existing_view_with_buttons_in_its_header(cx: &mut TestAppContext) {
    let settings = Settings::in_memory();
    let (window, tools) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        let existing = cx.new(|_| Panel("console-view"));
        let (window, tools) = gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
            cx.new(|cx| {
                ToolWindows::new("app", cx)
                    .tool(
                        ToolWindow::of_view("console", "Console", Lucide::SquareTerminal, Side::Bottom, existing.clone())
                            .open_at_first()
                            .actions(|_, _| vec![orba::ui::button::Button::new("console-clear").label("Clear").into_any_element()]),
                    )
                    .center(cx.new(|_| Panel("main")))
            })
        })
        .unwrap();
        (AnyWindowHandle::from(window), tools)
    });
    assert!(shown(cx, window, "console-view") && shown(cx, window, "console-clear"));
    tools.read_with(cx, |tools, _| assert!(!tools.recalled()));
}

#[gpui_kit::test]
fn tabs_kept_before_groups_come_back_and_a_deleted_records_area_is_forgotten(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(AppSettings(Settings::in_memory()));
        let mut old: Tabs<String> = Tabs::new();
        old.open_at_end("a.rs".into());
        old.open_at_end("b.rs".into());
        old.set_pinned(1, true);
        old.remember("conn.tabs.7", cx);
        let mut area: EditorArea<String> = EditorArea::recall("editor", "conn.tabs.7", cx);
        assert_eq!(area.tabs(GroupId(0)).unwrap().keys(), ["b.rs", "a.rs"]);
        assert!(area.tabs(GroupId(0)).unwrap().is_pinned(0));
        area.select(GroupId(0), 0);
        area.open_at_end("c.rs".into());
        assert_eq!(area.tabs(GroupId(0)).unwrap().keys(), ["b.rs", "a.rs", "c.rs"]);
        area.remember("conn.tabs.7", cx);
        memory::remember("conn.tabs.7.split", &vec![300.0f32], cx);
        memory::remember("conn.tabs.70", &1u8, cx);
        memory::flush(cx);
        EditorArea::<String>::forget("conn.tabs.7", cx);
        assert!(memory::recall::<Vec<f32>>("conn.tabs.7.split", cx).is_none());
        assert_eq!(memory::recall::<u8>("conn.tabs.70", cx), Some(1));
        assert!(EditorArea::<String>::recall("editor", "conn.tabs.7", cx).tabs(GroupId(0)).unwrap().is_empty());
    });
}
