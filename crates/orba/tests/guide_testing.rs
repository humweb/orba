//! The window tests shown in `docs/testing.md`, here as real tests so the
//! guide's sample is compiled and run. The last test checks the guide
//! still shows this file.

// [guide:begin]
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
// [guide:end]

#[test]
fn the_testing_guide_shows_these_tests() {
    // Line endings differ between checkouts; the words are what matter.
    let this = include_str!("guide_testing.rs").replace("\r\n", "\n");
    let sample = this.split("// [guide:begin]\n").nth(1).unwrap().split("// [guide:end]").next().unwrap();
    let guide = include_str!("../../../docs/testing.md").replace("\r\n", "\n");
    assert!(guide.contains(sample.trim()), "docs/testing.md no longer shows the tests in crates/orba/tests/guide_testing.rs; copy them in again");
}
