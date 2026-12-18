# The app shell

`AppShell` gives an app a sidebar of pages, a command palette (Cmd-K, or Ctrl-K off macOS), a status line and, if asked, a settings page.

## Pages

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::logs::LogView;
use orba::shell::AppShell;

struct Orders;

impl Render for Orders {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Orders")
    }
}

fn shell(window: &mut Window, cx: &mut Context<AppShell>) -> AppShell {
    AppShell::new("Shop", window, cx)
        // id, title, and how to build the page. A page is built the first
        // time it is opened and keeps its state after that.
        .page("orders", "Orders", |_, cx| cx.new(|_| Orders).into())
        .icon(Lucide::ShoppingCart)
        // Pages can be grouped under a heading.
        .page_in("Tools", "logs", "Logs", |window, cx| cx.new(|cx| LogView::new(window, cx)).into())
        .icon(Lucide::ScrollText)
        .with_settings()
}
```

Use it as the app's root view: `Orba::new("Shop").run(shell)`.

`.icon(...)` applies to the page added just before it. `Lucide` has every [Lucide](https://lucide.dev) icon, named in CamelCase (`Lucide::ShoppingCart` for `shopping-cart`). An icon name that does not exist is a compile error; check lucide.dev for the name.

A page about one thing, reached from where that thing is shown (an account's settings, opened from its row), is added with `.hidden()` after it: not in the sidebar or the palette, not reopened at the next start, and opened with `orba::app::navigate` (below).

From inside the shell: `shell.open_page("orders", window, cx)`, `shell.set_status(Some("Saved".into()), cx)`.

## Status items

Any part of the app can put a figure or a state at the right of the status line, with an icon, a tooltip and something to do when clicked, without holding the shell. Set it again under the same id to change it; `None` takes it away.

```rust
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::{StatusItem, set_status_item};

fn show_cost(hourly: f64, cx: &mut App) {
    let item = StatusItem::new(format!("${hourly:.2}/h")).icon(Lucide::Wallet).tooltip("What this cluster costs").on_click(|_, cx| orba::app::navigate("cost", None, cx));
    set_status_item("cost", Some(item), cx);
}
```

## Going to a page from anywhere

```rust
use orba::kit::*;

fn show_order(id: u64, cx: &mut App) {
    // The page id, and something for the page to look at.
    orba::app::navigate("orders", Some(&id.to_string()), cx);
}

fn current_order(cx: &App) -> Option<String> {
    orba::app::route(cx).param.map(|param| param.to_string())
}
```

## Commands, tools and providers: plugins

Anything an app adds to Orba goes through a `Plugin`. Commands appear in the command palette.

```rust
use orba::kit::*;
use orba::{Orba, Plugin, Registry};

struct ShopCommands;

impl Plugin for ShopCommands {
    fn id(&self) -> &'static str {
        "shop.commands"
    }

    fn register(&self, registry: &mut Registry) {
        registry.command("export", "Export orders", |window, cx| {
            orba::notify::success("Exported", window, cx);
        });
    }
}

fn app() -> Orba {
    Orba::new("Shop").plugin(ShopCommands)
}
```

A command gets the window and the app, not a view. When it needs to do something slow first, such as read a database, it starts the work and shows the result when it is ready:

```rust
use orba::kit::*;
use orba::Registry;

fn register(registry: &mut Registry) {
    registry.command("count", "Count the orders", |window, cx| {
        window
            .spawn(cx, async move |cx| {
                // Off the UI thread.
                let count = cx.background_executor().spawn(async { 42 }).await;
                // Back on it, with the window, to say so.
                let _ = cx.update(|window, cx| orba::notify::info(format!("{count} orders"), window, cx));
            })
            .detach();
    });
}
```

`Registry` also takes `settings_page(...)` and `general_settings(...)` (the app's own pages and rows in settings; see [Settings](settings.md)), `tool(...)` (something the assistant can call), `provider(...)` (a model provider for the settings page), `model(...)` and `mcp_server(...)`. See [The assistant](assistant.md).

## A section of the app's own

Under the pages, the sidebar can hold sections the app draws: pinned items, recent documents. `AppShell::section(title, view)` adds one; the title heads it while the sidebar is open. When the sidebar is collapsed to a rail the view is still drawn there, so it reads `orba::shell::sidebar_collapsed(cx)` and draws icons only.

```rust
use orba::kit::*;
use orba::shell::{AppShell, sidebar_collapsed};

