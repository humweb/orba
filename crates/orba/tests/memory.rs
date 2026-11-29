//! What an app remembers between runs, and work done off the UI thread.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, TestAppContext, Window, WindowOptions, div, px};
use orba::data::Settings;
use orba::memory::{self, Split};
use orba::models::AppSettings;
use orba::shell::AppShell;
use orba::task::{Debounce, Finished, Loader};
use orba::ui::{h_resizable, resizable_panel};

fn start(cx: &mut TestAppContext, settings: &Settings) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
    });
}

#[gpui_kit::test]
fn what_is_remembered_is_there_at_once_and_on_the_next_run(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    start(first, &settings);
    first.update(|cx| {
        assert_eq!(memory::recall::<Vec<String>>("workspace.open", cx), None);
        memory::remember("workspace.open", &vec!["a".to_string(), "b".to_string()], cx);
        // Recalled straight away, before anything reaches the disk.
        assert_eq!(memory::recall::<Vec<String>>("workspace.open", cx), Some(vec!["a".into(), "b".into()]));
    });
    assert_eq!(settings.keys("memory.").unwrap(), Vec::<String>::new());
    // A moment after the last change it is written, once.
    first.executor().advance_clock(Duration::from_secs(1));
    first.run_until_parked();
    assert_eq!(settings.keys("memory.").unwrap(), ["memory.workspace.open"]);

    // The next run of the app, over the same store.
    start(second, &settings);
    second.update(|cx| {
        assert_eq!(memory::recall::<Vec<String>>("workspace.open", cx), Some(vec!["a".into(), "b".into()]));
        // A value kept in another shape by an older version reads as nothing.
        assert_eq!(memory::recall::<u32>("workspace.open", cx), None);
        memory::forget("workspace.open", cx);
        assert_eq!(memory::recall::<Vec<String>>("workspace.open", cx), None);
    });
    assert_eq!(settings.keys("memory.").unwrap(), Vec::<String>::new());
}

#[gpui_kit::test]
fn an_app_with_no_store_remembers_for_the_session(cx: &mut TestAppContext) {
    cx.update(|cx| {
        memory::remember("panel.width", &240.0f32, cx);
        memory::flush(cx);
        assert_eq!(memory::recall::<f32>("panel.width", cx), Some(240.0));
    });
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn open_shell(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppShell>) {
    cx.update(|cx| {
        let page = |_: &mut Window, cx: &mut App| cx.new(|_| Blank).into();
        let (window, shell) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| AppShell::new("Studio", window, cx).page("inbox", "Inbox", page).page("notes", "Notes", page).with_settings())
        })
        .unwrap();
        (window.into(), shell)
    })
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn active(cx: &mut TestAppContext, window: AnyWindowHandle, shell: &Entity<AppShell>) -> String {
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    shell.read_with(cx, |shell, _| shell.active_page().unwrap().to_string())
}

#[gpui_kit::test]
fn the_shell_opens_on_the_page_it_was_left_on_but_never_on_settings(first: &mut TestAppContext, second: &mut TestAppContext, third: &mut TestAppContext) {
    let settings = Settings::in_memory();
    start(first, &settings);
    let (window, shell) = open_shell(first);
    assert_eq!(active(first, window, &shell), "inbox");
    click(first, window, "orba-nav-notes");
    click(first, window, "orba-shell-collapse");
    first.update(memory::flush);

    start(second, &settings);
    let (window, shell) = open_shell(second);
    assert_eq!(active(second, window, &shell), "notes");
    // The sidebar is as it was left: hidden, so its button now shows it.
    let button = second.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("orba-shell-collapse").label().unwrap_or_default().to_owned()
    });
    assert_eq!(button.unwrap(), "Show the sidebar");
    // Leaving the app on Settings does not make it open there.
    click(second, window, "orba-nav-settings");
    assert_eq!(active(second, window, &shell), "settings");
    second.update(memory::flush);

    start(third, &settings);
    let (window, shell) = open_shell(third);
    assert_eq!(active(third, window, &shell), "notes");
}

struct Panes {
    split: Split,
}

impl Render for Panes {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_resizable("panes")
            .with_state(self.split.state())
            .child(resizable_panel().size(self.split.size(0, px(260.))).child("Folders"))
            .child(resizable_panel().child("Messages"))
    }
}

fn open_panes(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Panes>) {
    cx.update(|cx| {
        let (window, panes) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|cx| Panes { split: Split::new("mail.split", cx) })).unwrap();
        (window.into(), panes)
    })
}

#[gpui_kit::test]
fn a_split_view_keeps_the_sizes_its_panes_were_dragged_to(first: &mut TestAppContext, second: &mut TestAppContext) {
    let settings = Settings::in_memory();
    start(first, &settings);
    let (window, panes) = open_panes(first);
    first.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    // The first time, the pane has the size the view gave it.
    panes.read_with(first, |panes, _| assert_eq!(panes.split.size(0, px(260.)), px(260.)));
    let state = panes.read_with(first, |panes, _| panes.split.state().clone());
    first
        .update_window(window, |_, window, cx| {
            state.update(cx, |state, cx| state.resize_panel(0, px(340.), window, cx));
            window.render_frame(cx);
        })
        .unwrap();
    first.update(memory::flush);

    start(second, &settings);
    let (_, panes) = open_panes(second);
    panes.read_with(second, |panes, _| assert_eq!(panes.split.size(0, px(260.)), px(340.)));
}

/// Tells the test when the work it was part of is dropped.
struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Projects {
    list: Entity<Loader<Vec<SharedString>>>,
    finished: Vec<Finished>,
    drawn: usize,
}

