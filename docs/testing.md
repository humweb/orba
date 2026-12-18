# Testing

Logic that does not touch the screen is tested as in any Rust project, and most tests should be of that kind. Views are tested by opening a real window that is never shown, and clicking, typing and reading it.

## Setting up

`orba new` puts this in `Cargo.toml` already:

```toml
[dev-dependencies]
gpui-kit = { version = "0.11.0", features = ["test-support"] }
```

The version must be the one Orba uses; it is in the project's `Cargo.lock` under `gpui-kit`.

A test file in `tests/` can only reach what the app's library exports. Keep views and stores in `src/lib.rs` (or modules it declares as `pub mod`), and have `src/main.rs` only call them.

## A whole test file

This file is compiled and run with Orba's own tests. Copy its shape.

```rust,ignore
// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use orba::grid::{CellKind, DataGrid, GridColumn, RowChange};
// Name what is used. A glob import of `orba::kit` in a test file brings
// in a `test` that clashes with `#[test]`, and nothing compiles.
use orba::kit::{AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, StatefulInteractiveElement as _, ParentElement as _, Render, Window, div};
use orba::ui::StyledExt as _;
use orba::ui::button::Button;
use orba::ui::input::{Input, InputEvent, InputState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Subscription, TestAppContext, TestSupportExt as _, WindowOptions};

/// A view to test: a search box, a count, and a button.
struct Counter {
    count: usize,
    search: Entity<InputState>,
    searched: String,
    _subscription: Subscription,
}

impl Counter {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.searched = search.read(cx).value().to_string();
                cx.notify();
            }
        });
        Self { count: 0, search, searched: String::new(), _subscription: subscription }
    }
}

impl Render for Counter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.count.to_string();
        div()
            .v_flex()
            .child(Input::new(&self.search).id("search"))
            // A div of your own is found by its id once it opts in, and
            // read back through its label.
            .child(div().id("total").test_support().aria_label(total.clone()).child(total))
            .child(Button::new("more").label("More").on_click(cx.listener(|this, _, _, cx| {
                this.count += 1;
                cx.notify();
            })))
    }
}

/// Opens a window that is never shown, with `build` making its view.
fn open<V: Render>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        // What `Orba::run` does for an app, a test does for itself.
        gpui_kit::init(cx);
        orba::app::init(cx);
        orba::grid::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| build(window, cx))).unwrap();
        (window, view)
    })
}

/// Draws a frame, so there is something to find, then acts on the window.
fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    let result = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            act(window, cx)
        })
        .unwrap();
    // Let whatever that started finish before anything is checked.
    cx.run_until_parked();
    result
}

#[gpui_kit::test]
fn clicking_and_typing_change_the_view(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Counter::new);

    in_window(cx, window, |window, cx| window.click("more", cx));
    in_window(cx, window, |window, cx| window.click("more", cx));
    assert_eq!(view.read_with(cx, |counter, _| counter.count), 2);
    // What is on screen, not only what the view holds.
    assert_eq!(in_window(cx, window, |window, _| window.find("total").label().map(str::to_owned)), Some("2".to_owned()));

    // Click a field to put the keyboard in it, then type.
    in_window(cx, window, |window, cx| {
        window.click("search", cx);
        window.input("kettle", cx);
    });
    assert_eq!(view.read_with(cx, |counter, _| counter.searched.clone()), "kettle");
    assert_eq!(in_window(cx, window, |window, _| window.find("search").value().map(str::to_owned)), Some("kettle".to_owned()));
}

