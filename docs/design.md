# Design standards

How an Orba app looks and behaves, so that every app made with it feels like the same kind of thing. Each rule here has a piece in `orba::ui` that follows it; use the piece and the rule is kept.

The rules are the ones the desktop platforms publish for their own apps (Apple's Human Interface Guidelines, Microsoft's Fluent guidance, the GNOME guidelines) and the Web Content Accessibility Guidelines for contrast, focus and target size. Where the platforms differ, Orba follows the platform the app is running on: the shortcut key, the menu layout, the order of buttons in a dialog.

Underneath are GPUI Kit's own [design guides](https://gpui-kit.com/docs/design-guides/) and [coding guides](https://gpui-kit.com/docs/coding-guides/), which Orba's pieces follow and an app should too. What they say that matters most in an app:

- **The arrow cursor for controls.** Buttons, rows, tabs and menu items keep the ordinary arrow; the pointing hand is for links to things outside the app. Do not add `cursor_pointer()`.
- **Selection is shown on the item itself**: its fill, stronger text, a heavier weight. Not a bar or border on one edge.
- **A `Button` for a command, even a quiet one** (`ghost`, `outline`). A link look is only for a web address, a document or an email.
- **Sizes in rems, not pixels.** `p_2()`, `gap_3()`, `text_sm()`, `orba::ui::space` and `height` follow the interface size; `px(..)` does not. Pixels are for one-pixel lines and other physical edges, and say why.
- **Long collections build only what is in view**: `TreeView`, `DataGrid`, `LogView` and `uniform_list` do; a column of a thousand `div`s does not.
- **Element ids come from what the row is**, not its place in a list that can be sorted or filtered, and never from text that is translated.
- **`render` only describes.** No file reads, queries, `cx.notify()` or new entities in it; `orba doctor` flags the slow calls.
- **Keep subscriptions and tasks on their owner** (`_subscriptions: Vec<Subscription>`, a `Task` field) rather than `detach()`ing ones that repeat; dropping the owner then stops them.

`examples/patterns` in the Orba repository is an app built only from these pieces. Run it with `cargo run -p patterns` to see each pattern, in English and Spanish.

## The rules in one page

1. **One page, one job.** A page has a title, one line saying what it is for, and at most one primary button.
2. **Measure with the scale.** Gaps and padding come from `orba::ui::space` or the kit's named steps (`gap_2`, `p_4`: each step is 4 pixels, so they are the same scale), never from a size made up in a view such as `px(13.)`.
3. **Colour comes from the theme and means something.** Red is failure or destruction, green is success, amber needs attention. Never colour alone: a word or an icon goes with it.
4. **Forms are one column, labels above.** Help is under the field. An error is under the field it is about, says what is wrong and how to put it right, and appears after the user has tried, not while they type.
5. **Settings apply at once.** No Save button, except where saving can fail or handles a secret.
6. **A view always shows something.** Nothing yet: say so and offer the way to start. Waiting: say for what, and offer Cancel if it can take long. Failed: say what failed and what to do.
7. **Ask before destroying, and only then.** A dialog names the thing and its button names the action. If it can be undone, do it and offer Undo instead.
8. **Everything works from the keyboard.** Every control can be reached with Tab and shows where focus is. Every command is in a menu or the command palette with its shortcut.
9. **Words are plain and consistent.** Sentence case. A button is a verb ("Save", "Delete contact"). The same thing has the same name everywhere.
10. **All text comes from the catalogue**, so the app can be translated. See [Languages](localization.md).

## A page

`Page` gives every page the same header, padding and scrolling.

```rust
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::{Page, Section, Stat, Tone, space};

struct Backups;

impl Render for Backups {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Page::new("Backups")
            .description("Copies of your data, kept on this computer.")
            // Secondary actions first; the main one last, and the only primary button.
            .action(Button::new("restore").label("Restore…"))
            .action(Button::new("backup-now").primary().label("Back up now"))
            .child(div().flex().gap(space::XXL).child(Stat::new("Copies", "14")).child(Stat::new("Last copy", "Today").tone(Tone::Success)))
            .child(Section::new("Schedule").description("When copies are made.").child("Every night at 2:00"))
    }
}
```