impl Render for Projects {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        div()
    }
}

fn open_projects(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Projects>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let (window, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|cx| {
                let list = Loader::new(cx);
                cx.subscribe(&list, |this: &mut Projects, _, event: &Finished, _| this.finished.push(event.clone())).detach();
                Projects { list, finished: Vec::new(), drawn: 0 }
            })
        })
        .unwrap();
        (window.into(), view)
    })
}

#[gpui_kit::test]
fn only_the_latest_request_is_answered_and_the_one_it_replaced_is_stopped(cx: &mut TestAppContext) {
    let (_, view) = open_projects(cx);
    let list = view.read_with(cx, |view, _| view.list.clone());
    let (send_first, first) = oneshot::channel::<Vec<SharedString>>();
    let (send_second, second) = oneshot::channel::<Vec<SharedString>>();
    let first_dropped = Arc::new(AtomicBool::new(false));

    let guard = Dropped(first_dropped.clone());
    list.update(cx, |list, cx| {
        list.load(cx, async move {
            let _guard = guard;
            Ok(first.await?)
        })
    });
    cx.run_until_parked();
    list.read_with(cx, |list, _| assert!(list.is_loading() && list.value().is_none()));

    // A second request replaces the first, whose work is dropped.
    list.update(cx, |list, cx| list.load(cx, async move { Ok(second.await?) }));
    cx.run_until_parked();
    assert!(first_dropped.load(Ordering::SeqCst));
    // The first answer arriving late changes nothing.
    let _ = send_first.send(vec!["stale".into()]);
    cx.run_until_parked();
    list.read_with(cx, |list, _| assert!(list.is_loading() && list.value().is_none()));

    send_second.send(vec!["Atlas".into()]).unwrap();
    cx.run_until_parked();
    list.read_with(cx, |list, _| {
        assert!(!list.is_loading());
        assert_eq!(list.value().unwrap(), &[SharedString::from("Atlas")]);
    });
    view.read_with(cx, |view, _| assert_eq!(view.finished, [Finished::Loaded]));
}

#[gpui_kit::test]
fn a_failure_is_reported_and_what_was_loaded_before_is_kept(cx: &mut TestAppContext) {
    let (window, view) = open_projects(cx);
    let list = view.read_with(cx, |view, _| view.list.clone());
    list.update(cx, |list, cx| list.load(cx, async { Ok(vec![SharedString::from("Atlas")]) }));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    let drawn = view.read_with(cx, |view, _| view.drawn);

    list.update(cx, |list, cx| list.load(cx, async { Err(anyhow::anyhow!("no route to host").context("could not reach the server")) }));
    cx.run_until_parked();
    list.read_with(cx, |list, _| {
        assert_eq!(list.error().unwrap(), "could not reach the server: no route to host");
        assert_eq!(list.value().unwrap().len(), 1);
        assert!(!list.is_loading());
    });
    view.read_with(cx, |view, _| assert_eq!(view.finished, [Finished::Loaded, Finished::Failed]));
    // The view that made the loader is redrawn when it changes.
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    assert!(view.read_with(cx, |view, _| view.drawn) > drawn);

    // Trying again clears the error while the attempt is under way.
    let (_keep, never) = oneshot::channel::<Vec<SharedString>>();
    list.update(cx, |list, cx| list.load(cx, async move { Ok(never.await?) }));
    list.read_with(cx, |list, _| assert!(list.error().is_none() && list.is_loading()));
}

#[gpui_kit::test]
fn cancel_stops_the_work_and_keeps_what_was_there(cx: &mut TestAppContext) {
    let (_, view) = open_projects(cx);
    let list = view.read_with(cx, |view, _| view.list.clone());
    list.update(cx, |list, cx| list.set(vec!["Atlas".into()], cx));
    let (send, answer) = oneshot::channel::<Vec<SharedString>>();
    let dropped = Arc::new(AtomicBool::new(false));
    let guard = Dropped(dropped.clone());
    list.update(cx, |list, cx| {
        list.load(cx, async move {
            let _guard = guard;
            Ok(answer.await?)
        })
    });
    cx.run_until_parked();
    list.update(cx, |list, cx| list.cancel(cx));
    cx.run_until_parked();
    assert!(dropped.load(Ordering::SeqCst), "the work went on after Cancel");
    assert!(send.send(vec!["late".into()]).is_err());
    list.read_with(cx, |list, _| {
        assert!(!list.is_loading() && list.error().is_none());
        assert_eq!(list.value().unwrap(), &[SharedString::from("Atlas")]);
    });
    view.read_with(cx, |view, _| assert!(view.finished.is_empty()));
}

struct Search {
    typed: Debounce,
    searches: Arc<AtomicUsize>,
}

#[gpui_kit::test]
fn a_run_of_events_causes_one_action_a_moment_after_the_last(cx: &mut TestAppContext) {
    let searches = Arc::new(AtomicUsize::new(0));
    let search = cx.new(|_| Search { typed: Debounce::new(), searches: searches.clone() });
    let key = |cx: &mut TestAppContext| {
        search.update(cx, |search, cx| {
            search.typed.after(Duration::from_millis(250), cx, |search: &mut Search, _| {
                search.searches.fetch_add(1, Ordering::SeqCst);
            })
        });
    };
    for _ in 0..5 {
        key(cx);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert_eq!(searches.load(Ordering::SeqCst), 0);
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(searches.load(Ordering::SeqCst), 1);
    // Cancelling drops what was waiting.
    key(cx);
    search.update(cx, |search, _| search.typed.cancel());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(searches.load(Ordering::SeqCst), 1);
}