#[gpui_kit::test]
fn a_grid_is_searched_and_edited(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, DataGrid::new);
    grid.update(cx, |grid, cx| {
        grid.set_data(
            vec![GridColumn::new("name", "Name"), GridColumn::new("qty", "Qty").kind(CellKind::Integer)],
            vec![vec!["Kettle".into(), 3.into()], vec!["Lamp".into(), 12.into()]],
            cx,
        );
        grid.set_editable(true, cx);
        grid.track_changes(true, cx);
    });

    // Rows are counted and read without looking at the screen.
    grid.update(cx, |grid, cx| grid.set_filter("lamp", cx));
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_count(cx), grid.shown_rows(cx))), (2, 1, vec![1]));
    grid.update(cx, |grid, cx| grid.set_filter("", cx));

    // Edit a cell as the user would: open its editor, replace what is
    // there, confirm. Without selecting all first, typing adds to it.
    // `shortcut("a")` is Cmd-A on macOS and Ctrl-A elsewhere.
    in_window(cx, window, |window, cx| grid.update(cx, |grid, cx| grid.edit_cell(0, 1, window, cx)));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("40", cx);
        window.press("enter", cx);
    });
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(0, cx).unwrap()[1].text().to_string()), "40");
    let changes = grid.read_with(cx, |grid, cx| grid.changes(cx));
    assert!(matches!(&changes[..], [RowChange::Update { row: 0, cells, .. }] if cells.len() == 1 && cells[0].0 == 1), "{changes:?}");

    // Rows added from code are changes too, and undo takes them back.
    let added = grid.update(cx, |grid, cx| grid.add_row(vec!["Desk".into(), 1.into()], cx));
    assert_eq!(added, Some(2));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.changes(cx).len()), 2);
    assert!(grid.update(cx, |grid, cx| grid.undo(cx)));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 2);
}
```

In an app, the view under test comes from the app's library (`use my_app::pages::Inventory;`) and is opened the same way: `open(cx, Inventory::new)`.

## What a test can do

Inside `in_window`:

| To | Call |
|---|---|
| Click, double-click, right-click | `window.click(id, cx)`, `window.double_click(id, cx)`, `window.right_click(id, cx)` |
| Put the keyboard in a field | click it: `window.click("search", cx)` (the id given to `Input::new(..).id("search")`) |
| Type into the focused field | `window.input("text", cx)` |
| Press a key | `window.press("enter", cx)`, `window.press("escape", cx)` |
| Press a shortcut | `window.press(&orba::app::shortcut("a"), cx)`: Cmd-A on macOS, Ctrl-A elsewhere. A literal `"cmd-a"` only works on macOS |
| Find an element | `window.find(id)`, `window.try_find(id)`, `window.find_all(id)` |
| Read it | `.label()`, `.value()`, `.bounds()`, `.visible()` |
| Find by what it says | `window.find_by_label("Save")` (import `gpui_kit::test::TestQueryExt as _`) |

An id is what the view gave the element: `"save"`, or `("row", 3usize)` for a numbered one. Kit components (`Button`, `Input`, `Checkbox`) are found by their ids. A `div` of your own needs `.id(..).test_support()`, and `.aria_label(text)` to be read back with `.label()`.

Outside the window, read the view: `view.read_with(cx, |view, cx| ...)`, and change it: `view.update(cx, |view, cx| ...)`.

For a grid: `row_count(cx)`, `shown_count(cx)`, `shown_rows(cx)`, `row(n, cx)`, `selected(cx)`, `changes(cx)`, `is_editing(cx)`. To edit a cell as the user would, call `edit_cell(row, column, window, cx)`, then press select-all (`orba::app::shortcut("a")`), type, and press `enter`, as the sample does. `set_cell` changes what is shown without recording a change, so it does not test editing.

## What a test can do with the shared pieces

- `segmented("unit", ..)` gives each option the id `("unit", index)`: `window.click(("unit", 1usize), cx)`.
- `select("zone", ..)` must be opened first: `window.click("zone", cx)`, then `window.click(("zone", 2usize), cx)`.
- A `Notice` is found by its id; its title and message are its label. Its close button is the id with `-dismiss` after it: `window.click("offline-dismiss", cx)`.
- A confirmation's buttons are `"ok"` and `"cancel"`, and it works in a bare test window.
- A `TabStrip` with id `docs`: the tab at a place is `("docs", index)`, its close button `("docs-close", index)`.
- A `TabStrip` given `on_command`: its menu items are the strip's id with `-menu-` and the item: `"docs-menu-close_right"`, `-close_others`, `-close_all`, `-close_unmodified`, `-close_left`, `-copy_path`, `-split_right`, `-split_move_right`, `-split_down`, `-split_move_down`, `-pin`, `-unpin`. Right-click the tab first: `window.right_click(("docs", 1usize), cx)`. The list of all tabs is `"docs-all"`, its items `("docs-all", index)`. Drag a tab with `window.drag_to(("docs", 0usize), ("other", 2usize), cx)`.
- An `EditorArea` made with the id `editor`: group 1's strip is `"editor-1"`.
- `ToolWindows` made with the key `ide`: a tool window's button is `"ide-button-<id>-press"` (click) inside `"ide-button-<id>"` (drag); its header `"ide-panel-<id>"`, Hide button `"ide-hide-<id>"`, menu `"ide-options-<id>"` with items `"ide-menu-<id>-<place>"` (`left`, `left2`, `right`, `right2`, `bottom`, `bottom2`, `top`, `top2`), `-float`, `-dock` and `-hide`; the parts of the strips `"ide-strip-<place>"`; a side's edge `"ide-edge-<side>"`; a floating window's Dock button `"ide-dock-<id>"`. A floating window is another window: find it in `cx.windows()`.
- An `EditorArea`: a group's right and bottom edges, where a tab is dropped to split, are `"editor-0-drop-right"` and `"editor-0-drop-down"`. Cmd-W needs `orba::app::init(cx)` in the test and a click in the area first.
- A `TreeView` with id `files`: the row of the item whose id is `src` is `"files-src"` (the tree's id, a hyphen, the item's id), and its chevron is `"files-src-toggle"`. Only rows in view are built, so a row far down a long tree is found after scrolling to it (`TreeView::track_scroll` and `scroll_to_item`).
- A `Pairs` editor: `("orba-pairs-key", row)`, `("orba-pairs-value", row)`, `("orba-pairs-on", row)`, `("orba-pairs-secret", row)`, `("orba-pairs-remove", row)`.
- A `select`'s trailing items: `("<id>-item", index)`. A `Drawer`'s close button: its id with `-close`; its body: its id with `-body`. A drawer slides open and closed: move the clock on before looking in it or after closing it, `cx.executor().advance_clock(orba::ui::DRAWER_SLIDE * 2)`.
- A `SecretValue` made with the id `password`: `"password-reveal"` and `"password-copy"`. A `PropertyList` is found by its id.
- A `SidebarItem` by the id it was given; its button shows only under the pointer, so move the pointer over the row (`window.pointer_move(row.center(), None, cx)`) and draw before clicking it.
- A `LogView`'s Copy button is `"orba-logs-copy"`, its Save button (once named) `"orba-logs-save"`.
- A terminal that has ended (and is restartable): `"orba-terminal-ended"` (its label says so) and `"orba-terminal-restart"`.
- To select text, press on it, move, and let go with `window.pointer_down`, `pointer_move` and `pointer_up` (`TestEventExt`), drawing between; then press Cmd-C and read `cx.read_from_clipboard()`.
- To press a command's shortcut, set the registry and call `orba::app::bind_commands(cx)` first.
- `Loading`'s Cancel button is `"orba-loading-cancel"`.
- Code behind a `Debounce`, and anything else that waits on a timer, runs once the clock is moved: `cx.executor().advance_clock(Duration::from_millis(300)); cx.run_until_parked();`
- To check the app's own settings page, open `orba::settings::SettingsPage` in a test window with the app's plugin registered (`let mut registry = Registry::default(); MyPlugin.register(&mut registry); cx.set_global(registry);`), go to the page with `page.update(cx, |page, cx| page.open("name", cx))`, and click its controls. A switch in a row has the id `"check"`.

## Something kept for the next launch

Take two app contexts in one test and give both the same settings store. What the first remembers is written a moment after the last change, so write it with `orba::memory::flush` before starting the second:

```rust,ignore
#[gpui_kit::test]
fn open_tabs_come_back(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    first.update(|cx| cx.set_global(AppSettings(settings.clone())));
    // ... open the view in `first`, open some tabs ...
    first.update(orba::memory::flush);

    second.update(|cx| cx.set_global(AppSettings(settings.clone())));
    // ... open the view in `second` and check the tabs are there ...
}
```

## Things that go wrong

- **`recursion limit reached while expanding #[test]`.** The file glob-imports `orba::kit::*` (or `gpui_kit::*`). Name the items instead, as the sample does.
- **A test passes or fails at random.** Something was still running. `cx.run_until_parked()` after acting covers work started with `cx.spawn` and `cx.background_executor()`. Work on real threads (the assistant's agent loop, `orba::db`, anything on Tokio) is not covered: call `cx.executor().allow_parking()` at the start of the test and poll the view until it shows the result, with a deadline.
- **"missing ElementId".** The frame was not drawn (`window.render_frame(cx)`), or the element has no id, or it is a `div` without `.test_support()`.
- **Typing adds to what was in the field.** Select all first: `window.press(&orba::app::shortcut("a"), cx)`.
- **A test passes on macOS and fails on Windows or Linux.** It presses `"cmd-..."`. Use `orba::app::shortcut(...)`.
- **Keys do nothing.** Bindings are registered by `orba::app::init(cx)` and `orba::grid::init(cx)`, which `Orba::run` calls and a test must call itself.
- **Globals are missing.** A test of something that reads settings or uses the assistant sets what `Orba::run` would: `cx.set_global(orba::models::AppSettings(Settings::in_memory()))`, `AppSecrets(Arc::new(MemorySecrets::default()))`, `ActiveModel::default()`, `orba::Registry::default()`.
- **Notifications** (`orba::notify::*`) are safe to call in a test window that has no `AppShell`.

Never call a real model, a real network service or the user's real data from a test. Use `orba::ai::MockModel::default()` (it needs no network, and calls a tool when the prompt names one), `Settings::in_memory()`, `ChatStore::in_memory()`, `Database::open_in_memory()` (with `sqlite`), `orba::data::MemorySecrets`, and a temporary folder.

Make each test prove something: break the behaviour once and see the test fail.
