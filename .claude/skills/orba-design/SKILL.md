---
name: orba-design
description: Make an Orba app's screens consistent and professional: page layout, forms, settings pages and the app's own preferences, empty/loading/error states, confirmation dialogs, spacing and colour, wording, and translating the app into other languages. Use when building or restyling any page, adding a setting, or adding a language.
---

# Design, settings and languages

Read `docs/design.md` before building a page. It has the ten rules, the spacing table, which control to use for which choice, and where each kind of message goes. `docs/settings.md` covers preferences and settings pages; `docs/localization.md` covers languages.

## Build pages from the shared pieces

Do not lay a page out by hand with `div().p_6()` and a title. Use these, from `orba::ui`:

| Need | Use |
|---|---|
| A page with a title, description and actions | `Page::new(title).description(..).action(button).child(..)`; `.narrow()` for forms and text, `.fill()` for a table or editor |
| A titled group on a page | `Section::new(title).description(..).child(..)` |
| A form | `form::v_form().child(form::field().label(..).description(..).required(true).child(input))` |
| One of two to five options | `segmented(id, options, &current, on_change)` |
| One of many options | `select(id, options, &current, on_change)` |
| Nothing to show yet | `EmptyState::new(icon, title).description(..).action(button)` |
| Waiting | `Loading::new("Connecting…").on_cancel(..)` |
| A problem with the view | `Notice::error(id, message).title(..).action(button)`, also `warning`, `info`, `success`; `.banner()`, `.on_dismiss(..)` |
| Something just happened | `orba::notify::success(message, window, cx)` |
| Ask before destroying | `orba::dialog::confirm_delete(name, window, cx, \|window, cx\| ..)` |
| A form in a dialog | `orba::dialog::Form::new("New note").confirm_label("Create").show(form_view, window, cx, \|form, window, cx\| Submit::Done)`; `Submit::Invalid(why)` keeps it open, `Submit::Later(task)` waits |
| Ask for one value | `orba::dialog::Prompt::new("Scale web").value("2").check(..).show(window, cx, \|text, window, cx\| ..)` |
| A figure with a caption | `Stat::new(label, value).tone(Tone::Success)` |
| The app's colours, fonts, corner rounding | A theme (`docs/themes.md`); a view never picks a colour of its own |
| A status colour | `Tone::Danger.color(cx)`, `dot(Tone::Success, cx)`, `tag::Tag::success()` |
| A short status, a label | `pill("Running", Tone::Success, cx)`; `chip("app=web", cx)` for a neutral `key=value` or tag |
| A list at the side with folders | `TreeState` + `TreeItem` + `TreeView` (filter, remembered expansion, right-click menu) |
| Documents in tabs | `Tabs<K>` (which are open, which shows) + `TabStrip` + `TabLabel::unsaved` |
| The tab menu (close others/unmodified/left/right, pin, copy path, split) | `TabStrip::on_command` + `Tabs::apply`; `.copy_path()`, `.splits()` |
| Groups of tabs split right or down | `EditorArea<K>`: `element(..)`, `apply(group, command, ..)` |
| Tool windows at the edges, movable and hideable | `ToolWindows::new(key, cx).tool(ToolWindow::new(id, title, icon, Side::Left, build)).center(view)` |
| A panel under the page; the foot of the page | `Drawer`; `status_bar::StatusBar::new().left(..).right(..)` |
| A table of keys and values | `Pairs` (entity) with `Pair`; emits `PairsChanged` |
| Many text boxes in one form | `Fields::new(window, cx, [Entry::text("host"), Entry::secret("password")])`: `input("host")`, `get`, `fill`, `FieldsEvent::Submitted(name)` on Enter |
| An option with a colour, icon, group or switched off | `Choice::new(value, "Text").tone(Tone::Danger).group("..").disabled(true)` in `segmented` or `select`; `select(..).ghost().item("Manage…", ..)` |
| A command in the menu, on a shortcut and in the palette | `registry.menu_command(MenuCommand::new(id, "Title", Action).keys("cmd-n").menu("File"))`; `orba::app::hint(id, cx)` |
| A date, a time, "in 5 minutes", a fixed-unit duration | `orba::format::{date, time, date_time, until, duration_in}` |
| A secret that belongs to a record | `orba::data::RecordSecrets` (see `docs/data.md`) |
| Sizes that grow with the interface size | rems, `space::*`, `height::*`, `density::spacing(cx)`; a fixed pixel size × `orba::scale::factor(cx)` |
| Sizes of Orba's own parts (sidebar, tab width, tool strips) | `Orba::look(Look::default().sidebar_width(..))` |
| Gaps and padding | `space::SM`, `space::MD`, `space::XL` (never a bare number) |
| Load what a view shows, off the UI thread | `orba::task::Loader` (see `docs/views.md`): latest answer wins, `cancel` stops the work |
| Save, import, send: an action that must not run twice | `orba::task::Job`: `start` refuses while one runs; `is_running()` for the button |
| A page's icon; buttons that stay in view under a long form | `Page::mark(element)`, `Page::footer(element)` |
| Bind a shortcut | `cx.bind_keys([orba::app::bind("cmd-s", Save, None)])` |
| Keep something between runs (open tabs, a pane's width) | `orba::memory::{recall, remember, Split}` |
| Save or open a file | `orba::files::save_as(name, make, window, cx)`, `save_with`, `pick_file(window, cx, then)`, `pick_new_file` |
| A size, a duration, "5 minutes ago", a shortcut hint | `orba::format::{bytes, duration, ago, ago_unix, shortcut}` |

`on_change` for `segmented` and `select` is given the chosen value: in a view, pass `cx.listener(|this, value: &T, _, cx| { ..; cx.notify() })`.

## A page

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::{EmptyState, Page, Section, segmented};

#[derive(Clone, Copy, PartialEq)]
enum Show { All, Open, Done }

struct Tasks {
    show: Show,
    tasks: Vec<SharedString>,
}

impl Render for Tasks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = Page::new("Tasks")
            .description("What is left to do.")
            // One primary button per page, last.
            .action(Button::new("new-task").primary().label("New task"))
            .child(segmented("show", [(Show::All, "All"), (Show::Open, "Open"), (Show::Done, "Done")], &self.show, cx.listener(|this, show: &Show, _, cx| {
                this.show = *show;
                cx.notify();
            })));
        if self.tasks.is_empty() {
            // Never a blank page: say what will be here and how to start.
            return page.child(div().h_64().child(EmptyState::new(Lucide::ListTodo, "No tasks yet").description("Tasks you add are kept on this computer.")));
        }
        page.child(Section::new("Open").children(self.tasks.clone()))
    }
}
```

## A setting

Declare it once, read it anywhere, and put a row for it on a settings page from a plugin. A change is saved and redrawn at once; do not add a Save button.

```rust
use orba::settings::{Setting, SettingGroup, SettingItem, SettingPage};
use orba::{Plugin, Registry};

