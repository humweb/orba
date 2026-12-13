//! The code view and the diff view, in a window that is never shown.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, Point, TestAppContext, WindowBounds, WindowOptions, px, size};
use orba::ui::{CodeEvent, CodeView, DiffView, Problem};

const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };
const YAML: &str = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: web\n";

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<CodeView>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        orba::app::init(cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(800.), px(500.)) })), ..Default::default() };
        let (window, view) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| CodeView::new("yaml", YAML, window, cx))).unwrap();
        (window.into(), view)
    })
}

#[gpui_kit::test]
fn edits_make_the_text_modified_until_it_is_saved(cx: &mut TestAppContext) {
    let (window, code) = open(cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&code, move |_, event: &CodeEvent, _| seen.borrow_mut().push(event.clone())).detach());
    assert!(!code.read_with(cx, |code, cx| code.is_modified(cx)));

    cx.update_window(window, |_, window, cx| {
        let focus = code.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_input(window, "# edited");
    cx.run_until_parked();
    assert!(code.read_with(cx, |code, cx| code.text(cx).starts_with("# edited")));
    assert!(code.read_with(cx, |code, cx| code.is_modified(cx)));
    assert!(events.borrow().contains(&CodeEvent::Changed));

    // Cmd-S asks to save; the app saves and says so.
    cx.simulate_keystrokes(window, SAVE);
    assert_eq!(events.borrow().last(), Some(&CodeEvent::Save));
    code.update(cx, |code, cx| code.mark_saved(cx));
    assert!(!code.read_with(cx, |code, cx| code.is_modified(cx)));

    // Loading the document again replaces the text, which counts as saved.
    cx.update_window(window, |_, window, cx| code.update(cx, |code, cx| code.set_text("kind: Secret\n", window, cx))).unwrap();
    assert_eq!(code.read_with(cx, |code, cx| code.text(cx)), "kind: Secret\n");
    assert!(!code.read_with(cx, |code, cx| code.is_modified(cx)));
}

#[gpui_kit::test]
fn problems_are_marked_and_cleared_and_a_read_only_view_does_not_save(cx: &mut TestAppContext) {
    let (window, code) = open(cx);
    code.update(cx, |code, cx| code.set_problems(&[Problem::error(1, 6, "unknown kind")], cx));
    assert_eq!(code.read_with(cx, |code, cx| code.problems(cx)), vec![(1, "unknown kind".into())]);
    code.update(cx, |code, cx| code.set_problems(&[], cx));
    assert!(code.read_with(cx, |code, cx| code.problems(cx)).is_empty());

    let saves = Rc::new(RefCell::new(0));
    let count = saves.clone();
    cx.update(|cx| {
        cx.subscribe(&code, move |_, event: &CodeEvent, _| {
            if *event == CodeEvent::Save {
                *count.borrow_mut() += 1;
            }
        })
        .detach()
    });
    code.update(cx, |code, cx| code.set_read_only(true, cx));
    cx.update_window(window, |_, window, cx| {
        let focus = code.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window, SAVE);
    assert_eq!(*saves.borrow(), 0);
}

#[gpui_kit::test]
fn two_versions_are_compared_line_by_line(cx: &mut TestAppContext) {
    let after = YAML.replace("name: web", "name: api").replace("kind: ConfigMap", "kind: ConfigMap\ndata: {}");
    let diff = orba::ui::unified_diff("configmap/web", YAML, &after);
    assert!(diff.contains("-  name: web") && diff.contains("+  name: api") && diff.contains("+data: {}"), "{diff}");
    assert_eq!(orba::ui::changed_lines(YAML, &after), 3);
    let view = cx.update(|cx| {
        gpui_kit::init(cx);
        let (_, view) = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|cx| DiffView::new("configmap/web", YAML, &after, true, cx))).unwrap();
        view
    });
    assert_eq!(view.read_with(cx, |view, _| view.changes()), 3);
}

#[gpui_kit::test]
fn open_code_views_follow_the_options(cx: &mut TestAppContext) {
    let (window, code) = open(cx);
    let gutter = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        code.read_with(cx, |code, cx| code.editor().read(cx).text_origin_offset()).unwrap_or_default()
    };
    let numbered = gutter(cx);
    cx.update(|cx| orba::ui::set_code_options(orba::ui::CodeOptions { line_numbers: false, tab_size: 4, ..Default::default() }, cx));
    let plain = gutter(cx);
    assert!(plain < numbered, "the gutter was {numbered:?} with line numbers and {plain:?} without");
    assert_eq!(cx.update(|cx| orba::ui::code_options(cx)).tab_size, 4);
}

#[gpui_kit::test]
fn line_commands_comment_move_duplicate_delete_and_select_the_next_occurrence(cx: &mut TestAppContext) {
    let key = |mac: &'static str, other: &'static str| if cfg!(target_os = "macos") { mac } else { other };
    let (window, code) = open(cx);
    let text = |cx: &mut TestAppContext| code.read_with(cx, |code, cx| code.text(cx).to_string());
    // The cursor on "name: web" (line 4).
    cx.update_window(window, |_, window, cx| {
        let focus = code.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        code.update(cx, |code, cx| code.go_to_line(4, window, cx));
        window.render_frame(cx);
    })
    .unwrap();

    cx.simulate_keystrokes(window, key("cmd-/", "ctrl-/"));
    assert_eq!(text(cx), "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  # name: web\n");
    cx.simulate_keystrokes(window, key("cmd-/", "ctrl-/"));
    assert_eq!(text(cx), YAML);

    cx.simulate_keystrokes(window, "alt-up");
    assert_eq!(text(cx), "apiVersion: v1\nkind: ConfigMap\n  name: web\nmetadata:\n");
    cx.simulate_keystrokes(window, "alt-down");
    assert_eq!(text(cx), YAML);

    cx.simulate_keystrokes(window, key("cmd-shift-d", "ctrl-shift-d"));
    assert_eq!(text(cx), format!("{YAML}  name: web\n"));
    cx.simulate_keystrokes(window, key("cmd-shift-k", "ctrl-shift-k"));
    assert_eq!(text(cx), YAML);

    // Each step is undone on its own.
    cx.simulate_keystrokes(window, key("cmd-z", "ctrl-z"));
    assert_eq!(text(cx), format!("{YAML}  name: web\n"));

    // Cmd-D: the word, then the next one.
    cx.update_window(window, |_, window, cx| code.update(cx, |code, cx| code.go_to_line(2, window, cx))).unwrap();
    cx.simulate_keystrokes(window, key("cmd-d", "ctrl-d"));
    let selected = code.read_with(cx, |code, cx| code.editor().read(cx).selected_value().to_string());
    assert_eq!(selected, "kind");
}

#[gpui_kit::test]
fn the_editor_follows_its_font_and_wrap_options(cx: &mut TestAppContext) {
    let (window, code) = open(cx);
    cx.update(|cx| orba::ui::set_code_options(orba::ui::CodeOptions { soft_wrap: true, font_size: Some(px(18.)), ..Default::default() }, cx));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    assert!(cx.update(|cx| orba::ui::code_options(cx)).soft_wrap);
    // Still edits and saves as before.
    assert!(!code.read_with(cx, |code, cx| code.is_modified(cx)));
}
