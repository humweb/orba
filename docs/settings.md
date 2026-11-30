# Settings

`AppShell::with_settings()` adds a settings page: a menu of pages at the side with a search box, and on each page groups of rows. Orba supplies four pages:

| Page | Holds |
|---|---|
| General | The language, if the app has more than one, and any groups the app adds |
| Model | The model provider, what it needs, and its key |
| Appearance | Light or dark, the theme for each, the interface size, and how roomy lists are |
| Themes | Every theme, importing, exporting and deleting them, and the theme editor ([Themes](themes.md)) |

Cmd-comma (Ctrl-comma off macOS) opens it, and so does Settings… in the menu.

## A preference

Declare each preference once, as a constant: the key it is kept under and what it is until the user changes it.

```rust
use orba::kit::*;
use orba::settings::Setting;

const AUTOSAVE: Setting<bool> = Setting::new("notes.autosave", || true);
const FONT_SIZE: Setting<f64> = Setting::new("notes.font_size", || 14.0);
const SORT: Setting<String> = Setting::new("notes.sort", || "name".into());

fn uses(cx: &mut App) {
    if AUTOSAVE.get(cx) {
        // Save.
    }
    FONT_SIZE.set(16.0, cx);
    SORT.reset(cx);
}
```

- `get` returns the user's choice, or the default.
- `set` saves the value and redraws every window. A view that reads the setting in `render` needs nothing more.
- To act on a change rather than draw it, watch `orba::settings::Changed`: `cx.observe_global::<orba::settings::Changed>(..)`. Its `key` says which setting changed.
- The value is kept in the app's settings store, which `Orba::local_data` sets up. Without one, it lasts until the app quits.
- Reading a setting needs the app (`cx`). Code that runs off the UI thread reads the value first and takes it along: `let keep = HISTORY.get(cx); cx.background_spawn(async move { prune(keep) })`.
- A setting can be any type that serde can write: a number, a string, an enum, a struct.
- Start keys with the app's name. Keys starting `orba.` are Orba's own.

## A page of the app's own

A plugin adds pages and groups. They are built each time settings are drawn, so their text follows the language.

```rust
use orba::locale::t;
use orba::settings::{Setting, SettingGroup, SettingItem, SettingPage};
use orba::{Plugin, Registry};

const AUTOSAVE: Setting<bool> = Setting::new("notes.autosave", || true);
const FONT_SIZE: Setting<f64> = Setting::new("notes.font_size", || 14.0);
const SORT: Setting<String> = Setting::new("notes.sort", || "name".into());
const SPELLING: Setting<bool> = Setting::new("notes.spelling", || false);

struct Notes;

impl Plugin for Notes {
    fn id(&self) -> &'static str {
        "notes"
    }

    fn register(&self, registry: &mut Registry) {
        // A page, after Orba's own. "editor" is the name it is opened by.
        registry.settings_page("editor", |_cx| {
            SettingPage::new("Editor").icon(orba::icons::Lucide::Pencil).group(
                SettingGroup::new()
                    .title("Writing")
                    .item(SettingItem::new("Save as you type", AUTOSAVE.switch()).description("Changes are kept without pressing Save."))
                    .item(SettingItem::new("Text size", FONT_SIZE.number(10.0, 28.0, 1.0)))
                    .item(SettingItem::new("Sort notes by", SORT.dropdown([("name", "Name"), ("recent", "Last changed")]))),
            )
        });
        // A few preferences that need no page of their own go on General.
        // The title comes from the app's strings, so it follows the language.
        registry.general_settings(|_cx| SettingGroup::new().title(t("notes.checking")).item(SettingItem::new("Check spelling", SPELLING.checkbox())));
    }
}
```

The control for each kind of setting:

| Setting | Control |
|---|---|
| `Setting<bool>` | `.switch()`, or `.checkbox()` |
| `Setting<String>` | `.input()` for text, `.dropdown(options)` for one of a list; each option is the value kept and the text shown |
| `Setting<f64>` | `.number(min, max, step)` |
| Anything else | `SettingField::render(\|_, window, cx\| ..)`, returning any element; `orba::ui::segmented` and `select` fit here |

`SettingItem::new(name, control)` takes `.description(help)` and `.keywords([..])`, which the search box also matches. A row built with one of the methods above can be reset to its default from the page.

A row that is not a setting, such as a button that opens a folder or a paragraph of explanation, is `SettingItem::render(|_, window, cx| ..)`. `SettingGroup::new().description("..")` puts a line of help under a group's title.

Rows backed by something other than a `Setting` (the app's own database, say):

- After changing the value, call `cx.refresh_windows()` so the page draws it; `Setting::set` does this itself.
- The page is built from `&App` each time it is drawn, so a row cannot own a text box. Make the entities once (an `Entity<InputState>` per box), keep them in a global the app sets when it starts, and have the row's `SettingField::render` read them from there.

## Opening a page from elsewhere

```rust
# use orba::kit::*;
# fn open(cx: &mut App) {
orba::app::navigate("settings", Some("appearance"), cx);
# }
```

The names are `general`, `model`, `appearance`, and the name each of the app's own pages was added with.

## What makes a good setting

See [Design standards](design.md#settings). In short: a change applies at once; every setting has a sensible default; a row's name says what it does when on; and a choice the app can make well by itself is not a setting.