- `.mark(element)` puts an icon, an avatar or a record's mark beside the title.
- `.footer(element)` keeps a row at the foot of the page while the content scrolls. Put a long form's buttons there, so Save is never out of sight.
- `.narrow()` keeps the content to a readable width. Use it for forms, settings and text.
- `.fill()` gives the content all the height and does not scroll it. Use it for a page that is a table, an editor or a split view, which scroll themselves.
- A label that ends in `…` opens something that asks for more before acting ("Restore…"). One that acts at once has none.

## Spacing and size

| Use | Constant | Pixels |
|---|---|---|
| Icon to its label; inside a compact control | `space::XS` | 4 |
| Controls in a row; a label to its field | `space::SM` | 8 |
| Field to field in a form | `space::MD` | 12 |
| Padding inside a panel or card | `space::LG` | 16 |
| Padding around a page; section to section | `space::XL` | 24 |
| Between the major parts of a page | `space::XXL` | 32 |

`orba::ui::width` has `FORM` (560), `READING` (760), `SIDE_PANEL` (260) and `LABEL` (140). `orba::ui::height` has `BAR` (36, a toolbar or tab strip) and `STATUS` (26).

Rows of lists and tables do not use these: they follow the density the user chose. Draw them with `orba::density::spacing(cx)`; see [The app shell](app-shell.md).

Every size here grows with the user's interface size: `space` and `height` are in rems. See [The app shell](app-shell.md#interface-size).

Text sizes are the kit's: `text_xl` for a page title, `text_sm` semibold for a section title, `text_sm` for body and labels, `text_xs` for captions. Monospace only for code, ids and data the user may copy.

## Colour and state

Colours come from `cx.theme()`, so every view follows light, dark and the app's own theme. For what a state means, use `Tone`:

| Tone | Means | Use for |
|---|---|---|
| `Tone::Neutral` | Nothing to remark on | Counts, labels |
| `Tone::Info` | Worth knowing | Notes, hints |
| `Tone::Success` | It worked; it is healthy | Passed, connected, saved |
| `Tone::Warning` | Works, but needs attention | Out of date, nearly full |
| `Tone::Danger` | Failed, or will destroy | Errors, delete |

`tone.color(cx)` is the colour and `tone.tint(cx)` a faint fill of it for a box behind text in that colour. `dot(tone, cx)` is the small round mark for "connected" or "failing"; put the word beside it. For a label on a tinted background use the kit's `Tag` (`Tag::success()`, `Tag::danger()` and so on).

Text on its background must have a contrast of at least 4.5 to 1; the built-in themes do. Check an app's own theme at both ends, and do not put `muted_foreground` text on a tint.

## Forms

One column. The label is above the field, help below it in small muted text, and a red line under the field when it is wrong. Required fields are marked. The primary button is at the start of the form's foot, under the fields it submits.

```rust
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::form::{field, v_form};
use orba::ui::input::{Input, InputState};
use orba::ui::{ActiveTheme as _, Page, Section, StyledExt as _, segmented, select, space, width};

#[derive(Clone, Copy, PartialEq)]
enum Kind { Person, Company }

struct Contact {
    name: Entity<InputState>,
    kind: Kind,
    region: String,
    /// Errors show once the user has pressed Save, not before.
    tried: bool,
}

impl Render for Contact {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = self.tried && self.name.read(cx).value().trim().is_empty();
        let regions = [("eu", "Europe"), ("na", "North America"), ("as", "Asia")].map(|(code, name)| (code.to_string(), name));
        let form = v_form()
            .child(field().label("Name").required(true).child(
                div().v_flex().gap(space::XS).child(Input::new(&self.name)).children(missing.then(|| div().text_sm().text_color(cx.theme().danger).child("Enter a name."))),
            ))
            // Two to five options: all of them visible.
            .child(field().label("Kind").child(segmented("kind", [(Kind::Person, "Person"), (Kind::Company, "Company")], &self.kind, cx.listener(|this, kind: &Kind, _, cx| {
                this.kind = *kind;
                cx.notify();
            }))))
            // More than five, or little room: a dropdown.
            .child(field().label("Region").description("Where replies are sent from.").child(select("region", regions, &self.region, cx.listener(|this, region: &String, _, cx| {
                this.region = region.clone();
                cx.notify();
            }))));
        Page::new("Contact").narrow().child(
            Section::new("Details").child(div().max_w(width::FORM).child(form)).child(div().flex().child(Button::new("save").primary().label("Save contact").on_click(cx.listener(|this, _, _, cx| {
                this.tried = true;
                cx.notify();
            })))),
        )
    }
}
```

