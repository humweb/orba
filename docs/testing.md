# Testing

Logic that does not touch the screen is tested as in any Rust project. Views are tested by opening a real window that is never shown, and clicking, typing and reading it.

## Setting up

In `Cargo.toml`:

```toml
[dev-dependencies]
gpui-kit = { version = "0.11.0", features = ["test-support"] }
```

Use the same `gpui-kit` version Forge uses (it is in Forge's own `Cargo.toml`). At the top of each test file:

```rust,ignore
// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;
```

## A test

```rust,ignore
extern crate gpui_kit as gpui;

use forge::kit::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, WindowOptions};

#[gpui_kit::test]
fn the_counter_counts(cx: &mut TestAppContext) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Counter { count: 0 })).unwrap()
    });
    let window: AnyWindowHandle = window.into();

    cx.update_window(window, |_, window, cx| {
        // Draw a frame so there is something to find, then act on it.
        window.render_frame(cx);
        window.click("more", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(view.read_with(cx, |counter, _| counter.count), 1);
}
```

Inside `update_window`, after `window.render_frame(cx)`:

| To | Call |
|---|---|
| Click, double-click, right-click | `window.click(id, cx)`, `window.double_click(id, cx)`, `window.right_click(id, cx)` |
| Type into the focused field | `window.input("text", cx)` |
| Press a key | `window.press("enter", cx)`, `window.press("cmd-s", cx)` |
| Find an element | `window.find(id)`, `window.try_find(id)`, `window.find_all(id)` |
| Read it | `.label()`, `.value()`, `.bounds()`, `.visible()` |
| Find by what it says | `window.find_by_label("Save")` (needs `gpui_kit::test::TestQueryExt`) |

An id is what the view gave the element: `"save"`, or `("row", 3usize)` for a numbered one.

## Making your own elements findable

Kit components can be found by their ids. A `div` of your own needs to opt in:

```rust
use forge::kit::*;

fn total(amount: f64) -> impl IntoElement {
    let text = format!("{amount:.2}");
    div().id("total").test_support().aria_label(text.clone()).child(text)
}
```

`window.find("total").label()` is then `Some("12.50")`.

## Things that go wrong

- **The test passes or fails at random.** Something is still running. Call `cx.run_until_parked()` after acting. For work on real threads (a model call, a database) call `cx.executor().allow_parking()` first and poll until the view shows the result.
- **"missing ElementId".** The frame was not drawn (`window.render_frame(cx)`), or the element has no id or no `.test_support()`.
- **Keys do nothing.** Bindings are registered by `forge::app::init(cx)` and `forge::grid::init(cx)`, which `Forge::run` calls but a test must call itself.
- **Globals are missing.** A test that uses settings or the assistant sets what `Forge::run` would: `cx.set_global(forge::models::AppSettings(...))`, `AppSecrets(...)`, `ActiveModel::default()`, `forge::Registry::default()`.

For a model in tests use `forge::ai::MockModel::default()`, which needs no network and calls a tool when the prompt names one.
