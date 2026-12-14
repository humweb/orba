# Views and state

Orba's UI is GPUI Kit, re-exported as `orba::kit` (the toolkit) and `orba::ui` (the components). This guide is the part of it an app needs every day.

```rust
use orba::kit::*;                                   // div, px, Render, Entity, Context, Window, App ...
use orba::ui::{ActiveTheme as _, StyledExt as _};   // cx.theme(), .v_flex() / .h_flex()
```

## A view

A view is a struct holding its state, with a `render` that describes what to draw. `render` runs again whenever the view says it changed.

```rust
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::{ActiveTheme as _, StyledExt as _};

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
| Only sometimes | `.when(condition, |this| this.child(...))` (needs `use orba::kit::prelude::FluentBuilder as _;`) |

Always take colours from `cx.theme()`, never literals: the app has light and dark themes. Useful ones: `background`, `foreground`, `muted`, `muted_foreground`, `border`, `primary`, `accent`, `danger`, `success`, `warning`, `sidebar`, `popover`.

## Text input

An input's state is its own entity. Keep it in the view, and subscribe to hear about it.

```rust
use orba::kit::*;
use orba::ui::input::{Input, InputEvent, InputState};
use orba::ui::{Sizable as _, StyledExt as _};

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
use orba::kit::*;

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
- Anything built on Tokio (HTTP, the database drivers) goes through `orba::ai::on_runtime(future)`.
- When the handler needs the window afterwards (to show a notification, say), use `cx.spawn_in(window, async move |this, cx| ...)` and `this.update_in(cx, |this, window, cx| ...)`.

## Loading something a view shows

When a view loads the thing it shows, and may be asked to load it again before the first answer is back (the user types another search, picks another record, presses Refresh), use a `Loader`. It keeps the value, the error and whether it is busy, uses only the latest answer, and really stops work that is replaced or cancelled.

```rust
use orba::kit::*;
use orba::task::Loader;
use orba::ui::button::Button;
use orba::ui::{Loading, Notice};

struct Customers {
    list: Entity<Loader<Vec<SharedString>>>,
}

impl Customers {
    fn new(cx: &mut Context<Self>) -> Self {
        // The view is redrawn whenever the loader changes.
        let mut this = Self { list: Loader::new(cx) };
        this.search("", cx);
        this
    }

    fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.to_lowercase();
        self.list.update(cx, |list, cx| {
            // Runs off the UI thread. Wrap work that needs Tokio (HTTP,
            // the database drivers) in `orba::ai::on_runtime(..)`.
            list.load(cx, async move {
                let all = ["Ada", "Grace", "Linus"];
                anyhow::Ok(all.into_iter().filter(|name| name.to_lowercase().contains(&query)).map(SharedString::from).collect())
            })
        });
    }
}

impl Render for Customers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.list.read(cx);
        let refresh = Button::new("refresh").label("Refresh").loading(list.is_loading()).on_click(cx.listener(|this, _, _, cx| this.search("", cx)));
        let body = match (list.error(), list.value()) {
            (Some(error), _) => Notice::error("customers-error", error.clone()).title("Could not load customers").into_any_element(),
            // What was loaded stays on screen while it is loaded again.
            (None, Some(names)) => div().children(names.clone()).into_any_element(),
            (None, None) => Loading::new("Loading customers…").into_any_element(),
        };
        div().child(refresh).child(body)
    }
}
```

- `list.cancel(cx)` stops the attempt under way and keeps what was there. Give `Loading` an `on_cancel` that calls it when the wait can be long.
- To do more than draw the result, subscribe: `cx.subscribe(&self.list, |this, _, event: &orba::task::Finished, cx| ..)`. When the handler needs the window (to show a notification, to move focus), use `cx.subscribe_in(&self.list, window, |this, _, event: &orba::task::Finished, window, cx| ..)`.
- A view that keeps what was loaded itself takes it out with `list.update(cx, |list, _| list.take())`, so it is not held twice.
- `list.update(cx, |list, cx| list.fail("..", cx))` puts a loader in its failed state for a failure found before there was work to start.
- A job that does several kinds of thing says which with `start_as("Pulling…", cx, work)`; `job.read(cx).doing()` gives it back for the button or status line.
- In a `cx.subscribe` handler the loader or job arrives as an owned `Entity`; in a `cx.subscribe_in` handler it arrives as `&Entity`. To run something with the window when a job ends, use `subscribe_in` and take the result there with `job.update(cx, |job, _| job.take())`.
- An action that must not be replaced or run twice (saving, importing, sending) is an `orba::task::Job`, not a `Loader`: `job.update(cx, |job, cx| job.start(cx, work))` refuses while one is running, and `job.read(cx).is_running()` is the button's `.loading(..)`.
- `orba::task::Debounce` runs something a moment after the last of a run of events: `self.typed.after(Duration::from_millis(250), cx, |this, cx| this.search(..))` searches once the user stops typing.

