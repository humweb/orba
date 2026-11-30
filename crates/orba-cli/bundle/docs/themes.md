# Themes

A theme sets an app's colours, its fonts, how round its corners are and the colours of its code editor. Every Orba app reads the same theme files, so a theme made for one works in all of them. The user can import one, export one to send to someone, or make their own in the theme editor, and a theme they make shows up in every Orba app on the computer.

## Where themes come from

| From | What | The user can |
|---|---|---|
| GPUI Kit | A light and a dark theme, always there | Use, copy, export |
| The app | Themes it ships: `Orba::themes(json)` | Use, copy, export |
| The themes folder | Themes the user imported, made in the editor or wrote by hand | Use, edit, export, delete |

The themes folder is shared by every Orba app on the computer: `Orba/themes` in the user's application data (on macOS, `~/Library/Application Support/Orba/themes`). Apps watch it, so a theme saved there by one app, or a file changed there in a text editor, shows in every running app at once.

The user picks one theme for light mode and one for dark on the Appearance page of settings, and the choice is kept.

## A theme file

```json
{
  "$schema": "https://humweb.github.io/orba/theme.schema.json",
  "name": "Ocean",
  "themes": [
    {
      "name": "Ocean",
      "mode": "dark",
      "radius": 8,
      "font.family": "Inter",
      "colors": {
        "background": "#0a2540",
        "foreground": "#e6edf3",
        "primary.background": "#00d4ff",
        "primary.foreground": "#0a2540",
        "border": "#1c3d5a"
      },
      "orba": { "density": "compact", "look": { "sidebar_width": 240 } }
    }
  ]
}
```

- The format is GPUI Kit's. A file can hold several themes, usually a light one and a dark one.
- Colours are `#RRGGBB`, `#RRGGBBAA`, or a Tailwind name such as `blue-500` or `neutral-800/50`.
- Anything a theme leaves out keeps the default for its mode. Colours that follow from another, such as a button's hover colour, are worked out from it, so a theme can be a handful of lines.
- `"orba"` holds what only Orba reads. `density` is the density the app starts in with this theme, until the user picks one. `look` holds sizes of Orba's own parts, in pixels at 100%: `sidebar_width`, `sidebar_collapsed`, `tab_max_width`, `tool_strip`, `tool_side` and `tool_across`. Other programs that read GPUI Kit themes ignore it.
- `$schema` points at the [JSON Schema of theme files](theme.schema.json). An editor that reads JSON Schema, such as VS Code or a JetBrains IDE, then completes the keys and flags mistakes. `orba::theme::schema()` gives the same schema as text.

## Themes the app ships

```rust
const THEMES: &str = r##"{
  "name": "Acme",
  "themes": [
    { "name": "Acme Light", "mode": "light", "colors": { "primary.background": "#7c3aed" } },
    { "name": "Acme Dark", "mode": "dark", "colors": { "background": "#0b1020", "primary.background": "#a78bfa" } }
  ]
}"##;

let app = orba::Orba::new("Acme")
    .themes(THEMES)
    // Start in these; the user can still choose others.
    .default_themes("Acme Light", "Acme Dark");
# let _ = app;
```

Keep the file beside the code and use `include_str!("../themes/acme.json")`. The user can't change or delete a theme the app ships. The editor copies it under a new name instead.

## The Themes page

`AppShell::with_settings()` gives the settings page a Themes page. It lists every theme with where it comes from:

- **Use** makes a theme the one for its mode.
- **Edit** opens it in the theme editor below the list.
- **Export…** saves it as a file of its own.
- **Delete** removes one of the user's themes, after asking.
- **Import…** copies a theme file into the themes folder. Importing a newer copy of a file replaces the themes it holds, rather than adding them again.
- **Open themes folder** shows the folder in Finder or Explorer.

A file in the folder that can't be used is listed with the reason, and the other files still load. That covers a file that isn't valid JSON, a theme whose name another already has, and colours that can't be read.

## Themes from Zed

A theme made for the [Zed](https://zed.dev) editor can be imported like any other: **Import…** takes a Zed theme file and turns it into an Orba one on the way in. Where Zed is installed, the Themes page also has **Import from Zed…**, which lists the themes Zed has (the user's own in `~/.config/zed/themes`, and those of the extensions installed from Zed's store) so one can be picked without hunting for the file.

- The code editor's colours (`syntax`, the editor's background, text, line numbers and current line, and the status colours such as `error` and `modified`) are carried across: GPUI Kit reads them in Zed's own words. They are drawn in apps built with Orba's `code` feature, which turns on GPUI Kit's code highlighting.
- The interface colours are matched one by one: Zed's `background`, `text`, `text.muted`, `border` and `text.accent` become the background, text, muted text, borders and primary colour; `panel.background` the sidebar; `elevated_surface.background` menus and popups; `element.hover` and `element.selected` hover and selected rows; the first player's `selection` the selection; Zed's terminal colours become the theme's base colours.
- Left out, as Orba has no such thing: other people's cursors, the minimap, git blame, search highlights, a blurred window background.
- A whole family comes in at once (Catppuccin brings all four of its themes), saved as an Orba theme file in the themes folder; importing it again replaces it.