struct Pinned;

impl Render for Pinned {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().child(if sidebar_collapsed(cx) { "R" } else { "report.csv" })
    }
}

fn shell(window: &mut Window, cx: &mut Context<AppShell>) -> AppShell {
    let pinned = cx.new(|_| Pinned);
    AppShell::new("Notes", window, cx).section("Pinned", pinned)
}
```

`orba::shell::SidebarItem` is a row drawn like the sidebar's pages, so a section looks like the rest of it: what it is (an icon, an avatar) with an optional status dot on it, its name, marked when it is the one the window shows, and a button that appears under the pointer (unpin, close, disconnect). Collapsed, the row is just its leading part; the item reads `sidebar_collapsed` itself.

```rust
use orba::icons::{Icon, Lucide};
use orba::kit::*;
use orba::shell::SidebarItem;
use orba::ui::Tone;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::Sizable as _;

fn row(index: usize, name: &str, open: bool) -> SidebarItem {
    SidebarItem::new(("recent", index), name.to_owned())
        .leading(Icon::new(Lucide::FileText))
        .status(Tone::Success)
        .current(open)
        .on_click(move |_, _, _| { /* open it */ })
        .action(Button::new(("recent-close", index)).ghost().xsmall().icon(Lucide::X).on_click(|_, _, cx| {
            // The button's click is not the row's.
            cx.stop_propagation();
        }))
}
```

The sidebar folds and unfolds rather than jumping (at once when the system asks for less motion).

## Text the user can select

Text drawn with GPUI Kit's `SelectableText` can be selected with the mouse across a whole view and copied with Cmd-C (Ctrl-C elsewhere). Two things make that work well:

- **The order it is copied in.** Pieces of text are copied in the order of their numbers. `orba::ui::ReadingOrder` numbers them as the view draws them: call `restart()` at the top of `render` and `text("…")` for each piece, and a selection over labels, values and lines copies top to bottom.
- **Where Cmd-C goes.** Cmd-C goes to what has the focus, and a press focuses the nearest element under it that tracks a focus handle. The app shell tracks one for its whole window, so text in its pages copies. In a window without the shell, give the content a handle (`div().track_focus(&focus)`). A list that answers Cmd-C itself should leave it to the window while text is selected (`TextSelection::has_selection`), as `DataGrid` does.

```rust
use orba::kit::*;
use orba::ui::{PropertyList, ReadingOrder, SecretValue};

struct Details {
    order: ReadingOrder,
    revealed: bool,
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.restart();
        // Numbered in the order drawn: the rows above the secret first.
        let (name, namespace) = (self.order.text("web-1"), self.order.text("shop"));
        let view = cx.entity().downgrade();
        let password = SecretValue::new("password", "password", "hunter2")
            .size("7 bytes")
            .revealed(self.revealed)
            .reading_order(&self.order)
            .on_toggle(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.revealed = !this.revealed;
                    cx.notify();
                });
            });
        PropertyList::new("meta").title("Metadata").row("Name", name).row("Namespace", namespace).row("Password", password)
    }
}
```

`PropertyList` is read-only facts, a label and a value per row with a line between rows (labels 130 px wide unless `label_width`). `SecretValue` is a secret shown read-only: dots and its size until revealed, a button to reveal and hide it (whether it is revealed is the view's to keep), and one that copies it and says so. Its value is an `orba::ui::Hidden`, which prints `Hidden(••••)` with `{:?}`, so it stays out of logs and test output; `expose()` reads it.

## What is open, in the palette

Pages and commands are known when the app starts. For what depends on what is open (the records of a table, the objects in a document), add a palette source: it is given what has been typed, in lower case, and returns entries; the palette keeps those whose title has every word typed.

```rust
use orba::kit::*;
use orba::shell::{PaletteEntry, add_palette_source};

