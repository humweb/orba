---
name: orba-testing
description: Write or fix tests for an Orba app, including tests that open a window and click, type and read it without showing it. Use when adding tests, when a UI test is flaky or cannot find an element, or to check a view behaves as intended.
---

# Testing an Orba app

Read `docs/testing.md`. It has the set-up, the calls for clicking, typing and reading, and what goes wrong.

## What to test where

- Logic (parsing, totals, what a tool returns, what a store saves): plain `#[test]` functions. Most tests should be these.
- A view's behaviour (a click changes what is shown, Enter submits): a window test.
- Never a real model, network or the user's real data: use `orba::ai::MockModel`, `Settings::in_memory()`, `Database::open_in_memory()` (with `sqlite`), `orba::data::MemorySecrets`, a temporary folder.

## A window test

`docs/testing.md` has a whole test file that is compiled and run with Orba's own tests: a view with a button and a field, and a grid that is searched and edited. Copy its `open` and `in_window` helpers and its imports exactly.

The two things that go wrong first:

- Do not write `use orba::kit::*;` in a test file. It clashes with `#[test]` and the error (`recursion limit reached while expanding #[test]`) does not say why. Name the items.
- The view under test must be importable: keep views and stores in `src/lib.rs` or its `pub mod`s, with `src/main.rs` only calling them.

## Checklist

- `window.render_frame(cx)` before finding or clicking anything.
- `cx.run_until_parked()` after acting, before asserting.
- Elements are found by the id the view gave them. Your own `div`s also need `.test_support()`, and `.aria_label(text)` to be read back with `.label()`.
- `cx.run_until_parked()` covers `cx.spawn` and `cx.background_executor()` work, including local SQLite. Work on Tokio or real threads (the agent loop, `orba::db`): `cx.executor().allow_parking()` first, then poll until the view shows the result, with a deadline.
- To type in a field, click it first, and select all before typing to replace what it holds: `window.press(&orba::app::shortcut("a"), cx)`. A literal `"cmd-a"` only works on macOS.
- To test editing a grid cell: `edit_cell(row, column, window, cx)`, select all, type, `enter`. `set_cell` does not record a change.
- Shortcuts only work after `orba::app::init(cx)` and `orba::grid::init(cx)`.
- Make each test prove something: check it fails when the behaviour is broken.
