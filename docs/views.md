# Views and state

Forge's UI is GPUI Kit, re-exported as `forge::kit` (the toolkit) and `forge::ui` (the components). This guide is the part of it an app needs every day.

```rust
use forge::kit::*;                                   // div, px, Render, Entity, Context, Window, App ...
use forge::ui::{ActiveTheme as _, StyledExt as _};   // cx.theme(), .v_flex() / .h_flex()
```

## A view

A view is a struct holding its state, with a `render` that describes what to draw. `render` runs again whenever the view says it changed.

```rust
use forge::kit::*;
use forge::ui::button::{Button, ButtonVariants as _};
use forge::ui::{ActiveTheme as _, StyledExt as _};

struct Counter {
    count: i64,
}

impl Render for Counter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .gap_2()
            .p_4()
            .child(div().text_xl().child(format!("{}", self.count)))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(Button::new("less").label("Less").on_click(cx.listener(|this, _, _, cx| {
                        this.count -= 1;
                        cx.notify();
                    })))
                    .child(Button::new("more").primary().label("More").on_click(cx.listener(|this, _, _, cx| {
                        this.count += 1;
                        cx.notify();
                    }))),
            )
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Changes show at once."))
    }
}
```

The rules:

- `cx.listener(|this, event, window, cx| ...)` makes an event handler that can change the view.
- After changing state, call `cx.notify()`. Without it nothing redraws.
- A view is created with `cx.new(|cx| Counter { count: 0 })`, which returns an `Entity<Counter>`. An `Entity` can be put in the tree with `.child(entity.clone())`.

## Layout

Elements are `div()`s styled with methods named after Tailwind's classes.

| Want | Write |
|---|---|
| A column / a row | `.v_flex()` / `.h_flex()` (from `StyledExt`) |
| Space between children | `.gap_2()` |
| Padding / margin | `.p_4()`, `.px_3()`, `.py_1()`, `.m_2()`, `.mt_1()` |
| Fill the parent | `.size_full()`, `.w_full()`, `.h_full()`, `.flex_1()` |
| A fixed size | `.w(px(280.))`, `.h(px(40.))` |
| Centre things | `.items_center()`, `.justify_center()`, `.justify_between()` |
| Let a child of a column scroll | give it `.flex_1().min_h_0()`, and the scrolling element `.id("x").overflow_y_scroll()` |
| Text | `.text_sm()`, `.text_xl()`, `.font_semibold()`, `.truncate()` |
| Colours | `.bg(cx.theme().background)`, `.text_color(cx.theme().muted_foreground)`, `.border_1().border_color(cx.theme().border)` |
| Rounded corners | `.rounded(cx.theme().radius)` |
| Only sometimes | `.when(condition, |this| this.child(...))` (needs `use forge::kit::prelude::FluentBuilder as _;`) |

Always take colours from `cx.theme()`, never literals: the app has light and dark themes. Useful ones: `background`, `foreground`, `muted`, `muted_foreground`, `border`, `primary`, `accent`, `danger`, `success`, `warning`, `sidebar`, `popover`.

## Text input

An input's state is its own entity. Keep it in the view, and subscribe to hear about it.

```rust
use forge::kit::*;
use forge::ui::input::{Input, InputEvent, InputState};
use forge::ui::{Sizable as _, StyledExt as _};

struct Search {
    query: Entity<InputState>,
    results: Vec<String>,
    _subscription: Subscription,
}

impl Search {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search\u{2026}"));
        let subscription = cx.subscribe(&query, |this, query, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                let text = query.read(cx).value().to_string();
                this.results = vec![format!("Results for {text}")];
                cx.notify();
            }
            InputEvent::PressEnter { .. } => { /* submit */ }
            _ => {}
        });
        Self { query, results: Vec::new(), _subscription: subscription }
    }
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().gap_2().child(Input::new(&self.query).small()).children(self.results.iter().map(|line| div().child(line.clone())))
    }
}
```

Keep the `Subscription`: dropping it stops the events. To set an input's text you need the window: `input.update(cx, |input, cx| input.set_value("text", window, cx))`. Use `cx.subscribe_in(&entity, window, |this, entity, event, window, cx| ...)` when the handler needs the window.

A password field is `InputState::new(window, cx).masked(true)`.

## Work that takes time

Never wait on the network or disk inside `render` or an event handler. Start the work, and update the view when it finishes.

```rust
use forge::kit::*;

struct Report {
    text: Option<String>,
    loading: bool,
}

impl Report {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            // Off the UI thread. `on_runtime` runs anything that needs Tokio,
            // such as an HTTP call.
            let fetched = cx.background_executor().spawn(async { std::fs::read_to_string("report.txt") }).await;
            // The view may be gone by now, so this can fail; that is fine.
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.text = fetched.ok();
                cx.notify();
            });
        })
        .detach();
    }
}
```

- `cx.spawn(async move |this, cx| ...)` runs on the UI thread between frames; `this` is a weak handle to the view.
- `cx.background_executor().spawn(...)` runs blocking or heavy work on another thread.
- Anything built on Tokio (HTTP, the database drivers) goes through `forge::ai::on_runtime(future)`.
- When the handler needs the window afterwards (to show a notification, say), use `cx.spawn_in(window, async move |this, cx| ...)` and `this.update_in(cx, |this, window, cx| ...)`.

