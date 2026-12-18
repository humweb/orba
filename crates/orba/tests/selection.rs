//! Text selected with the mouse is what Cmd-C copies, wherever the focus was.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::Arc;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render, Styled as _,
    TestAppContext, TestSupportExt as _, Window, WindowOptions, div, point, px,
};
use orba::data::{MemorySecrets, Settings};
use orba::models::{ActiveModel, AppSecrets, AppSettings};
use orba::shell::AppShell;
use orba::ui::input::{Input, InputState};
use orba::ui::ReadingOrder;

/// A page with a field, a list that copies its own row, and lines of text to select.
struct Readme {
    field: Entity<InputState>,
    list: FocusHandle,
    order: ReadingOrder,
}

impl Render for Readme {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.order.restart();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.field).id("field"))
            // Like a grid: it keeps the focus once clicked, and Cmd-C copies its chosen row.
            .child(
                div()
                    .id("list")
                    .test_support()
                    .track_focus(&self.list)
                    .h(px(30.))
                    .on_mouse_down(MouseButton::Left, {
                        let list = self.list.clone();
                        move |_, window, cx| window.focus(&list, cx)
                    })
                    .on_action(|_: &gpui_kit::base::input::Copy, _, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("the chosen row".into())))
                    .child("a list"),
            )
            .children(["first line", "second line", "third line"].into_iter().enumerate().map(|(i, line)| div().id(("line", i)).test_support().child(self.order.text(line))))
    }
}

fn readme(window: &mut Window, cx: &mut App) -> Readme {
    Readme { field: cx.new(|cx| InputState::new(window, cx).default_value("in the field")), list: cx.focus_handle(), order: ReadingOrder::new("readme") }
}

fn drag(cx: &mut TestAppContext, window: AnyWindowHandle, from: Point<Pixels>, to: Point<Pixels>) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.render_frame(cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.render_frame(cx);
        window.pointer_up(to, MouseButton::Left, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn copy(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    cx.update_window(window, |_, window, cx| window.press(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, cx)).unwrap();
    cx.run_until_parked();
    cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
}

/// From the start of the first line to the end of the second.
fn over_two_lines(cx: &mut TestAppContext, window: AnyWindowHandle) -> (Point<Pixels>, Point<Pixels>) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let (first, second) = (window.find(("line", 0usize)).bounds(), window.find(("line", 1usize)).bounds());
        (point(first.origin.x + px(1.), first.origin.y + first.size.height / 2.), point(second.origin.x + px(60.), second.origin.y + second.size.height / 2.))
    })
    .unwrap()
}

#[gpui_kit::test]
fn in_the_app_shell_cmd_c_copies_the_selected_text_even_with_a_field_focused(cx: &mut TestAppContext) {
    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(Settings::in_memory()));
        cx.set_global(AppSecrets(Arc::new(MemorySecrets::default())));
        cx.set_global(ActiveModel::default());
        cx.set_global(orba::Registry::default());
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| AppShell::new("Studio", window, cx).page("readme", "Readme", |window, cx| cx.new(|cx| readme(window, cx)).into())))
            .unwrap()
            .0
    });
    // The field has the focus and its text selected.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("field", cx);
        window.press(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }, cx);
    })
    .unwrap();
    assert_eq!(copy(cx, window), "in the field");
    let (from, to) = over_two_lines(cx, window);
    drag(cx, window, from, to);
    let copied = copy(cx, window);
    assert!(copied.starts_with("first line\nsecond"), "copied {copied:?}");

    // A list that copies its own row has the focus; the text selected after is still what's copied.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("list", cx);
    })
    .unwrap();
    assert_eq!(copy(cx, window), "the chosen row");
    let (from, to) = over_two_lines(cx, window);
    drag(cx, window, from, to);
    let copied = copy(cx, window);
    assert!(copied.starts_with("first line\nsecond"), "copied {copied:?}");
}

struct Scoped {
    focus: FocusHandle,
    readme: Readme,
}

impl Render for Scoped {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = (window, cx);
        self.readme.order.restart();
        // The content tracks a focus handle, which a press on it takes.
        div().id("scope").track_focus(&self.focus).size_full().child(
            div().flex().flex_col().gap_2().children(["first line", "second line"].into_iter().enumerate().map(|(i, line)| div().id(("line", i)).test_support().child(self.readme.order.text(line)))),
        )
    }
}

#[gpui_kit::test]
fn without_an_app_shell_content_that_tracks_a_focus_handle_copies_too(cx: &mut TestAppContext) {
    let window = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| Scoped { focus: cx.focus_handle(), readme: readme(window, cx) })).unwrap().0
    });
    // Nothing has the focus until the press: without the handle, Cmd-C would reach no one.
    let (from, to) = over_two_lines(cx, window);
    drag(cx, window, from, to);
    let copied = copy(cx, window);
    assert!(copied.starts_with("first line\nsecond"), "copied {copied:?}");
}
