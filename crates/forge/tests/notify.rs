//! Notifications, in a headless window.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use forge::notify::{self, Notification};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, IntoElement, Render, TestAppContext, Window, WindowOptions, div};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Blank)).unwrap().0
    })
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx)).unwrap()
}

/// Toasts animate out, so a cleared one is gone a moment later.
fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn toasts_stack_up_in_the_window_and_can_be_cleared(cx: &mut TestAppContext) {
    let window = open(cx);
    assert_eq!(in_window(cx, window, notify::count), 0);

    in_window(cx, window, |window, cx| {
        notify::success("Saved.", window, cx);
        notify::error("Could not reach the server.", window, cx);
        notify::show(Notification::warning("Disk is nearly full.").title("Storage"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(in_window(cx, window, notify::count), 3);

    in_window(cx, window, notify::clear);
    settle(cx);
    assert_eq!(in_window(cx, window, notify::count), 0);
}

#[gpui_kit::test]
fn code_with_no_window_to_hand_can_still_notify(cx: &mut TestAppContext) {
    // With no window at all there is nowhere to show it, and that is reported.
    cx.update(|cx| {
        gpui_kit::init(cx);
        assert!(!notify::send(Notification::info("Nobody will see this."), cx));
    });

    let window = open(cx);
    assert!(cx.update(|cx| notify::send(Notification::info("The export has finished."), cx)));
    cx.run_until_parked();
    assert_eq!(in_window(cx, window, notify::count), 1);
}

#[gpui_kit::test]
fn a_system_notification_is_posted_to_the_operating_system(cx: &mut TestAppContext) {
    let window = open(cx);
    in_window(cx, window, |window, cx| notify::system("Sync", "Three notes were updated.", window, cx));
    cx.run_until_parked();
    // It also shows in the window, for when the app is in front.
    assert_eq!(in_window(cx, window, notify::count), 1);

    // A system-only notification shows no toast.
    in_window(cx, window, notify::clear);
    settle(cx);
    in_window(cx, window, |window, cx| notify::show(Notification::info("Background job done.").system(), window, cx));
    cx.run_until_parked();
    assert_eq!(in_window(cx, window, notify::count), 0);
}

#[gpui_kit::test]
fn past_notifications_can_be_read_after_their_toasts_have_gone(cx: &mut TestAppContext) {
    use forge::notify::NoticeKind;
    let window = open(cx);
    in_window(cx, window, |window, cx| {
        notify::success("Saved.", window, cx);
        notify::system("Sync", "Three notes were updated.", window, cx);
        notify::error("Could not reach the server.", window, cx);
        notify::clear(window, cx);
    });
    settle(cx);
    assert_eq!(in_window(cx, window, notify::count), 0);

    let history = cx.update(|cx| notify::history(cx));
    // Newest first, with what each was.
    let seen: Vec<(NoticeKind, Option<&str>, &str)> = history.iter().map(|notice| (notice.kind, notice.title.as_deref(), notice.message.as_ref())).collect();
    assert_eq!(
        seen,
        [
            (NoticeKind::Error, None, "Could not reach the server."),
            (NoticeKind::Info, Some("Sync"), "Three notes were updated."),
            (NoticeKind::Success, None, "Saved."),
        ]
    );

    // Only so many are kept.
    in_window(cx, window, |window, cx| {
        for n in 0..250 {
            notify::info(format!("event {n}"), window, cx);
        }
    });
    let history = cx.update(|cx| notify::history(cx));
    assert_eq!(history.len(), 200);
    assert_eq!(history[0].message.as_ref(), "event 249");
    cx.update(notify::clear_history);
    assert!(cx.update(|cx| notify::history(cx)).is_empty());
}