## Components

`forge::ui` has the components. Each is a builder: `Button::new("id").primary().label("Save")`. The ones used most:

| Component | Path | Notes |
|---|---|---|
| `Button` | `forge::ui::button::{Button, ButtonVariants as _}` | `.primary()`, `.ghost()`, `.danger()`, `.icon(Lucide::Plus)`, `.small()`, `.disabled(bool)`, `.loading(bool)` |
| `Input` | `forge::ui::input::{Input, InputState, InputEvent}` | See above |
| `Checkbox`, `Switch` | `forge::ui::checkbox::Checkbox`, `forge::ui::switch::Switch` | `.checked(bool).on_click(|checked: &bool, window, cx| ...)`; you store the value |
| `Card` | `forge::ui::{Card, CardHeader, CardTitle, CardContent, CardFooter}` | A bordered panel |
| Headings | `forge::ui::typography::{h1, h2, h3, p, muted}` | `muted("text", cx)` |
| `TabBar`, `Tab` | `forge::ui::tab::{Tab, TabBar}` | `.selected_index(n).on_click(cx.listener(|this, index: &usize, _, cx| ...))` |
| `DescriptionList` | `forge::ui::description_list::DescriptionList` | Label and value pairs |
| Split panes | `forge::ui::{h_resizable, v_resizable, resizable_panel}` | `h_resizable("id").child(resizable_panel().size(px(240.)).child(a)).child(resizable_panel().child(b))` |
| `Badge`, `Progress`, `Tag`, `Tooltip`, `Dialog`, `Sheet`, `Select`, `Slider`, `Accordion` | `forge::ui::<name>::...` | Each is under `forge::ui::<name>`. If you need one and no guide shows its use, say so rather than guess its methods |

A screen that uses several of them:

```rust
use forge::icons::Lucide;
use forge::kit::*;
use forge::ui::button::{Button, ButtonVariants as _};
use forge::ui::checkbox::Checkbox;
use forge::ui::description_list::DescriptionList;
use forge::ui::switch::Switch;
use forge::ui::tab::{Tab, TabBar};
use forge::ui::typography::{h2, muted};
use forge::ui::{Card, CardContent, CardFooter, CardHeader, CardTitle, Disableable as _, Sizable as _, StyledExt as _, h_resizable, resizable_panel};

struct Profile {
    tab: usize,
    newsletter: bool,
    dark: bool,
    saving: bool,
}

impl Render for Profile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let details = Card::new()
            .child(CardHeader::new().child(CardTitle::new().child("Profile")))
            .child(
                CardContent::new()
                    .child(DescriptionList::vertical().item("Name", "Ada Lovelace", 1).item("Plan", "Team", 1))
                    .child(Checkbox::new("newsletter").label("Send me the newsletter").checked(self.newsletter).on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.newsletter = *checked;
                        cx.notify();
                    })))
                    .child(Switch::new("dark").checked(self.dark).on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.dark = *on;
                        cx.notify();
                    }))),
            )
            .child(
                CardFooter::new()
                    .child(Button::new("delete").danger().small().icon(Lucide::Trash).label("Delete account"))
                    .child(Button::new("cancel").ghost().label("Cancel").disabled(self.saving))
                    .child(Button::new("save").primary().label("Save").loading(self.saving)),
            );
        div()
            .v_flex()
            .size_full()
            .child(h2("Account"))
            .child(muted("Changes are saved when you press Save.", cx))
            .child(TabBar::new("sections").selected_index(self.tab).children([Tab::new().label("Profile"), Tab::new().label("Billing")]).on_click(cx.listener(|this, index: &usize, _, cx| {
                this.tab = *index;
                cx.notify();
            })))
            .child(div().flex_1().min_h_0().child(h_resizable("split").child(resizable_panel().size(px(360.)).child(details)).child(resizable_panel().child(div().p_4().child("Preview")))))
    }
}
```

`.small()` and friends come from `forge::ui::Sizable`, `.disabled()` from `forge::ui::Disableable`. Import the trait or the method is "not found".

## Mistakes that cost time

- **A `div` needs an id before it can be clicked or scrolled.** `div().id("save").on_click(...)`. Without `.id(...)` the method does not exist. Ids must be unique among siblings; for a list use `("row", index)` with `index` a `usize` or `u64`, not an `i32`.
- **Nothing changes on screen.** `cx.notify()` is missing after a state change.
- **"Method not found" on `.v_flex()`, `.small()`, `.primary()`, `.disabled()`, `cx.theme()`.** The trait is not imported: `StyledExt`, `Sizable`, `ButtonVariants`, `Disableable`, `ActiveTheme`.
- **A column's child will not scroll or pushes the window taller.** The child needs `.flex_1().min_h_0()`.
- **A subscription stops working.** Its `Subscription` was dropped. Store it in the view, or call `.detach()`.
- **Creating entities inside `render`.** Create them once, in the view's constructor, and keep them in the struct.
- **Keyboard shortcuts.** Write `cmd-s` on macOS and `ctrl-s` elsewhere (`forge::app::shortcut("s")` gives the right one). `secondary-s` is not understood.
- **Blocking the UI.** A database query or HTTP call directly in a handler freezes the window. Spawn it.