fn register(cx: &mut App) {
    add_palette_source(cx, |_query, _cx| {
        vec![PaletteEntry::new("Open report.csv", |_window, _cx| println!("open")).detail("Documents")]
    });
}
```

A source runs on every keystroke, so it should look things up rather than load them.

## One command, everywhere

A command given to `registry.command(..)` is in the palette only. To put the same thing in a menu, on a shortcut and in the palette, define an action, handle it on the view that does the work, and register a `MenuCommand`:

```rust
use orba::kit::*;
use orba::{MenuCommand, Plugin, Registry};

actions!(notes, [NewNote]);

struct NotesCommands;

impl Plugin for NotesCommands {
    fn id(&self) -> &'static str {
        "notes.commands"
    }

    fn register(&self, registry: &mut Registry) {
        // File > New note, Cmd-N (Ctrl-N off macOS), and "New note" in the palette.
        registry.menu_command(MenuCommand::new("notes.new", "New note", NewNote).keys("cmd-n").menu("File"));
    }
}

struct NotesPage {
    made: usize,
}

impl Render for NotesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The same text the menu shows beside the item.
        let hint = orba::app::hint("notes.new", cx).unwrap_or_default();
        div().on_action(cx.listener(|this, _: &NewNote, _, cx| {
            this.made += 1;
            cx.notify();
        })).child(format!("Press {hint} for a new note"))
    }
}
```

- `.menu("File")`, `"Edit"`, `"View"`, `"Window"` or `"Help"` adds to a standard menu; any other name makes a menu of the app's own before Window.
- `.first()` lists the command at the top of its menu instead of the end; several keep the order they were registered in. `.separated()` puts a line between them and the rest.
- `orba::app::hint` knows only commands registered this way. For keys a component handles itself (Enter in an editor), write the hint with `orba::format::shortcut("cmd-enter")`.
- `.context("Notes")` limits the shortcut to views with that key context.
- The title may be a key of the app's language file.
- An app that passes its own menus with `Orba::menus` or `menus_with` starts from `orba::app::menus(name, cx)` to keep these.
- The action reaches the view that has focus and its parents, as any menu item does. A page that should answer its shortcuts before anything in it is clicked takes focus when it is made.

## Notifications

```rust
use orba::kit::*;

fn saved(window: &mut Window, cx: &mut App) {
    orba::notify::success("Saved", window, cx);
    orba::notify::error("Could not reach the server", window, cx);
    // Also shown by the operating system, for when the app is in the background.
    orba::notify::system("Export finished", "42 orders written", window, cx);
}
```

`info`, `success`, `warning` and `error` show a toast in the window. They need a `Window`, so from background work use `cx.spawn_in(window, ...)` and `update_in`.

## Themes

Apps follow the system's light or dark setting unless the user chooses otherwise on the settings page. In code:

```rust
use orba::kit::*;
use orba::theme::{self, Appearance};

fn go_dark(window: &mut Window, cx: &mut App) {
    theme::set_appearance(Appearance::Dark, Some(window), cx);
}
```

`Orba::themes(json)` adds themes of the app's own, and `Orba::default_themes(light, dark)` makes the app start in two of them, until the user picks others on the settings page. The user's own themes live in a folder every Orba app shares; they can import, export and make themes on the Themes page of settings. [Themes](themes.md) covers all of it. Colours in views always come from `cx.theme()`, so every view follows the theme.

## Interface size

Text, icons and rows grow and shrink together with the interface size: Appearance › Interface size in settings, or Cmd-plus, Cmd-minus and Cmd-0 (Ctrl off macOS) from the View menu. It starts at the size the system asks for where the system has a text-size setting (Windows, GNOME); macOS has none, so there it starts at 100%, which is about the size of a JetBrains IDE's interface.

What follows it by itself: every size in rems (the kit's text and icon sizes, `text_sm()`, `gap_2()`), `orba::ui::space` and `height` (also rems), rows drawn with `orba::density::spacing(cx)`, and the measurements in `orba::look::look(cx)`. A fixed size in pixels does not; multiply one that should grow by `orba::scale::factor(cx)`, or use rems.

## What an app can change

| To change | Use |
|---|---|
| Colours, fonts, corner rounding, the code editor's colours | A theme: `Orba::themes(json)` and `Orba::default_themes(light, dark)`; the user's own through the Themes page. See [Themes](themes.md) |
| The sizes of Orba's own parts: the sidebar's width, how wide tabs grow, the tool-window strips and sides | `Orba::look(Look::default().sidebar_width(px(240.)))`; a theme can set them too, under `"orba"` |
| How roomy lists are | `Orba::density(Density::Compact)`; a theme can say where it starts; the user's choice wins |
| How big everything is | The user's interface size; `orba::scale::set(Some(125), cx)` from code |

Orba's own parts take every colour from the theme, so a theme restyles all of them; none draws a colour of its own.

## Density

Lists, trees and tables can be compact, comfortable (the default) or relaxed: more rows on screen, or more room and larger text in each. `Orba::density(Density::Relaxed)` sets where an app starts; the user can change it on the settings page, and their choice is kept. The shell's sidebar and `DataGrid` follow it. A view of the app's own follows it by drawing its rows with `orba::density::spacing(cx)`:

```rust
use orba::kit::*;
use orba::ui::StyledExt as _;

