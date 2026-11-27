//! Timings for the parts of Forge that handle a lot of data. They print
//! numbers rather than assert them, so they only run when asked for:
//!
//! ```sh
//! cargo test -p forge --release --test perf -- --ignored --nocapture --test-threads 1
//! ```

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::time::{Duration, Instant};

use forge::ai::{Attachment, ChatMessage, MockModel};
use forge::chat::ChatShell;
use forge::data::{Database, VectorStore};
use forge::grid::{Cell, DataGrid, GridColumn, SortOrder};
use forge::logs::LogView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

fn timed<R>(label: &str, work: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = work();
    println!("PERF {label:<46} {:>9.2} ms", started.elapsed().as_secs_f64() * 1000.0);
    result
}

fn options() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) })),
        ..Default::default()
    }
}

#[gpui_kit::test]
#[ignore = "prints timings"]
fn grid_with_200k_rows(cx: &mut TestAppContext) {
    let (window, grid) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(options(), cx, |window, cx| cx.new(|cx| DataGrid::new(window, cx))).unwrap()
    });
    let columns: Vec<GridColumn> = ["Name", "Namespace", "Status", "Restarts", "CPU", "Node"].iter().map(|title| GridColumn::new(*title, *title)).collect();
    let rows: Vec<Vec<Cell>> = (0..200_000i64)
        .map(|n| {
            vec![
                format!("Service-{:06}-{}", (n * 7919) % 200_000, ["api", "web", "worker"][n as usize % 3]).into(),
                ["production", "staging", "monitoring"][n as usize % 3].into(),
                ["Running", "Pending", "CrashLoopBackOff"][n as usize % 17 % 3].into(),
                (n % 13).into(),
                ((n * 37) % 4000).into(),
                format!("node-{}", n % 40).into(),
            ]
        })
        .collect();

    timed("grid: load 200k rows", || grid.update(cx, |grid, cx| grid.set_data(columns, rows, cx)));
    for filter in ["s", "service-0199", "worker production", "crashloop node-7"] {
        timed(&format!("grid: search {filter:?}"), || grid.update(cx, |grid, cx| grid.set_filter(filter, cx)));
    }
    timed("grid: clear search", || grid.update(cx, |grid, cx| grid.set_filter("", cx)));
    timed("grid: sort by text", || grid.update(cx, |grid, cx| grid.sort_by(Some((0, SortOrder::Ascending)), cx)));
    timed("grid: sort by number", || grid.update(cx, |grid, cx| grid.sort_by(Some((4, SortOrder::Descending)), cx)));
    timed("grid: search while sorted", || grid.update(cx, |grid, cx| grid.set_filter("staging", cx)));
    timed("grid: draw 100 frames", || {
        for _ in 0..100 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        }
    });
}

#[gpui_kit::test]
#[ignore = "prints timings"]
fn chat_with_a_long_history(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(options(), cx, |window, cx| cx.new(|cx| ChatShell::with_model(std::sync::Arc::new(MockModel { delay: Duration::ZERO }), window, cx))).unwrap()
    });
    // A long conversation, built by sending prompts to the instant model.
    timed("chat: 300 exchanges", || {
        for n in 0..300 {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click("forge-chat-input", cx);
                window.input(&format!("question {n}"), cx);
                window.press("enter", cx);
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                cx.run_until_parked();
                if !shell.read_with(cx, |shell, _| shell.is_streaming()) || Instant::now() > deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    });
    println!("PERF chat: rows on screen history {:>24}", shell.read_with(cx, |shell, _| shell.row_kinds().len()));
    timed("chat: draw 300 frames of a long history", || {
        for _ in 0..300 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        }
    });
}

#[test]
#[ignore = "prints timings"]
fn a_conversation_carrying_a_large_attachment() {
    let file = Attachment::from_bytes("application/pdf", &vec![7u8; 5 * 1024 * 1024]).named("big.pdf");
    let mut conversation = vec![ChatMessage::user_with("Summarize this.", [file])];
    for n in 0..40 {
        conversation.push(ChatMessage::assistant(format!("reply {n}")));
        conversation.push(ChatMessage::user(format!("follow-up {n}")));
    }
    // An agent run hands the whole conversation to the model on every turn.
    let copies = timed("attachment: copy the conversation 50 times", || (0..50).map(|_| conversation.clone()).collect::<Vec<_>>());
    assert_eq!(copies.len(), 50);
}

#[test]
#[ignore = "prints timings"]
fn vector_search_over_50k_passages() {
    let store = VectorStore::new(Database::open_in_memory().unwrap()).unwrap();
    let vector = |seed: usize| -> Vec<f32> { (0..512).map(|i| (((seed * 31 + i * 17) % 1000) as f32 / 500.0) - 1.0).collect() };
    timed("vectors: store 50k passages", || {
        for batch in 0..50 {
            let passages: Vec<(String, Vec<f32>)> = (0..1000).map(|i| (format!("passage {batch}-{i}"), vector(batch * 1000 + i))).collect();
            store.replace_source("docs", &format!("doc-{batch}"), "m", &passages).unwrap();
        }
    });
    let query = vector(424_242);
    let hits = timed("vectors: search 50k passages (x5)", || (0..5).map(|_| store.search("docs", &query, 5).unwrap()).last().unwrap());
    assert_eq!(hits.len(), 5);
}

#[gpui_kit::test]
#[ignore = "prints timings"]
fn log_view_under_a_fast_stream(cx: &mut TestAppContext) {
    let (window, logs) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(options(), cx, |window, cx| cx.new(|cx| LogView::new(window, cx))).unwrap()
    });
    // One update for all of them, as a burst from a stream arrives between
    // two frames: the window is drawn once, not once a line.
    timed("logs: push 200k lines one at a time", || {
        logs.update(cx, |logs, cx| {
            for n in 0..200_000 {
                logs.push(format!("2026-11-27T10:00:00Z INFO request {n} handled in {}ms", n % 90), cx);
            }
        })
    });
    timed("logs: filter 50k held lines", || logs.update(cx, |logs, cx| logs.set_filter("handled in 7", cx)));
    timed("logs: draw 100 frames", || {
        for _ in 0..100 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        }
    });
}
