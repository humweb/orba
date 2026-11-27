---
name: forge-testing
description: Write or fix tests for a Forge app, including tests that open a window and click, type and read it without showing it. Use when adding tests, when a UI test is flaky or cannot find an element, or to check a view behaves as intended.
---

# Testing a Forge app

Read `docs/testing.md`. It has the set-up, the calls for clicking, typing and reading, and what goes wrong.

## What to test where

- Logic (parsing, totals, what a tool returns, what a store saves): plain `#[test]` functions. Most tests should be these.
- A view's behaviour (a click changes what is shown, Enter submits): a window test.
- Never a real model, network or the user's real data: use `forge::ai::MockModel`, `Database::open_in_memory()`, `forge::data::MemorySecrets`, a temporary folder.

## A window test

```rust,ignore
// tests/counter.rs
extern crate gpui_kit as gpui;

use forge::kit::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, WindowOptions};
use my_app::Counter;

#[gpui_kit::test]
fn clicking_more_adds_one(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Counter::default())).unwrap()
    });
    let window: AnyWindowHandle = window.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("more", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |counter, _| counter.count), 1);
}
```

`Cargo.toml` needs `gpui-kit = { version = "<the version Forge uses>", features = ["test-support"] }` under `[dev-dependencies]`. Views under test must be reachable from the test, so keep them in `src/lib.rs` (with `main.rs` a thin caller) or a module the test can import.

## Checklist

- `window.render_frame(cx)` before finding or clicking anything.
- `cx.run_until_parked()` after acting, before asserting.
- Elements are found by the id the view gave them. Your own `div`s also need `.test_support()`, and `.aria_label(text)` to be read back with `.label()`.
- Work on real threads (the agent loop, databases): `cx.executor().allow_parking()` first, then poll until the view shows the result, with a deadline.
- Shortcuts only work after `forge::app::init(cx)` and `forge::grid::init(cx)`.
- Make each test prove something: check it fails when the behaviour is broken.