Which control:

| The user is choosing | Use |
|---|---|
| On or off, applied at once | `Switch` |
| On or off, as part of a form that is submitted | `Checkbox` |
| One of two to five | `segmented` |
| One of more than five | `select` |
| A number in a range | `Slider`, or a number input when the exact value matters |
| Text | `Input`; give it a placeholder that is an example, not the label again |

Two short fields that belong together (a host and its port, a first and last name) may share a row: `v_form().columns(3)` with `field().col_span(2)` on the wider one. Every other field then needs `.col_span(3)` to keep a row to itself.

A switch carries its own label when it is not in a `field`: `Switch::new("notify").label("Keep me posted")`. So does `Checkbox`.

`segmented` returns the kit's `ButtonGroup` and `select` returns a `Select`; in a toolbar make either smaller with `.small()` (import `orba::ui::Sizable as _`). A `select` is as wide as its text; `.fill()` makes it as wide as the form's text boxes, and `.placeholder("Choose…")` is what it says while nothing is chosen. Its list grows to fit the options, up to 640px; an option longer than that ends in "…" (its full text stays its name for a test or a screen reader). `.disabled(true)` shows the choice without opening, while choosing makes no sense (a time range for a source that only keeps the present). A long list (roles, time zones, namespaces) takes `.searchable(true)`: a search box over the options narrows them as you type, and Up, Down and Enter choose; groups, marks and extra items are left out of it, and a test types and presses Enter rather than clicking an option.

A dense editor with many short fields (an inspector, a side panel) may put labels beside fields instead: `h_form().label_width(orba::ui::width::LABEL)` in place of `v_form()`. Keep one way per form.

An error message says what is wrong and what to do: "Enter a name.", "This does not look like an email address." Not "Invalid input", and not blame.

## Settings

Settings are a page of the shell with a menu of pages at the side and a search box. Each page has groups, and each row has its name and one line of help on the left and its control on the right. Orba supplies General, Model and Appearance; an app adds its own. See [Settings](settings.md).

- A change takes effect and is saved as it is made. There is no Save button and nothing to forget.
- Every setting has a default that suits most people, and can be reset to it.
- A row's name says what it does when on ("Save as you type"), not the feature's internal name.
- Put a few stray preferences on General. Give a part of the app its own page once it has four or more.
- Only what the user would want to change is a setting. A choice the app can make well by itself is not.

## Nothing, waiting, failed

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::{EmptyState, Loading, Notice};

/// What a list is doing.
enum Projects {
    Loading,
    Failed(SharedString),
    Loaded(Vec<SharedString>),
}

fn projects(state: &Projects) -> AnyElement {
    match state {
        // Say what is being waited for; offer Cancel if it can be long.
        Projects::Loading => Loading::new("Loading projects…").into_any_element(),
        // Say what failed and what to do about it.
        Projects::Failed(error) => Notice::error("projects-error", error.clone()).title("Could not load projects").into_any_element(),
        // Say what will be here, and offer the way to start.
        Projects::Loaded(list) if list.is_empty() => EmptyState::new(Lucide::FolderOpen, "No projects yet")
            .description("Projects you create are kept on this computer.")
            .action(Button::new("new").primary().label("New project"))
            .into_any_element(),
        Projects::Loaded(list) => div().children(list.clone()).into_any_element(),
    }
}
```

Where a message goes:

| The message | Goes |
|---|---|
| Is about one field | Under the field |
| Is about the view and stays true until fixed (not connected, out of date) | A `Notice` at the top of the view, with the button that puts it right |
| Reports something that just happened and needs no answer (saved, copied) | A notification: `orba::notify::success` |
| Must be answered before going on | A dialog |

A `Notice` can carry what puts it right, and be closed:

```rust
use orba::kit::*;
use orba::ui::button::Button;
use orba::ui::Notice;