struct Tags {
    names: Vec<String>,
}

impl Render for Tags {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Row height, padding, gap, text and icon size, tree indent.
        let spacing = orba::density::spacing(cx);
        div().v_flex().gap(spacing.gap).children(self.names.iter().map(|name| {
            div().flex_none().h(spacing.row).px(spacing.pad_x).flex().items_center().text_size(spacing.text).child(name.clone())
        }))
    }
}
```

Give a fixed-height row `flex_none()`: in a column with more rows than fit, rows otherwise shrink to their text's height.

A part that should keep one density whatever the setting uses `Density::Compact.spacing()` (or another) instead.

## Menus, more windows, running in the background

- Every app gets the menus each platform expects. On macOS the first is named after the app (About, Settings… ⌘,, Services, Hide, Hide Others, Show All, Quit), then File, Edit, View (Command Palette, Toggle Sidebar, and Full Screen, which macOS adds itself), Window and Help; on Windows and Linux, Settings and Exit are in File and About in Help. `Orba::version(env!("CARGO_PKG_VERSION"))` puts the version in the About window.
- `Orba::menus(vec![...])` replaces the menu bar: start from `orba::app::default_menus("My App")` and insert the app's own menus; `orba::app::menu_item("Export", ExportAction)` makes an item from an action.

Adding an item of the app's own to a standard menu:

```rust
use orba::kit::{App, KeyBinding, Menu};

orba::kit::actions!(shop, [Export]);

fn menus() -> Vec<Menu> {
    let mut menus = orba::app::default_menus("Shop");
    if let Some(file) = menus.iter_mut().find(|menu| menu.name.as_ref() == "File") {
        file.items.insert(0, orba::app::menu_item("Export", Export));
    }
    menus
}

/// In the `run` closure: what the item does, and its key.
fn setup(cx: &mut App) {
    cx.on_action(|_: &Export, _| { /* export */ });
    cx.bind_keys([KeyBinding::new(if cfg!(target_os = "macos") { "cmd-e" } else { "ctrl-e" }, Export, None)]);
}
```

Pass `menus()` to `Orba::menus`. `actions!` needs `gpui-kit` among the app's dependencies, at Orba's version; `orba new` puts it there. A view can handle the action instead, with `.on_action(cx.listener(|this, _: &Export, window, cx| ...))` on its root element; it then runs while the keyboard is in that view.

- `orba::app::open_window("Title", cx, |window, cx| view)` opens another window.
- `Orba::keep_running()` keeps the app alive with no windows open.

## Icons of your own

```rust,no_run
use orba::icons::IconSet;
use orba::Orba;

fn app() -> anyhow::Result<Orba> {
    // SVG files in assets/icons become icons named `brand/<file name>`.
    Ok(Orba::new("Shop").icons(IconSet::new().dir("brand", "assets/icons")?))
}
```

Show one with `orba::icons::custom("brand/logo")`, or on a page with `.custom_icon("brand/logo")`.

## A terminal

With Orba's `terminal` feature (building it needs Zig 0.15.2 on `PATH`), `orba::term::TerminalView` is a terminal: Ghostty's terminal core, drawn in the theme's colours and monospace font, sized to the space it is given. It runs the user's shell, or any program, on a local PTY:

```rust
use orba::kit::*;
use orba::term::{Geometry, SessionConfig, TerminalEvent, TerminalView};

