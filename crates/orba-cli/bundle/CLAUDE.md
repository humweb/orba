# Template App

A desktop app built with Orba, a Rust framework for desktop apps with AI built in. The UI toolkit is GPUI Kit, reached as `orba::kit` and `orba::ui`.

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
| Any page: layout, forms, empty and error states, dialogs, wording | `docs/design.md` |
| The app's own preferences and settings pages | `docs/settings.md` |
| Other languages; plurals, numbers, sizes, times | `docs/localization.md` |
| Themes: the app's own, the user's, sharing them between apps | `docs/themes.md` |
| Tables of data, editing, logs | `docs/data-grid.md` |
| Chat, tools the model calls, model providers | `docs/assistant.md` |
| Claude Code and other agents, MCP | `docs/agents-and-mcp.md` |
| Databases, settings, credentials, sync | `docs/data.md` |
| Tests | `docs/testing.md` |
| Shipping | `docs/packaging.md` |

Skills in `.claude/skills/` (`orba-app`, `orba-views`, `orba-data-grid`, `orba-assistant`, `orba-data`, `orba-testing`, `orba-design`) carry the checklists for each kind of work.

## Rules

- Work in small steps and run `cargo check` after each.
- If the guides do not show a way to do something, say so. Do not invent an API.
- After changing state in a view, call `cx.notify()`.
- Colours come from `cx.theme()`, so light and dark both work.
- Build pages from the shared pieces (`Page`, `Section`, `EmptyState`, `segmented`, `select`, `orba::dialog`), not by hand; `docs/design.md` lists them. Gaps come from `orba::ui::space`.
- Text the user reads comes from the app's language file through `orba::locale::t`, called in `render`.
- A view that loads what it shows uses `orba::task::Loader`, not a hand-kept busy flag and counter. What should survive a restart (open tabs, a pane's width) goes through `orba::memory`.
- Do not make the window wait: network calls, other people's databases and anything slow go in `cx.spawn`. A quick read of the app's own small SQLite table in a handler is fine. Never query in `render`.
- Tests live in `tests/` and import from the app's library, so keep views and stores in `src/lib.rs` and its modules, with `src/main.rs` only starting the app.
- The guides mention examples "in the Orba repository". Those are not in this project.
- Secrets go in the system keychain (`AppSecrets`), never in settings, files or source.
- Bind values in SQL. Never paste them into a statement.
- Anything the assistant can do that changes, deletes, sends or spends is a tool marked `requires_approval`.
- The app's data folder and keychain entries are named by the id passed to `local_data`. Do not change it.