fn offline() -> impl IntoElement {
    Notice::error("offline", "Check the address in Settings, then try again.")
        .title("Could not reach the server")
        .action(Button::new("retry").label("Try again"))
        // The view clears the error it was showing.
        .on_dismiss(|_, _, _| {})
}
```

`.banner()` draws it edge to edge, for the very top of a view or under a toolbar. Children go under the message: `Notice::warning(..).children(skipped_lines)` for a list of what was skipped. A long list needs a box of its own that scrolls: `div().id("skipped").max_h(px(120.)).overflow_y_scroll().children(lines)`. `Notice::warning`, `info` and `success` are the other tones.

Use `orba::ui::error_text(&error)` to turn an `anyhow::Error` into the line to show.

## An editor-like page

An app where things are listed at the side and opened in tabs (an API client, a database tool, a notes app) is put together from these. `examples/patterns` in the Orba repository has them on one page, Workbench.

| Part | Piece | What it does |
|---|---|---|
| The list at the side | `TreeState`, `TreeItem`, `TreeView` | Folders that open and close, a selection, a filter that keeps a match's folders open, rows at the user's density, a menu on right-click, rows dragged onto folders (`.on_move(can_drag, |row, folder, window, cx| ..)`). `TreeState::new().remembered("key", cx)` keeps what was open |
| Open documents | `Tabs<K>`, `TabStrip`, `TabLabel` | `Tabs` keeps which are open and which shows (opening one already open shows it; closing the one showing shows its neighbour). `TabStrip` draws them with a mark for unsaved changes, a close button, and Close others and Close all on right-click. `Tabs::recall` and `remember` bring them back next time |
| A panel under the page | `Drawer` | A console, a log, details. The user drags its height, which is kept through a `Split`; `.height(px(340.))` is how tall it opens until then (220 px unless set). It slides open and closed (`DRAWER_SLIDE`, at once when the system asks for less motion) |
| A panel beside the page | `Drawer::beside(width)` | The details of what is chosen in a list. The user drags its width, kept the same way. `.close_on_click_outside(showing)` closes it on a click on the page, unless the click opened something else in it (`showing` says what it shows); a drag leaves it open |
| Facts about something | `PropertyList` | A label and a read-only value per row, a line between rows, an optional title |
| A secret's value | `SecretValue`, `Hidden` | Dots and its size until revealed; reveal/hide and copy buttons. `Hidden` never prints its value with `{:?}` |
| Text to select and copy | `ReadingOrder` | Numbers the selectable text a view draws, so a selection copies in reading order (see the app shell guide) |
| A row in a sidebar section | `orba::shell::SidebarItem` | Icon or avatar with a status dot, name, current mark, a button under the pointer; icon only when collapsed |
| The foot of the page | `orba::ui::status_bar::StatusBar` | `.left(element)` and `.right(element)`: a ghost `select`, counts, small buttons |
| A table of keys and values | `Pairs`, `Pair` | Headers, variables, tags. Rows can be switched off or marked secret; an empty row is always last |
| The text boxes of a form | `Fields`, `Entry` | Made in one go, read and filled by name; `FieldsEvent::Changed(name)` for a change in any, `Submitted(name)` for Enter in any |

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::ui::{EmptyState, TabLabel, TabStrip, Tabs, TreeItem, TreeState, TreeView};

struct Notes {
    tree: TreeState,
    tabs: Tabs<String>,
}

impl Notes {
    fn new(cx: &mut Context<Self>) -> Self {
        // Open folders and open tabs come back the next time.
        Self { tree: TreeState::new().remembered("notes.tree", cx), tabs: Tabs::recall("notes.tabs", cx) }
    }
}

impl Render for Notes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [TreeItem::new("work", "Work").children([TreeItem::new("work/plan", "Plan").icon(Lucide::FileText)])];
        let tree = TreeView::new("notes", self.tree.rows(&items), self.tabs.active().map(|open| open.clone().into()))
            .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
                this.tree.toggle(id.clone());
                this.tree.remember(cx);
                cx.notify();
            }))
            .on_select(cx.listener(|this, id: &SharedString, _, cx| {
                // A note, not a folder: open it, or show the tab it has.
                if id.contains('/') {
                    this.tabs.open(id.to_string());
                    this.tabs.remember("notes.tabs", cx);
                }
                cx.notify();
            }));
        let strip = TabStrip::new("notes-tabs", self.tabs.keys().iter().map(|id| TabLabel::new(id.clone())), self.tabs.active_index())
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                this.tabs.select(*index);
                cx.notify();
            }))
            // The view decides whether a tab may close; here any may.
            .on_close(cx.listener(|this, index: &usize, _, cx| {
                this.tabs.close(*index);
                this.tabs.remember("notes.tabs", cx);
                cx.notify();
            }));
        let body = match self.tabs.active() {
            Some(open) => div().child(open.clone()).into_any_element(),
            None => EmptyState::new(Lucide::FileText, "Nothing open").description("Choose a note to open it here.").into_any_element(),
        };
        div().size_full().flex().child(div().w_64().child(tree)).child(div().flex_1().child(strip).child(body))
    }
}
```

