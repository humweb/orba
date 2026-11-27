# Template App

A desktop app built with Forge, a Rust framework for desktop apps with AI built in. The UI toolkit is GPUI Kit, reached as `forge::kit` and `forge::ui`.

## Commands

```sh
cargo check     # does it compile; run this after every change
cargo run       # run the app
cargo test      # run the tests
```

The first build takes a few minutes. Later builds take seconds.

## Before writing code

GPUI Kit's API is not widely known, so do not write it from memory. The guides in `docs/` were compiled against the framework and show what works:

| Working on | Read |
|---|---|
| Anything, to find your way | `docs/README.md`, `docs/getting-started.md` |
| A screen: layout, state, events, loading | `docs/views.md` |
| Pages, navigation, commands, notifications, themes | `docs/app-shell.md` |
| Tables of data, editing, logs | `docs/data-grid.md` |
| Chat, tools the model calls, model providers | `docs/assistant.md` |
| Claude Code and other agents, MCP | `docs/agents-and-mcp.md` |
| Databases, settings, credentials, sync | `docs/data.md` |
| Tests | `docs/testing.md` |
| Shipping | `docs/packaging.md` |

Skills in `.claude/skills/` (`forge-app`, `forge-views`, `forge-data-grid`, `forge-assistant`, `forge-data`, `forge-testing`) carry the checklists for each kind of work.

## Rules

- Work in small steps and run `cargo check` after each.
- If the guides do not show a way to do something, say so. Do not invent an API.
- After changing state in a view, call `cx.notify()`.
- Colours come from `cx.theme()`, so light and dark both work.
- Do not make the window wait: network calls, other people's databases and anything slow go in `cx.spawn`. A quick read of the app's own small SQLite table in a handler is fine. Never query in `render`.
- Tests live in `tests/` and import from the app's library, so keep views and stores in `src/lib.rs` and its modules, with `src/main.rs` only starting the app.
- The guides mention examples "in the Forge repository". Those are not in this project.
- Secrets go in the system keychain (`AppSecrets`), never in settings, files or source.
- Bind values in SQL. Never paste them into a statement.
- Anything the assistant can do that changes, deletes, sends or spends is a tool marked `requires_approval`.
- The app's data folder and keychain entries are named by the id passed to `local_data`. Do not change it.
