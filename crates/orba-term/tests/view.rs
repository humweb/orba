//! The terminal view in a window that is never shown, over a stream the
//! test controls.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, Point, TestAppContext, WindowBounds, WindowOptions, px, size};
use orba_term::{Geometry, InputFn, OutputSender, Remote, SessionConfig, TerminalEvent, TerminalView};

struct Wires {
    output: OutputSender,
    typed: Arc<Mutex<Vec<u8>>>,
    sizes: Arc<Mutex<Vec<(u16, u16)>>>,
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<TerminalView>, Wires) {
    // The session runs on real threads, which the test executor must wait for.
    cx.executor().allow_parking();
    let (output, reader) = orba_term::output_channel();
    let typed = Arc::new(Mutex::new(Vec::new()));
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let remote = Remote {
        output: Box::new(reader),
        input: Box::new(InputFn({
            let typed = typed.clone();
            move |bytes: &[u8]| {
                typed.lock().unwrap().extend_from_slice(bytes);
                true
            }
        })),
        resize: Box::new({
            let sizes = sizes.clone();
            move |cols, rows| sizes.lock().unwrap().push((cols, rows))
        }),
        stop: Box::new(|| {}),
        exit_code: Box::new(|| Some(0)),
    };
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        orba_term::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(800.), px(400.)) })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let mut view = TerminalView::new(window, cx);
                view.attach(remote, SessionConfig::shell(Geometry { cols: 80, rows: 24, cell_width: 8, cell_height: 16 }), cx).unwrap();
                view
            })
        })
        .unwrap()
    });
    cx.update_window(window, |_, window, cx| {
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    (window, view, Wires { output, typed, sizes })
}

/// Waits, drawing as it goes, until `done` is true of the view.
fn wait_for(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<TerminalView>, what: &str, done: impl Fn(&TerminalView) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        if view.read_with(cx, |view, _| done(view)) {
            return;
        }
        assert!(Instant::now() < deadline, "waited for {what}; the screen shows:\n{}", view.read_with(cx, |view, _| view.screen_text()));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_terminal_fills_its_window_draws_its_stream_and_sends_what_is_typed(cx: &mut TestAppContext) {
    let (window, view, wires) = open(cx);

    // Sized to the window, not the first guess, and the stream is told.
    let (cols, rows) = view.read_with(cx, |view, _| view.grid_size());
    assert!(cols > 40 && rows > 10 && (cols, rows) != (80, 24), "{cols}x{rows}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wires.sizes.lock().unwrap().last() != Some(&(cols, rows)) {
        assert!(Instant::now() < deadline, "the stream was not told the size: {:?}", wires.sizes.lock().unwrap());
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(wires.output.send(b"\x1b[1;32mready\x1b[0m\r\n$ ".to_vec()));
    wait_for(cx, window, &view, "output", |view| view.screen_text().contains("ready"));

    cx.simulate_keystrokes(window, "l s enter ctrl-c");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wires.typed.lock().unwrap().as_slice() != b"ls\r\x03" {
        assert!(Instant::now() < deadline, "typed {:?}", String::from_utf8_lossy(&wires.typed.lock().unwrap()));
        std::thread::sleep(Duration::from_millis(10));
    }

    // Select everything and copy it.
    cx.simulate_keystrokes(window, if cfg!(target_os = "macos") { "cmd-a cmd-c" } else { "ctrl-shift-a ctrl-shift-c" });
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    assert!(copied.contains("ready"), "copied {copied:?}");

    // The stream ending ends the terminal, and the view says so.
    let exits = Arc::new(Mutex::new(Vec::new()));
    let seen = exits.clone();
    cx.update(|cx| cx.subscribe(&view, move |_, event: &TerminalEvent, _| seen.lock().unwrap().push(event.clone())).detach());
    drop(wires.output);
    wait_for(cx, window, &view, "the end", |view| view.exited().is_some());
    assert_eq!(view.read_with(cx, |view, _| view.exited()), Some(Some(0)));
    assert_eq!(exits.lock().unwrap().as_slice(), [TerminalEvent::Exited(Some(0))]);
}

#[test]
fn keys_map_to_the_keys_on_a_us_keyboard() {
    use gpui_kit::Keystroke;
    use orba_term::input::Key;
    use orba_term::view::{key_code, key_input};
    assert_eq!(key_code("a"), Key::A);
    assert_eq!(key_code("!"), Key::Digit1);
    assert_eq!(key_code("f12"), Key::F12);
    assert_eq!(key_code("pagedown"), Key::PageDown);
    assert_eq!(key_code("f13"), Key::Unidentified);
    let input = key_input(&Keystroke::parse("ctrl-c").unwrap(), false).unwrap();
    assert_eq!(input.key, Key::C);
    assert!(input.text.is_none(), "control characters come from the encoder");
}

#[gpui_kit::test]
fn options_change_the_font_of_open_terminals_and_copy_what_is_selected(cx: &mut TestAppContext) {
    use gpui_kit::test::TestEventExt as _;
    use gpui_kit::{MouseButton, point};
    let (window, view, wires) = open(cx);
    let (cols, _) = view.read_with(cx, |view, _| view.grid_size());

    // A font twice the size: about half the columns.
    cx.update(|cx| orba_term::set_options(orba_term::Options { font_size: Some(px(26.)), copy_on_select: true, ..Default::default() }, cx));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    let (bigger, _) = view.read_with(cx, |view, _| view.grid_size());
    assert!(bigger < cols * 2 / 3, "{cols} columns, then {bigger}");

    // Dragging over text copies it, with no shortcut.
    assert!(wires.output.send(b"selected\r\n".to_vec()));
    wait_for(cx, window, &view, "output", |view| view.screen_text().contains("selected"));
    let at = |x: f32| point(px(x), px(10.));
    cx.update_window(window, |_, window, cx| {
        window.pointer_down(at(1.), MouseButton::Left, cx);
        window.pointer_move(at(400.), Some(MouseButton::Left), cx);
        window.pointer_up(at(400.), MouseButton::Left, cx);
    })
    .unwrap();
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    assert!(copied.contains("selected"), "copied {copied:?}");
}

#[gpui_kit::test]
fn dragging_a_selection_above_the_terminal_scrolls_back_and_selects_the_history(cx: &mut TestAppContext) {
    use gpui_kit::test::TestEventExt as _;
    use gpui_kit::{MouseButton, point};
    let (window, view, wires) = open(cx);
    let (_, rows) = view.read_with(cx, |view, _| view.grid_size());
    let total = rows as usize * 4;
    let text: String = (0..total).map(|i| format!("line{i}\r\n")).collect();
    assert!(wires.output.send(text.into_bytes()));
    wait_for(cx, window, &view, "output", |view| view.screen_text().contains(&format!("line{}", total - 1)));

    // Pressed on the bottom row, then held above the window: it scrolls on its own.
    cx.update_window(window, |_, window, cx| {
        window.pointer_down(point(px(1.), px(390.)), MouseButton::Left, cx);
        window.render_frame(cx);
        window.pointer_move(point(px(1.), px(-60.)), Some(MouseButton::Left), cx);
    })
    .unwrap();
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.update_window(window, |_, window, cx| window.pointer_up(point(px(1.), px(-60.)), MouseButton::Left, cx)).unwrap();
    cx.simulate_keystrokes(window, if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-shift-c" });
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    assert!(copied.lines().next().is_some_and(|first| first.starts_with("line0")), "copied from {:?}", copied.lines().next());
    assert!(copied.lines().count() > rows as usize * 2, "copied {} lines", copied.lines().count());
}

#[gpui_kit::test]
fn tab_goes_to_the_shell_not_to_the_next_control(cx: &mut TestAppContext) {
    let (window, view, wires) = open(cx);
    cx.simulate_keystrokes(window, "tab shift-tab");
    let deadline = Instant::now() + Duration::from_secs(5);
    while wires.typed.lock().unwrap().as_slice() != b"\t\x1b[Z" {
        assert!(Instant::now() < deadline, "typed {:?}", String::from_utf8_lossy(&wires.typed.lock().unwrap()));
        std::thread::sleep(Duration::from_millis(10));
    }
    let focused = cx.update_window(window, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap();
    assert!(focused, "the terminal kept the focus");
}

#[gpui_kit::test]
fn a_terminal_asked_to_take_the_focus_takes_it_when_drawn(cx: &mut TestAppContext) {
    let (window, view, _wires) = open(cx);
    cx.update_window(window, |_, window, cx| window.blur(cx)).unwrap();
    assert!(!cx.update_window(window, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap());
    view.update(cx, |view, cx| view.focus_when_shown(cx));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    assert!(cx.update_window(window, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap());
}

#[gpui_kit::test]
fn an_ended_session_offers_a_restart_by_button_or_enter(cx: &mut TestAppContext) {
    let (window, view, wires) = open(cx);
    view.update(cx, |view, cx| view.set_restartable(true, cx));
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&view, move |_, event: &TerminalEvent, _| seen.lock().unwrap().push(event.clone())).detach());

    // Running, Enter is the program's.
    cx.simulate_keystrokes(window, "enter");
    assert!(!events.lock().unwrap().contains(&TerminalEvent::RestartRequested));

    drop(wires.output);
    wait_for(cx, window, &view, "the end", |view| view.exited().is_some());
    // It says so at its foot, with the exit code.
    let said = cx.update_window(window, |_, window, cx| { window.render_frame(cx); window.find("orba-terminal-ended").label().unwrap_or_default().to_owned() }).unwrap();
    assert_eq!(said, "Session ended (exit code 0)");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("orba-terminal-restart", cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window, "enter");
    let restarts = events.lock().unwrap().iter().filter(|e| **e == TerminalEvent::RestartRequested).count();
    assert_eq!(restarts, 2);
}
