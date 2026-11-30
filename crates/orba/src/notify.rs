//! Telling the user something happened: a toast inside the app, a
//! notification from the operating system, or both.
//!
//! Use a toast for the result of something the user just did in the
//! window. Use a system notification for something that finished while
//! they were elsewhere, such as a long agent run or a sync: it appears in
//! the system's notification centre even when the app is in the
//! background, and clicking it brings the app forward.
//!
//! ```no_run
//! use orba::notify::{self, Notification};
//!
//! # fn example(window: &mut orba::kit::Window, cx: &mut orba::kit::App) {
//! notify::success("Saved.", window, cx);
//! notify::show(Notification::info("The export has finished.").title("Export").in_app_and_system(), window, cx);
//! # }
//! ```
//!
//! From code with no window to hand, such as a background task or a
//! plugin, use [`send`], which picks the app's active window.

use gpui_kit::component::WindowExt as _;
use std::collections::VecDeque;
use std::time::SystemTime;

use gpui_kit::{App, Global, SharedString, Window};

pub use gpui_kit::component::notification::{Notification, NotificationDelivery, NotificationType};

/// Shows a notification from this window. Build it with
/// [`Notification::info`] and friends; add `.system()` to post it to the
/// operating system instead of the window, or `.in_app_and_system()` for both.
pub fn show(notification: Notification, window: &mut Window, cx: &mut App) {
    window.push_notification(notification, cx);
}

/// What sort of news a notification was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Success,
    Warning,
    Error,
}

/// A notification that was shown, kept so it can be read after its toast
/// has gone.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: Option<SharedString>,
    pub message: SharedString,
    pub at: SystemTime,
}

/// How many past notifications are kept.
const HISTORY: usize = 200;

#[derive(Default)]
struct History(VecDeque<Notice>);

impl Global for History {}

fn record(kind: NoticeKind, title: Option<SharedString>, message: &SharedString, cx: &mut App) {
    let history = &mut cx.default_global::<History>().0;
    history.push_front(Notice { kind, title, message: message.clone(), at: SystemTime::now() });
    history.truncate(HISTORY);
}

/// The notifications shown with [`info`], [`success`], [`warning`],
/// [`error`] and [`system`], newest first, up to the last 200. Ones built
/// by hand and passed to [`show`] or [`send`] are not kept.
pub fn history(cx: &App) -> Vec<Notice> {
    cx.try_global::<History>().map(|history| history.0.iter().cloned().collect()).unwrap_or_default()
}

/// Forgets the notifications kept so far.
pub fn clear_history(cx: &mut App) {
    cx.default_global::<History>().0.clear();
}

/// A neutral toast.
pub fn info(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let message = message.into();
    record(NoticeKind::Info, None, &message, cx);
    show(Notification::info(message), window, cx);
}

/// A toast for something that worked.
pub fn success(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let message = message.into();
    record(NoticeKind::Success, None, &message, cx);
    show(Notification::success(message), window, cx);
}

/// A toast for something the user should look at.
pub fn warning(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let message = message.into();
    record(NoticeKind::Warning, None, &message, cx);
    show(Notification::warning(message), window, cx);
}

/// A toast for something that failed.
pub fn error(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let message = message.into();
    record(NoticeKind::Error, None, &message, cx);
    show(Notification::error(message), window, cx);
}

/// Posts to the operating system's notification centre, with a toast in
/// the window as well. For news that may arrive while the user is in
/// another app.
pub fn system(title: impl Into<SharedString>, message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let (title, message) = (title.into(), message.into());
    record(NoticeKind::Info, Some(title.clone()), &message, cx);
    show(Notification::info(message).title(title).in_app_and_system(), window, cx);
}

/// Shows a notification from wherever the app is: its active window, or
/// failing that any window it has. Returns `false` if the app has no
/// window to show it from.
pub fn send(notification: Notification, cx: &mut App) -> bool {
    let Some(window) = cx.active_window().or_else(|| cx.windows().into_iter().next()) else { return false };
    window.update(cx, |_, window, cx| show(notification, window, cx)).is_ok()
}

/// How many notifications this window is showing.
pub fn count(window: &mut Window, cx: &mut App) -> usize {
    window.notifications(cx).len()
}

/// Dismisses every notification this window is showing.
pub fn clear(window: &mut Window, cx: &mut App) {
    window.clear_notifications(cx);
}