## Remembering between runs

Orba remembers the main window's size and place, the page the shell was on and whether its sidebar was hidden. A view remembers more with `orba::memory`: what was open, which tab was showing, how wide a pane was dragged. These are not settings: they are never shown, and are written to disk a moment after the last change.

```rust
use orba::kit::*;
use orba::memory::{self, Split};
use orba::ui::{h_resizable, resizable_panel};

struct Mail {
    split: Split,
    folder: String,
}

impl Mail {
    fn new(cx: &mut Context<Self>) -> Self {
        Self { split: Split::new("mail.split", cx), folder: memory::recall("mail.folder", cx).unwrap_or_else(|| "Inbox".into()) }
    }

    fn open(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.folder = folder.into();
        memory::remember("mail.folder", &self.folder, cx);
        cx.notify();
    }
}

impl Render for Mail {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_resizable("mail-split")
            .with_state(self.split.state())
            // 260 the first time; afterwards wherever it was dragged to.
            .child(resizable_panel().size(self.split.size(0, px(260.))).child(self.folder.clone()))
            .child(resizable_panel().child("Messages"))
    }
}
```

A `Split` reads what was kept when it is made. Views that share one key (one per open tab, say) each start from the last kept size, but one already open does not follow a divider dragged in another.

Something about each of many items (the tab last shown for each request) is kept for only the latest few, so the store does not grow for ever: `memory::remember_for("request.tab", &id, &tab, 200, cx)` and `memory::recall_for("request.tab", &id, cx)`.

`recall` gives `None` the first time, and also when what was kept no longer has the shape asked for, so a newer version of the app can change what it remembers without a migration. Use a `Setting` instead for anything the user chooses on purpose; see [Settings](settings.md).

## Components

`orba::ui` has the components. Each is a builder: `Button::new("id").primary().label("Save")`. The ones used most:

