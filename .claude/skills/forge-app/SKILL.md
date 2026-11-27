---
name: forge-app
description: Build or change a desktop app made with the Forge framework (Rust, GPUI Kit). Use when starting a Forge app, adding a page, command, menu, notification or theme, or when unsure which part of Forge a task needs.
---

# Building a Forge app

Forge is a Rust framework for desktop apps with AI built in. The UI toolkit is GPUI Kit, which is not widely known: do not guess its API. Read the guide for the part you are working on before writing code.

## How to work

1. Read the guide for the task (table below). The code in the guides is compiled against the framework, so copy its shapes.
2. Make the change in small steps and run `cargo check` after each. The compiler is the fastest way to find a wrong method name.
3. Run the app with `cargo run` when there is something to see.
4. Add or update a test for behaviour that matters (`forge-testing` skill), and run `cargo test`.

The first build takes a few minutes; later ones take seconds. Do not treat a slow first build as a hang.

## Which guide

| Task | Guide | Skill |
|---|---|---|
| New app, project layout, commands | `docs/getting-started.md` | this one |
| Any screen: layout, state, events, async work | `docs/views.md` | `forge-views` |
| Pages, navigation, commands, menus, notifications, themes, icons | `docs/app-shell.md` | this one |
| Tables: search, sort, edit, undo, save | `docs/data-grid.md` | `forge-data-grid` |
| Chat, tools the model calls, model providers | `docs/assistant.md` | `forge-assistant` |
| Claude Code and other agents, MCP servers and skills | `docs/agents-and-mcp.md` | `forge-assistant` |
| Local database, settings, credentials, sync, other databases | `docs/data.md` | `forge-data` |
| Tests that drive a window | `docs/testing.md` | `forge-testing` |
| Shipping | `docs/packaging.md` | this one |

## The shape of an app

```rust,no_run
use forge::chat::ChatShell;
use forge::icons::Lucide;
use forge::kit::*;
use forge::shell::AppShell;
use forge::ui::StyledExt as _;
use forge::{Forge, Plugin, Registry};

struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().p_6().child("Welcome")
    }
}

/// Everything the app adds to Forge: commands, tools, providers.
struct App;

impl Plugin for App {
    fn id(&self) -> &'static str {
        "app"
    }

    fn register(&self, registry: &mut Registry) {
        registry.command("hello", "Say hello", |window, cx| forge::notify::info("Hello", window, cx));
    }
}

fn main() -> anyhow::Result<()> {
    Forge::new("My App").local_data("my-app")?.plugin(App).run(|window, cx| {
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
- Before promising a feature, check that Forge has it. If the guides do not show it, say so rather than inventing an API.