const AUTOSAVE: Setting<bool> = Setting::new("tasks.autosave", || true);
const PAGE_SIZE: Setting<f64> = Setting::new("tasks.page_size", || 50.0);

struct TaskSettings;

impl Plugin for TaskSettings {
    fn id(&self) -> &'static str {
        "tasks.settings"
    }

    fn register(&self, registry: &mut Registry) {
        registry.settings_page("tasks", |_cx| {
            SettingPage::new("Tasks").group(
                SettingGroup::new()
                    .title("Lists")
                    .item(SettingItem::new("Save as you type", AUTOSAVE.switch()).description("Changes are kept without pressing Save."))
                    .item(SettingItem::new("Rows per page", PAGE_SIZE.number(10.0, 500.0, 10.0))),
            )
        });
    }
}
```

`AUTOSAVE.get(cx)` reads it. One or two stray preferences go on General with `registry.general_settings(|_cx| SettingGroup::new()..)` instead of a page.

## Another language

1. Put every string in `locales/en.toml` under the app's name, and look it up: `t("tasks.title")`, `orba::t!("tasks.greeting", name = user)`, `locale::plural("tasks.count", n)` with `count.one` and `count.other` in the file.
2. Add `locales/es.toml` with the same keys.
3. `Orba::new(..).translations("en", include_str!("../locales/en.toml")).translations("es", include_str!("../locales/es.toml"))`.
4. Give the shell keys for page titles: `.page("tasks", "tasks.title", ..)`.

The app then starts in the system's language when it has it, and General in settings offers the choice.

```rust
use orba::locale::{self, plural, t};

locale::add("en", "[tasks]\ntitle = \"Tasks\"\ncount.one = \"{count} task\"\ncount.other = \"{count} tasks\"").unwrap();
assert_eq!(t("tasks.title"), "Tasks");
assert_eq!(plural("tasks.count", 2), "2 tasks");
```

## Mistakes to avoid

- Calling `t(..)` once in `new` and keeping the result: the text will not change with the language. Call it in `render`.
- Joining translated pieces into a sentence. Write one string with `{names}`.
- `format!("{n} items")`: use `plural`.
- Two primary buttons on one page.
- A Delete that acts at once. Use `confirm_delete`.
- A clickable `div` where a `Button` would do: it cannot be reached with Tab.
- Red or green with no word beside it.
- A "Loading…" with no hint of what, or a blank area while waiting.
- Tests: `segmented` and `select` give each option the id `(id, index)`, so `window.click(("show", 1usize), cx)`; a `select` must be opened first with `window.click("show", cx)`. A dialog's buttons are `"ok"` and `"cancel"`; a `Prompt`'s text box is inside `"orba-prompt"` and focused, its refusal `"orba-prompt-error"`; a `Form`'s view is inside `"orba-form"`, its refusal `"orba-form-error"`. A tab is `("strip-id", index)` and its close button `("strip-id-close", index)`; a tree row is the tree's id, a hyphen and the item's id (`"files-src"`) and its chevron that with `-toggle`; a `Pairs` row's parts are `("orba-pairs-key", row)`, `-value`, `-on`, `-secret`, `-remove`. A `Notice` is found by its id and its message is its label. Code behind a `Debounce` runs after `cx.executor().advance_clock(..)` then `cx.run_until_parked()`.