- A tree's ids must stay the same while the thing is the same (a record's id, a path): they are what is selected, remembered and reported. Keep the app's own data for each row in a map by that id.
- A tab with unsaved work: mark it with `TabLabel::unsaved(true)`, and in `on_close` ask first with `orba::dialog::confirm_discard`.
- When a document is deleted, close its tab: `tabs.close_where(|_, id| !still_exists(id))`. Do the same to what `Tabs::recall` returns.
- A filter box above a tree: an `Input` whose changes call `tree.set_filter(text)`. `TreeState::filter_labels_only()` stops it looking at detail text, and `TreeItem::closed_while_filtering()` leaves a folder shut that is itself the thing looked for, and `TreeItem::heading()` makes a folder that is only a heading ("Tables") show for what matches inside it, never for its own name.
- A folder that is itself something to open (a table with its columns): `TreeView::toggle_on_click(false)` leaves opening and closing to the chevron, and a click on the row only selects.
- A tree builds only the rows in view, so thousands scroll smoothly. Give it a box with a height (`div().flex_1().min_h_0().child(tree)`) and it fills the box and scrolls itself; in a box whose height follows its content it is as tall as its rows. To bring a row into view, keep a `UniformListScrollHandle`, pass it with `TreeView::track_scroll`, and call `scroll_to_item(index, ScrollStrategy::Center)`.
- `TreeState::new().remembered("key", cx).open_at_first(["users"])` opens folders the first time only; afterwards the user's own choice stands, including having closed them. `TreeItem::icons(closed, open)` gives a folder two icons.
- `TreeItem::badge("GET", Some(color))` and `TabLabel::badge(..)` put a few letters in the code font before the label, in place of an icon: an HTTP method, a column's type. The filter does not look at them.
- `tabs.open_at_end(key)` puts a new tab after the others instead of beside the one showing. `TabLabel::accent(color)` draws a line of that colour along the showing tab.
- Things remembered per record (`"workspace.tabs.<id>"`) are forgotten with `orba::memory::forget(key, cx)` when the record is deleted.

### Groups of tabs and tool windows, as an IDE has

For an app the user works in all day, `EditorArea` and `ToolWindows` give the layout JetBrains' IDEs have. `examples/patterns` has both on its IDE page.

**The tab menu.** A `TabStrip` given `.on_command(..)` offers, on right-click: Close, Close Other Tabs, Close All Tabs, Close Unmodified Tabs, Close Tabs to the Left, Close Tabs to the Right, Pin Tab (or Unpin Tab), with `.copy_path()` Copy Path, and with `.splits()` Split Right, Split and Move Right, Split Down, Split and Move Down. It also lists every tab in a menu at its end, and its tabs can be dragged to another place or onto another strip. Each request arrives as a `TabCommand`; `Tabs::apply` does it, leaving pinned tabs alone and asking the view's own rule before closing any tab:

```rust
use orba::kit::*;
use orba::ui::{TabCommand, TabLabel, TabStrip, Tabs};

struct Docs {
    tabs: Tabs<String>,
    unsaved: Vec<String>,
}

impl Render for Docs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels = self.tabs.keys().iter().enumerate().map(|(index, name)| TabLabel::new(name.clone()).pinned(self.tabs.is_pinned(index)).unsaved(self.unsaved.contains(name)));
        TabStrip::new("docs", labels, self.tabs.active_index()).copy_path().on_command(cx.listener(|this, command: &TabCommand, _, cx| {
            if let TabCommand::CopyPath(index) = command {
                let path = this.tabs.keys()[*index].clone();
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }
            let unsaved = this.unsaved.clone();
            // A tab with unsaved work is never closed by the menu; Close
            // Unmodified Tabs leaves those with changes.
            this.tabs.apply(command, |name| !unsaved.contains(name), |name| unsaved.contains(name));
            cx.notify();
        }))
    }
}
```

