//! Read-only details: a property list whose values can be selected, and a secret among them.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, Styled as _, TestAppContext, Window, WindowOptions, div, point, px};
use orba::ui::{Hidden, PropertyList, ReadingOrder, SecretValue};

struct Details {
    focus: FocusHandle,
    order: ReadingOrder,
    revealed: bool,
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.restart();
        let view = cx.entity().downgrade();
        // Numbered in the order drawn: the rows above the secret first.
        let (name, namespace) = (self.order.text("web-1"), self.order.text("shop"));
        let secret = SecretValue::new("password", "password", "hunter2")
            .size("7 bytes")
            .revealed(self.revealed)
            .reading_order(&self.order)
            .on_toggle(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.revealed = !this.revealed;
                    cx.notify();
                });
            });
        div().id("details").track_focus(&self.focus).size_full().p_2().child(
            PropertyList::new("meta").title("Metadata").row("Name", name).row("Namespace", namespace).row("Password", secret),
        )
    }
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Details>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        orba::app::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|cx| Details { focus: cx.focus_handle(), order: ReadingOrder::new("details"), revealed: false })).unwrap()
    })
}

fn clipboard(cx: &mut TestAppContext) -> String {
    cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
}

#[test]
fn a_hidden_value_never_prints_itself() {
    let hidden = Hidden::from("hunter2");
    assert_eq!(format!("{hidden:?}"), "Hidden(••••)");
    assert_eq!(hidden.expose(), "hunter2");
}

#[gpui_kit::test]
fn a_secret_is_hidden_until_revealed_and_copies_either_way(cx: &mut TestAppContext) {
    let (window, details) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("password-copy", cx);
    })
    .unwrap();
    assert_eq!(clipboard(cx), "hunter2");
    assert!(!details.read_with(cx, |d, _| d.revealed));

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("password-reveal", cx);
    })
    .unwrap();
    assert!(details.read_with(cx, |d, _| d.revealed));

    // Revealed, its value is selected and copied with the rest, in order.
    let (from, to) = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find("meta").bounds();
            (point(list.origin.x + px(143.), list.origin.y + px(40.)), point(list.origin.x + px(300.), list.origin.y + list.size.height - px(8.)))
        })
        .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.render_frame(cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.render_frame(cx);
        window.pointer_up(to, MouseButton::Left, cx);
        window.render_frame(cx);
        window.press(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, cx);
    })
    .unwrap();
    let copied = clipboard(cx);
    assert!(copied.starts_with("web-1\nshop\nhunter2"), "copied {copied:?}");
}
