---
name: forge-views
description: Write or fix a screen in a Forge app: layout, state, buttons, inputs, lists, async loading, and GPUI Kit compile errors such as "method not found". Use for any view, component or styling work.
---

# Writing a view

Read `docs/views.md` first. It has the layout table, the component table, and the list of mistakes that cost time.

## The pattern

```rust
use forge::kit::*;
use forge::ui::button::{Button, ButtonVariants as _};
use forge::ui::input::{Input, InputEvent, InputState};
use forge::ui::{ActiveTheme as _, Sizable as _, StyledExt as _};

struct Todos {
    items: Vec<SharedString>,
    draft: Entity<InputState>,
    _subscription: Subscription,
}

impl Todos {
    // Entities are created once, here, never in `render`.
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx.new(|cx| InputState::new(window, cx).placeholder("Add a task"));
        let subscription = cx.subscribe_in(&draft, window, |this, draft, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let text = draft.read(cx).value();
                if !text.trim().is_empty() {
                    this.items.push(text);
                    draft.update(cx, |draft, cx| draft.set_value("", window, cx));
                    cx.notify();
                }
            }
        });
        Self { items: Vec::new(), draft, _subscription: subscription }
    }
}

impl Render for Todos {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .p_4()
            .child(Input::new(&self.draft).small())
            .child(div().id("items").flex_1().min_h_0().overflow_y_scroll().children(self.items.iter().enumerate().map(|(index, item)| {
                div()
                    .id(("item", index))
                    .h_flex()
                    .justify_between()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(item.clone())
                    .child(Button::new(("remove", index)).ghost().small().label("Remove").on_click(cx.listener(move |this, _, _, cx| {
                        this.items.remove(index);
                        cx.notify();
                    })))
            })))
    }
}
```

## Checklist

- State lives in the struct. Handlers are `cx.listener(|this, event, window, cx| ...)`.
- `cx.notify()` after every state change.
- `.id(...)` before `.on_click(...)` or `.overflow_y_scroll()` on a `div`. List items use `("name", index)` with a `usize`.
- Keep every `Subscription` in the struct.
- A scrolling child of a column needs `.flex_1().min_h_0()`.
- Colours from `cx.theme()`.
- Long lists of rows belong in a `DataGrid` (`forge-data-grid` skill), which draws only what is on screen.

## When the compiler says "method not found"

It is nearly always a missing trait import:

| Method | Import |
|---|---|
| `.v_flex()`, `.h_flex()` | `forge::ui::StyledExt as _` |
| `cx.theme()` | `forge::ui::ActiveTheme as _` |
| `.small()`, `.large()` | `forge::ui::Sizable as _` |
| `.disabled(..)` | `forge::ui::Disableable as _` |
| `.primary()`, `.ghost()`, `.danger()` | `forge::ui::button::ButtonVariants as _` |
| `.when(..)`, `.when_some(..)` | `forge::kit::prelude::FluentBuilder as _` |
| `.on_click(..)` on a `div` | the `div` has no `.id(..)` yet |

If a component's method still does not exist, do not guess another name. Look at how the guides or the Forge examples use that component.