| Component | Path | Notes |
|---|---|---|
| `Button` | `orba::ui::button::{Button, ButtonVariants as _}` | `.primary()`, `.ghost()`, `.danger()`, `.icon(Lucide::Plus)`, `.small()`, `.disabled(bool)`, `.loading(bool)` |
| `Input` | `orba::ui::input::{Input, InputState, InputEvent}` | See above |
| `Checkbox`, `Switch` | `orba::ui::checkbox::Checkbox`, `orba::ui::switch::Switch` | `.checked(bool).on_click(|checked: &bool, window, cx| ...)`; you store the value |
| `Page`, `Section` | `orba::ui::{Page, Section}` | The frame of every page: title, description, actions, content. See [Design standards](design.md) |
| `segmented`, `select` | `orba::ui::{segmented, select}` | One of a few options, or of many, bound to a value |
| Form | `orba::ui::form::{v_form, field}` | `v_form().child(field().label("Name").description("Help").required(true).child(input))` |
| `EmptyState`, `Loading` | `orba::ui::{EmptyState, Loading}` | What a view shows with nothing in it, and while it waits |
| `Notice` | `orba::ui::Notice` | `Notice::error("id", message).title("What failed").action(button)`; also `warning`, `info`, `success`; `.banner()`, `.on_dismiss(..)` |
| Confirming | `orba::dialog::{confirm_delete, confirm_discard, Confirm}` | Ask before destroying something |
| Values over time | `orba::ui::chart::{TimeSeriesChart, Series}` | Lines or filled areas per series, a legend, values written the app's way (`.format(..)`); the value axis ends on a round number, in powers of two for bytes (`.binary()`); `.markers(vec![Marker::new(time, "BackOff: ..")])` marks moments (a dot that tells what happened when hovered); times are local, `.time_label(date_time)` for charts that span days |
| Shares of a whole | `orba::ui::rings::{RingChart, Ring, Part}` | Concentric rings (`Ring::share(used, total, color)`, the first outermost) with `.title`, `.legend(text, color)`, `.warning`; or one ring of parts (`Ring::parts`) with `.center("26")` for a count by status |
| A dashboard's chart | `orba::ui::time_chart::{TimeChart, Line, Dash, Display, Legend}` | Series over a fixed `.window(start, end)`: gaps (`None`) stay gaps, negatives are fine; `.display(Display::Bars)`, `.stacked(true)`, `.y_range(min, max)`, `.thresholds(..)`, `Line::fill(0.2)`, `.dash(Dash::Dashed)`; the legend (`Legend::Bottom`/`Right`, `.legend_columns(..)` for a table of `Line::values`) hides a series or shows one alone; `.on_zoom(start, end)` from dragging across, `.on_zoom_out` on double-click, `.on_open(index)` for clicking a line that `Line::opens(..)` something; `.crosshair(time)` with `.on_hover(time)` shares one crosshair between charts |
| One figure | `orba::ui::figures::{Gauge, StatTile, StatColor, Sparkline, Bars, Bar}` | `Gauge::new(id, share, "72%")` is a 240° arc; `StatTile` one big number with `.name`, `.color(c, StatColor::Value \| Background)` and `.sparkline(values)`; `Bars` compares values (`.upright(true)`, `.on_open(index)`) |
| Panels on a grid | `orba::ui::panel_grid::{PanelGrid, Cell, settle}` | `PanelGrid::new(id, cells, panels)` lays panels on 24 columns of 30px rows; `.editable(true)` lets the top strip move a panel and its corner resize it, the others making room (`settle`), and `.on_change(cells)` gets the layout when the pointer is let go |
| Choosing values from a list | `orba::ui::picker::{Picker, PickOption, Picked}` | A button with a label and what is chosen; `.multiple(true)` gives each option a checkbox and an "Only", `.allow_all(true)` an "All" (`.on_toggle`, `.on_only`, `.on_all`); otherwise `.on_choose` picks one and closes; `.loading(true)` and `.error(..)` say why there are no options; more than eight can be filtered |
| A status or a label | `orba::ui::{pill, chip}` | `pill` tints a short status with its `Tone`; `chip` is a quiet `key=value` or tag |
| A form in a dialog | `orba::dialog::{Form, Submit}` | The app's own form view; submitting returns `Done`, `Invalid(why)` or `Later(task)`, and the dialog closes only once it worked |
| Asking for one value | `orba::dialog::Prompt` | A count, a name: one text box, an optional check, Enter submits |
| `Card` | `orba::ui::{Card, CardHeader, CardTitle, CardContent, CardFooter}` | A bordered panel |
| Headings | `orba::ui::typography::{h1, h2, h3, p, muted}` | `muted("text", cx)` |
| `TabBar`, `Tab` | `orba::ui::tab::{Tab, TabBar}` | `.selected_index(n).on_click(cx.listener(|this, index: &usize, _, cx| ...))` |
| `DescriptionList` | `orba::ui::description_list::DescriptionList` | Label and value pairs |
| Split panes | `orba::ui::{h_resizable, v_resizable, resizable_panel}` | `h_resizable("id").child(resizable_panel().size(px(240.)).child(a)).child(resizable_panel().child(b))` |
| `Badge`, `Progress`, `Tag`, `Tooltip`, `Dialog`, `Sheet`, `Select`, `Slider`, `Accordion` | `orba::ui::<name>::...` | Each is under `orba::ui::<name>`. If you need one and no guide shows its use, say so rather than guess its methods |

A screen that uses several of them:

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::checkbox::Checkbox;
use orba::ui::description_list::DescriptionList;
use orba::ui::switch::Switch;
use orba::ui::tab::{Tab, TabBar};
use orba::ui::typography::{h2, muted};
use orba::ui::{Card, CardContent, CardFooter, CardHeader, CardTitle, Disableable as _, Sizable as _, StyledExt as _, h_resizable, resizable_panel};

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

`.small()` and friends come from `orba::ui::Sizable`, `.disabled()` from `orba::ui::Disableable`. Import the trait or the method is "not found".

## Mistakes that cost time

- **A `div` needs an id before it can be clicked or scrolled.** `div().id("save").on_click(...)`. Without `.id(...)` the method does not exist. Ids must be unique among siblings; for a list use `("row", index)` with `index` a `usize` or `u64`, not an `i32`.
- **Nothing changes on screen.** `cx.notify()` is missing after a state change.
- **"Method not found" on `.v_flex()`, `.small()`, `.primary()`, `.disabled()`, `cx.theme()`.** The trait is not imported: `StyledExt`, `Sizable`, `ButtonVariants`, `Disableable`, `ActiveTheme`.
- **A column's child will not scroll or pushes the window taller.** The child needs `.flex_1().min_h_0()`.
- **A subscription stops working.** Its `Subscription` was dropped. Store it in the view, or call `.detach()`.
- **Creating entities inside `render`.** Create them once, in the view's constructor, and keep them in the struct.
- **Keyboard shortcuts.** `cx.bind_keys([orba::app::bind("cmd-s", Save, Some("Editor"))])` is Cmd-S on macOS and Ctrl-S elsewhere. `KeyBinding::new` wants text that lives for the whole program, so a `format!` will not compile there. `secondary-s` is not understood.
- **Blocking the UI.** A database query or HTTP call directly in a handler freezes the window. Spawn it.