In code, `theme::is_zed(text)` tells a Zed file from an Orba one, `theme::from_zed(text)` converts one, and `theme::find_zed_themes(&theme::zed_folders())` lists those installed.

Themes from Zed's store carry their authors' licences. Importing one for your own use is fine; shipping one inside an app needs its licence to allow it.

## The theme editor

The editor starts from any theme and changes:

- its main colours, in four groups: surfaces, accents, the sidebar and bars, and states;
- its corner rounding;
- its fonts;
- its density.

Each change shows across the whole app as it is made. A dark theme is shown in dark mode while it is being edited.

- **Save** writes the theme into the themes folder and uses it.
- **Discard changes** puts back the user's theme.

A theme of the user's is saved in place under its own name. One that comes with the app is saved as a copy. A name that belongs to one of the app's themes is refused.

Colours the editor does not offer, such as the chart colours or the code editor's colours, keep the starting theme's. Edit the file to change those; the app shows the change as soon as the file is saved.

The editor is a view of its own, so an app can show it anywhere, not only in settings:

```rust
use orba::kit::*;
use orba::theme::ThemeEditor;

struct Studio {
    editor: Entity<ThemeEditor>,
}

impl Studio {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { editor: cx.new(|cx| ThemeEditor::new(window, cx)) }
    }
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_4().child(self.editor.clone())
    }
}
```

## In code

```rust
use orba::kit::*;
use orba::theme;

/// Saves the dark theme in use as a file, to send to someone.
fn share(window: &mut Window, cx: &mut App) {
    let name = theme::selected(true, cx);
    match theme::export(&name, cx) {
        Ok(text) => orba::files::save_as(&format!("{name}.json"), move || text, window, cx),
        Err(error) => orba::notify::error(error.to_string(), window, cx),
    }
}

/// Takes in a theme someone sent.
fn take_in(path: std::path::PathBuf, window: &mut Window, cx: &mut App) {
    let importing = theme::import(path, cx);
    window
        .spawn(cx, async move |cx| {
            let imported = importing.await;
            let _ = cx.update(|window, cx| match imported {
                Ok(names) => orba::notify::success(format!("Imported {}", names.join(", ")), window, cx),
                Err(error) => orba::notify::error(error.to_string(), window, cx),
            });
        })
        .detach();
}
```

| Function | Does |
|---|---|
| `theme::available(cx)` | Every theme, with `dark` and `source` (`BuiltIn`, `App` or `Folder(path)`) |
| `theme::select(name, cx)` | Uses a theme for its mode, and keeps the choice |
| `theme::selected(dark, cx)` | The name of the theme in use for light or dark mode |
| `theme::export(name, cx)` | A theme as the text of a file of its own |
| `theme::import(path, cx)` | Copies a theme file into the themes folder; gives the names in it |
| `theme::save(json, cx)` | Saves one theme, as a file lists it, into the themes folder |
| `theme::delete(name, cx)` | Deletes one of the user's themes |
| `theme::problems(cx)` | What was wrong with the files in the folder |
| `theme::parse(text)` | Reads a theme file without adding it |
| `theme::schema()` | The JSON Schema of theme files |

`import`, `save` and `delete` work away from the window and return a task. `export` and `parse` work at once.

## Another folder, or none

```rust
let separate = orba::Orba::new("Kiosk").themes_folder("/Library/Kiosk/themes");
let fixed = orba::Orba::new("Locked").no_themes_folder();
# let _ = (separate, fixed);
```

`themes_folder` gives the app a folder of its own instead of the shared one. `no_themes_folder` offers only GPUI Kit's themes and the app's; the Themes page then cannot import, and the editor cannot save.

## In tests

A test sets the folder up itself, with a folder of its own, and lets the system's file watcher run beside the test:

```rust,ignore
cx.executor().allow_parking();
cx.update(|cx| {
    gpui_kit::init(cx);
    orba::theme::use_folder(test_folder.clone(), cx);
    cx.set_global(orba::models::AppSettings(settings.clone()));
    orba::theme::apply_saved(cx);
});
```

`crates/orba/tests/themes.rs` in the Orba repository has the rest: two apps sharing a folder, a file edited on disk, the editor.

## Limits

- The editor offers 23 colours, the rounding, two fonts and the density. Everything else is edited in the file.
- Fonts are typed by name. A font that isn't installed falls back to the system's without saying so.
- A user's theme can't take the name of a theme an app ships. Where an app later ships a theme with a name a user already uses, the app's wins, and the Themes page says so.
- Interface size and the user's density aren't part of a theme. They're the user's, in every theme.
- Code is highlighted, and the code editor's status colours (errors, warnings, changed lines) are drawn, only in apps built with Orba's `code` feature. A theme keeps those colours either way, so it looks right in every app that can draw them.
