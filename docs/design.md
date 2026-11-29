# Design standards

How an Orba app looks and behaves, so that every app made with it feels like the same kind of thing. Each rule here has a piece in `orba::ui` that follows it; use the piece and the rule is kept.

The rules are the ones the desktop platforms publish for their own apps (Apple's Human Interface Guidelines, Microsoft's Fluent guidance, the GNOME guidelines) and the Web Content Accessibility Guidelines for contrast, focus and target size. Where the platforms differ, Orba follows the platform the app is running on: the shortcut key, the menu layout, the order of buttons in a dialog.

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

`segmented` returns the kit's `ButtonGroup` and `select` returns a `Select`; in a toolbar make either smaller with `.small()` (import `orba::ui::Sizable as _`). A `select` is as wide as its text; `.fill()` makes it as wide as the form's text boxes, and `.placeholder("Choose…")` is what it says while nothing is chosen.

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
- Every command of the app is in a menu or registered with `registry.command(..)` so the palette finds it.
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
