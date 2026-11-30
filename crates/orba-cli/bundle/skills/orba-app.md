---
name: orba-app
description: Build or change a desktop app made with the Orba framework (Rust, GPUI Kit). Use when starting an Orba app, adding a page, command, menu, notification or theme, or when unsure which part of Orba a task needs.
---

# Building an Orba app

Orba is a Rust framework for desktop apps with AI built in. The UI toolkit is GPUI Kit, which is not widely known: do not guess its API. Read the guide for the part you are working on before writing code.

## How to work

1. Read the guide for the task (table below). The code in the guides is compiled against the framework, so copy its shapes.
2. Make the change in small steps and run `cargo check` after each. The compiler is the fastest way to find a wrong method name.
3. Run the app with `cargo run` when there is something to see.
4. Add or update a test for behaviour that matters (`orba-testing` skill), and run `cargo test`.

The first build takes a few minutes; later ones take seconds. Do not treat a slow first build as a hang.

## Which guide

| Task | Guide | Skill |
|---|---|---|
| New app, project layout, commands | `docs/getting-started.md` | this one |
| Any screen: layout, state, events, async work | `docs/views.md` | `orba-views` |
| Pages, navigation, commands, menus, notifications, themes, icons | `docs/app-shell.md` | this one |
| Themes: shipping them, the user's own, sharing between apps, the editor | `docs/themes.md` | this one |
| Tables: search, sort, edit, undo, save | `docs/data-grid.md` | `orba-data-grid` |
| Chat, tools the model calls, model providers | `docs/assistant.md` | `orba-assistant` |
| Claude Code and other agents, MCP servers and skills | `docs/agents-and-mcp.md` | `orba-assistant` |
| Local database, settings, credentials, sync, other databases | `docs/data.md` | `orba-data` |
| Tests that drive a window | `docs/testing.md` | `orba-testing` |
| Shipping | `docs/packaging.md` | this one |

## The shape of an app

```rust,no_run
use orba::chat::ChatShell;
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::AppShell;
use orba::ui::StyledExt as _;
use orba::{Orba, Plugin, Registry};

struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().p_6().child("Welcome")
    }
}

/// Everything the app adds to Orba: commands, tools, providers.
struct App;

impl Plugin for App {
    fn id(&self) -> &'static str {
        "app"
    }

    fn register(&self, registry: &mut Registry) {
        registry.command("hello", "Say hello", |window, cx| orba::notify::info("Hello", window, cx));
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("My App").local_data("my-app")?.plugin(App).run(|window, cx| {
        AppShell::new("My App", window, cx)
            .page("home", "Home", |_, cx| cx.new(|_| Home).into())
            .icon(Lucide::House)
            .page("assistant", "Assistant", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
            .icon(Lucide::Bot)
            .with_settings()
    });
    Ok(())
}
```

## Rules

- A page is a struct that implements `Render`, added with `.page(id, title, |window, cx| cx.new(|cx| Page::new(window, cx)).into())`.
- Put each page in its own file once `main.rs` passes a couple of hundred lines.
- The name given to `local_data` names the user's data folder and keychain entries. Never change it in an app that has users.
- Colours come from `cx.theme()`, never literals, so light and dark both work.
- Never block the UI thread: database and network calls go in `cx.spawn` (see `docs/views.md`).
- Secrets go in the keychain (`AppSecrets`), never in settings, files or source.
- `Lucide::Name` icons must exist; a wrong name is a compile error. Names are lucide.dev names in CamelCase.
- Before promising a feature, check that Orba has it. If the guides do not show it, say so rather than inventing an API.