fn shell(window: &mut Window, cx: &mut App) -> Entity<TerminalView> {
    let terminal = cx.new(|cx| {
        let mut view = TerminalView::new(window, cx);
        // The size is a first guess; the terminal takes the size of its view when drawn.
        let config = SessionConfig::shell(Geometry { cols: 80, rows: 24, cell_width: 8, cell_height: 16 });
        if let Err(error) = view.spawn(config, cx) {
            eprintln!("the shell did not start: {error}");
        }
        view
    });
    // Its title, bell and end arrive as events.
    cx.subscribe(&terminal, |_, event: &TerminalEvent, _| {
        if let TerminalEvent::Exited(code) = event {
            println!("the shell ended with {code:?}");
        }
    })
    .detach();
    terminal
}
```

For a shell somewhere else (a container, a machine over SSH), give `TerminalView::attach` a `Remote`: what the program writes, where keys go, how to resize and stop it, and its exit code. When the output arrives as messages rather than from a reader, `orba::term::output_channel()` makes the reader and a sender to push into it, and `InputFn` turns a function into the input:

```rust
use orba::kit::*;
use orba::term::{Geometry, InputFn, OutputSender, Remote, SessionConfig, TerminalView};

fn remote_shell(send_keys: impl FnMut(&[u8]) -> bool + Send + 'static, window: &mut Window, cx: &mut App) -> (Entity<TerminalView>, OutputSender) {
    let (output, reader) = orba::term::output_channel();
    let remote = Remote {
        output: Box::new(reader),
        input: Box::new(InputFn(send_keys)),
        resize: Box::new(|cols, rows| println!("now {cols}x{rows}")),
        stop: Box::new(|| {}),
        exit_code: Box::new(|| None),
    };
    let config = SessionConfig::shell(Geometry { cols: 80, rows: 24, cell_width: 8, cell_height: 16 });
    let terminal = cx.new(|cx| {
        let mut view = TerminalView::new(window, cx);
        view.attach(remote, config, cx).expect("a remote terminal starts");
        view
    });
    // Push what the remote program writes with `output.send(bytes)`; dropping `output` ends the terminal.
    (terminal, output)
}
```

Cmd-C, Cmd-V, Cmd-A and Cmd-K (Ctrl-Shift and the letter elsewhere) copy, paste, select all and clear; other Cmd shortcuts are left to the app. `examples/terminal` is a window running the shell.

A terminal just made is not in the window yet, so focusing it at once can be lost: `focus_when_shown()` gives it the focus when it is next drawn. `set_restartable(true)` has a terminal say, once its session has ended, that it has (with the exit code) and offer to start it again, with a button or Enter; it then emits `TerminalEvent::RestartRequested`, and the app starts it again its own way (`spawn` or `attach` on the same view). Its words come from `orba::term::set_labels`, which Orba sets from its translations.

Every terminal follows `orba::term::set_options`: a font and size other than the theme's monospace ones, and copying the selection as soon as it is made. Open terminals change at once, so an app can keep these in its settings and pass them on whenever they change:

```rust
use orba::kit::*;

fn terminal_settings(font: &str, size: f64, copy_on_select: bool, cx: &mut App) {
    orba::term::set_options(
        orba::term::Options { font_family: (!font.is_empty()).then(|| font.to_owned().into()), font_size: Some(px(size as f32)), copy_on_select },
        cx,
    );
}
```

## Code and differences

`orba::ui::CodeView` is text in a code editor, with what an app editing a document needs around it: whether the text has changed since it was saved, Cmd-S (Ctrl-S elsewhere) to save, and problems marked at their lines. Highlighting needs Orba's `code` feature and the language's GPUI Kit feature, such as `gpui-kit = { version = "0.11", features = ["tree-sitter-yaml"] }`; without them the text is plain.

```rust
use orba::kit::*;
use orba::ui::{CodeEvent, CodeView, Problem};