**Groups of tabs.** `EditorArea<K>` holds groups of tabs the user splits right or down, as in an IDE. `area.element(label, body, empty, on_command, copy_path, window, cx)` draws them, and `area.apply(group, command, may_close, modified)` does what any group's strip asks: the splits, a tab dragged from one group to another, and a tab dropped by a group's right or bottom edge, which opens a new group there. A group whose last tab closes goes away. `area.open(key)` opens in the group worked in last, or shows the tab where it already is. Inside the area Cmd-W (Ctrl-W off macOS) closes the tab showing instead of the window. `EditorArea::recall` and `remember` keep the groups, their tabs, which are pinned and the sizes of the splits between runs.

- `EditorArea::new(id).one_place_each()` shows each document in one group at a time: a split moves the tab and the menu offers only Split and Move. Use it when a document's view holds state of its own (inputs, an editor) and so can be drawn in one place only.
- `area.open_at_end(key)` puts a new tab after the others. `EditorArea::recall` also brings back tabs kept by `Tabs::remember` under the same key, as the first group. `EditorArea::forget(key, cx)` forgets an area and its split sizes, for a record the user deleted. `TabLabel::no_path()` leaves Copy Path out for a tab with nothing to copy.
- `area.open_keys()` lists every open document once; `area.select(group, index)` and `area.set_pinned(group, index, pinned)` set what the user would.

A view with tabs of its own, outside an `EditorArea`, gets the same Cmd-W by setting `.key_context(orba::ui::TABS_CONTEXT)` on an element that holds the keyboard and handling `orba::app::CloseTab`; `TabStrip::close_shortcut()` shows the shortcut beside Close.

The list of all tabs at the end of a strip shows once the tabs run past its end, and the strip scrolls the tab showing into sight.

**Tool windows.** `ToolWindows` puts tool windows (a project tree, a terminal, problems) at the left, right and bottom around the main content, each with a button on the strip at the window's edge:

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::ui::{Side, ToolWindow, ToolWindows};

struct Note(&'static str);

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.0)
    }
}

fn ide(window: &mut Window, cx: &mut App) -> Entity<ToolWindows> {
    let editor = cx.new(|_| Note("The documents"));
    cx.new(|cx| {
        ToolWindows::new("ide", cx)
            .tool(ToolWindow::new("project", "Project", Lucide::FolderTree, Side::Left, |_, _| Note("Files")).open_at_first())
            .tool(ToolWindow::new("terminal", "Terminal", Lucide::SquareTerminal, Side::Bottom, |_, _| Note("$")))
            .center(editor)
    })
}
```

- A tool window's button opens it, or hides it if it is showing. Each side (left, right, bottom, top) has two places, upper and lower or left and right, so two tool windows can show on one side: `Place::second(Side::Left)` is the lower half of the left. Its view is made the first time it opens, and kept.
- Right-clicking the button, or the menu in its header, moves it to any of the eight places, floats it in a window of its own (with a Dock button to bring it back), or hides it. Dragging the button onto another part of a strip moves it too: the left strip holds the left side's places at its top and the bottom's at its foot, the right strip the right side's and the top's.
- Each side's edge can be dragged to resize it.
- Where each tool window is, which are open or floating and how big each side is are kept between runs.
- `ToolWindow::of_view(id, title, icon, place, view)` shows a view the app already has; `.actions(|window, cx| vec![..])` puts buttons (Clear, Refresh) in the tool window's header. `tools.recalled()` is false the first time the app shows its tool windows.
- `tools.toggle(id, cx)`, `show`, `hide`, `hide_all`, `move_to(id, place, cx)`, `float(id, window, cx)` and `dock(id, cx)` do the same from code: give a tool window a shortcut with a `MenuCommand` whose action calls `toggle`.

### Options with a mark, a group or switched off

A pair `(value, "Text")` is the plain option for `segmented` and `select`. `Choice` says more:

```rust
use orba::kit::*;
use orba::ui::{Choice, Tone, select};

