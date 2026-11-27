# The app shell

`AppShell` gives an app a sidebar of pages, a command palette (Cmd-K, or Ctrl-K off macOS), a status line and, if asked, a settings page.

## Pages

```rust
use forge::icons::Lucide;
use forge::kit::*;
use forge::logs::LogView;
use forge::shell::AppShell;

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

Use it as the app's root view: `Forge::new("Shop").run(shell)`.

`.icon(...)` applies to the page added just before it. `Lucide` has every [Lucide](https://lucide.dev) icon, named in CamelCase (`Lucide::ShoppingCart` for `shopping-cart`). An icon name that does not exist is a compile error; check lucide.dev for the name.

From inside the shell: `shell.open_page("orders", window, cx)`, `shell.set_status(Some("Saved".into()), cx)`.

## Going to a page from anywhere

```rust
use forge::kit::*;

fn show_order(id: u64, cx: &mut App) {
    // The page id, and something for the page to look at.
    forge::app::navigate("orders", Some(&id.to_string()), cx);
}

fn current_order(cx: &App) -> Option<String> {
    forge::app::route(cx).param.map(|param| param.to_string())
}
```

## Commands, tools and providers: plugins

Anything an app adds to Forge goes through a `Plugin`. Commands appear in the command palette.

```rust
use forge::kit::*;
use forge::{Forge, Plugin, Registry};

struct ShopCommands;

impl Plugin for ShopCommands {
    fn id(&self) -> &'static str {
        "shop.commands"
    }

    fn register(&self, registry: &mut Registry) {
        registry.command("export", "Export orders", |window, cx| {
            forge::notify::success("Exported", window, cx);
        });
    }
}

fn app() -> Forge {
    Forge::new("Shop").plugin(ShopCommands)
}
```

A command gets the window and the app, not a view. When it needs to do something slow first, such as read a database, it starts the work and shows the result when it is ready:

```rust
use forge::kit::*;
use forge::Registry;

fn register(registry: &mut Registry) {
    registry.command("count", "Count the orders", |window, cx| {
        window
            .spawn(cx, async move |cx| {
                // Off the UI thread.
                let count = cx.background_executor().spawn(async { 42 }).await;
                // Back on it, with the window, to say so.
                let _ = cx.update(|window, cx| forge::notify::info(format!("{count} orders"), window, cx));
            })
            .detach();
    });
}
```

`Registry` also takes `tool(...)` (something the assistant can call), `provider(...)` (a model provider for the settings page), `model(...)` and `mcp_server(...)`. See [The assistant](assistant.md).

## Notifications

```rust
use forge::kit::*;

fn saved(window: &mut Window, cx: &mut App) {
    forge::notify::success("Saved", window, cx);
    forge::notify::error("Could not reach the server", window, cx);
    // Also shown by the operating system, for when the app is in the background.
    forge::notify::system("Export finished", "42 orders written", window, cx);
}
```

`info`, `success`, `warning` and `error` show a toast in the window. They need a `Window`, so from background work use `cx.spawn_in(window, ...)` and `update_in`.

## Themes

Apps follow the system's light or dark setting unless the user chooses otherwise on the settings page. In code:

```rust
use forge::kit::*;
use forge::theme::{self, Appearance};

fn go_dark(window: &mut Window, cx: &mut App) {
    theme::set_appearance(Appearance::Dark, Some(window), cx);
}
```

`Forge::themes(json)` registers custom themes (the kit's theme JSON format); `theme::available(cx)` lists them and `theme::select(name, cx)` chooses one. Colours in views always come from `cx.theme()`, so every view follows the theme.

## Menus, more windows, running in the background

- `Forge::menus(vec![...])` replaces the menu bar. `forge::app::default_menus("My App")` is the standard one to extend; `forge::app::menu_item("Export", ExportAction)` makes an item from an action.
- `forge::app::open_window("Title", cx, |window, cx| view)` opens another window.
- `Forge::keep_running()` keeps the app alive with no windows open.

## Icons of your own

```rust,no_run
use forge::icons::IconSet;
use forge::Forge;

fn app() -> anyhow::Result<Forge> {
    // SVG files in assets/icons become icons named `brand/<file name>`.
    Ok(Forge::new("Shop").icons(IconSet::new().dir("brand", "assets/icons")?))
}
```

Show one with `forge::icons::custom("brand/logo")`, or on a page with `.custom_icon("brand/logo")`.