fn manifest(window: &mut Window, cx: &mut App) -> Entity<CodeView> {
    let code = cx.new(|cx| CodeView::new("yaml", "kind: ConfigMap\nreplicas: three\n", window, cx));
    cx.subscribe(&code, |code, event: &CodeEvent, cx| match event {
        // Check the text as it is typed; mark what is wrong at its line.
        CodeEvent::Changed => code.update(cx, |code, cx| {
            let text = code.text(cx);
            let problems: Vec<Problem> = text
                .lines()
                .enumerate()
                .filter(|(_, line)| line.ends_with("three"))
                .map(|(n, _)| Problem::error(n as u32, 0, "replicas must be a whole number"))
                .collect();
            code.set_problems(&problems, cx);
        }),
        // Save off the UI thread, then: code.update(cx, |code, cx| code.mark_saved(cx)).
        CodeEvent::Save => {}
    })
    .detach();
    code
}
```

`is_modified` says whether there is anything to save; `set_text` loads the document again (it then counts as saved); `read_only(true)` shows text that cannot be changed.

`orba::ui::set_code_options(CodeOptions { line_numbers, tab_size, soft_wrap, font_family, font_size }, cx)` sets how every code view shows text; open code views follow at once.

A code view is a full editor. Find (Cmd-F) and replace (Cmd-Shift-F), undo and redo, extra cursors (Cmd-Alt-Up/Down), folding and indent guides come with it, and so do line commands: Cmd-/ toggles a line comment (in the language's comment syntax: `#` for YAML, `//` for Rust or JSONC, `--` for SQL), Alt-Up and Alt-Down move the selected lines, Cmd-Shift-D duplicates and Cmd-Shift-K deletes them, Cmd-D selects the word at the cursor and then each next occurrence as another cursor, and Ctrl-G asks for a line to go to (`go_to_line(n)` from code). Cmd is Ctrl off macOS. The edits are plain functions in `orba::ui::code_edits`, for an app's own commands.

`orba::ui::DiffView::new(name, before, after, side_by_side, cx)` shows two versions of a text, side by side or in one column, with the changed words marked: what is about to be saved against what is there now. `orba::ui::unified_diff` gives the same comparison as text.

## Launches and links

One copy of the app runs at a time with `.single_instance("com.example.app")` (the bundle identifier):
launching it again brings the running window forward and hands it the new command line. Links the app
opens (`myapp://…`) arrive the same way once `orba package` declares the scheme:

```toml
[package.metadata.orba]
identifier = "com.example.app"
url_schemes = ["myapp"]
```

Every launch reaches `.on_launch(|launch, cx| ..)` as an `orba::launch::Launch`: `args` (the command
line without the program), `urls` (links, including any `scheme://…` argument) and `first` (the launch
that started this copy, delivered once the window is open). A second launch forwarded to the running
copy and a link opened while it runs come with `first: false`.

```rust,ignore
Orba::new("Trips")
    .single_instance("com.example.trips")
    .on_launch(|launch, cx| {
        for url in &launch.urls {
            open_link(url, cx);
        }
    })
    .run(|_, _| Home);
```

Arguments go to the running copy over a socket in the user's temporary folder; a copy that ended
without cleaning up leaves nothing in the way. On Windows each launch runs on its own for now.

## A menu-bar icon

With the `tray` feature, `orba::tray::Tray` puts an icon in the menu bar (the notification area on
Windows) with a menu of its own: ways into the app while its window is hidden or behind others.

```rust,ignore
Tray::new(include_bytes!("../assets/tray-template.png"))
    .template(true)                     // black and clear: macOS tints it for the menu bar
    .tooltip("Trips")
    .entry(TrayEntry::item("open", "Open Trips"))
    .entry(TrayEntry::Separator)
    .entry(TrayEntry::item("quit", "Quit"))
    .on_select(|id, cx| match id {
        "open" => cx.activate(true),
        "quit" => cx.quit(),
        _ => {}
    })
    .show(cx);
```

`orba::tray::hide(cx)` takes it away. On Linux showing one does nothing yet.