struct Bar {
    environment: &'static str,
}

impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = [
            // A coloured mark beside the words.
            Choice::new("dev", "Development").tone(Tone::Success).group("Safe"),
            Choice::new("prod", "Production").tone(Tone::Danger).group("Careful"),
            // Shown, but cannot be chosen.
            Choice::new("old", "Retired").disabled(true).group("Careful"),
        ];
        select("environment", options, &self.environment, cx.listener(|this, chosen: &&'static str, _, cx| {
            this.environment = chosen;
            cx.notify();
        }))
        // No outline, for a status bar or toolbar.
        .ghost()
        // Under a line: something other than choosing.
        .item("Manage environments…", cx.listener(|_, _, _, _| {}))
    }
}
```

## Asking first

```rust
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};

fn delete_button(name: SharedString) -> impl IntoElement {
    Button::new("delete").danger().label("Delete project").on_click(move |_, window, cx| {
        orba::dialog::confirm_delete(name.clone(), window, cx, |_window, _cx| {
            // Delete it here.
        });
    })
}
```

- The title names the thing ("Delete Quarterly report?"), the body says what is lost, and the button is the action's verb. Never "Are you sure?" with "Yes" and "No".
- Escape and clicking away cancel.
- `confirm_discard` asks before throwing away unsaved edits.
- When more is lost than the thing named, say so: `Confirm::new("Delete Staging?").body("Its saved queries and its password are deleted too.").confirm_label("Delete").destructive().show(window, cx, |window, cx| ..)`. `cancel_label` changes the other button.
- Destructive buttons are apart from the others and drawn with `.danger()`.
- Do not ask about what can be undone. Do it, and offer Undo.

## Keyboard

- Bind keys with `cx.bind_keys([orba::app::bind("cmd-s", Save, None)])`: Cmd on macOS, Ctrl elsewhere. Use `orba::format::shortcut("cmd-s")` for the text shown in a hint: `⌘S` or `Ctrl+S`.
- Keep the shortcuts people know: S saves, Z undoes, F finds, N makes a new one, W closes, comma opens settings, K opens the command palette.
- Say each command once, with `registry.menu_command(MenuCommand::new("notes.new", "New note", NewNote).keys("cmd-n").menu("File"))`: it is then in the menu, on its shortcut and in the command palette, and `orba::app::hint("notes.new", cx)` is the shortcut's text for a tooltip. See [The app shell](app-shell.md).
- Enter submits a form or a dialog's main button; Escape cancels.
- Controls from `orba::ui` can be reached with Tab and show a focus ring. A clickable `div` cannot: use a `Button`.

## Words

- Sentence case: "Save contact", not "Save Contact". Menu items are the exception on macOS, where the platform uses title case; Orba's own menus follow it.
- Name an action by its verb and, if it is not obvious, its object: "Delete contact".
- Say what happened, then what to do: "Could not reach the server. Check the address in Settings."
- No "please", no "sorry", no exclamation marks, no "successfully".
- Numbers of things use `locale::plural`, sizes `format::bytes`, times `format::duration` and `format::ago`, so they read correctly in every language.

## Files

`orba::files::save_as`, `save_with`, `pick_file`, `pick_files`, `pick_folder` and `pick_new_file` open the system's own dialog, do the reading and writing off the UI thread, and tell the user how it went.

```rust,no_run
# use orba::kit::*;
# fn export(rows: Vec<String>, window: &mut Window, cx: &mut App) {
orba::files::save_as("report.csv", move || rows.join("\n"), window, cx);
# }
```

- `save_with(name, window, cx, |path| ..)` hands the chosen path to the code that writes, which may fail and returns what to tell the user. Use it when what is written depends on the name, such as its extension.
- `pick_new_file` asks where a file the app will make later should go.
- `pick_file_to("Import", ..)`, `pick_files_to` and `pick_folder_to` put that word on the dialog's button.
- `write_atomically(path, bytes)` replaces a file whole, so a reader never sees it half written.
- `orba::files::watch(path, cx, |changed, cx| ..)` tells the app when a file or anything in a folder changes on disk, once things have been quiet for a moment. Keep what it returns for as long as the watching should go on.
