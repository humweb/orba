# Orba guides

Orba ("Orba: Rust Blocks for Apps") is a Rust framework for desktop apps with AI built in. An app made with it runs on the user's machine; a server is optional.

These guides are written to be read by a person or by an AI coding agent. The Rust samples in them are compiled against the framework when its tests run, and the test file in the testing guide is run as well, so what they show is what works.

| Guide | Read it when |
|---|---|
| [Getting started](getting-started.md) | Starting an app, or finding your way around one |
| [Views and state](views.md) | Writing any screen: layout, state, events, background work, common mistakes |
| [The app shell](app-shell.md) | Pages, navigation, commands, menus, notifications, themes, icons |
| [Design standards](design.md) | Making any page: layout, forms, states, dialogs, spacing, colour, wording |
| [Settings](settings.md) | The app's own preferences and its pages in settings |
| [Themes](themes.md) | Themes the app ships, the user's own, sharing them between apps, the theme editor |
| [Languages](localization.md) | Translating the app; plurals, numbers, sizes and times |
| [Data grids and logs](data-grid.md) | Showing, searching, sorting and editing tables of data |
| [The assistant](assistant.md) | Chat, tools the model can call, model providers, structured output, retrieval |
| [Agents and MCP](agents-and-mcp.md) | Claude Code and other coding agents; MCP servers and their skills |
| [Data](data.md) | Local database, settings, credentials, sync, and client databases |
| [Testing](testing.md) | Driving a real window from a test |
| [Packaging](packaging.md) | Building the app you ship |

Where things are:

| Crate | Path in an app | What it is |
|---|---|---|
| `orba` | `orba::` | The app: shell, chat, grid, logs, settings, themes, icons, notifications |
| GPUI Kit | `orba::kit::` | The UI toolkit: `div`, `Render`, `Entity`, `Context`, `Window` |
| Components | `orba::ui::` | Buttons, inputs, dialogs and the rest, plus `Card` and typography |
| `orba-ai` | `orba::ai::` | Models, tools, the agent loop |
| `orba-acp` | `orba::acp::` | Coding agents run as their own program |
| `orba-mcp` | `orba::mcp::` | MCP servers and their skills |
| `orba-data` | `orba::data::` | Local SQLite, settings, credentials, synced documents |
| `orba-db` | `orba::db::` | SQLite, PostgreSQL, MySQL and SQL Server behind one interface |
| `orba-retrieval` | `orba::retrieval::` | Indexing documents for a model to search |
| `orba-sync` | `orba::sync::` | Reconciling offline changes with a server |

## Features

An app turns on the parts it uses in its `Cargo.toml`; the rest are not compiled into it, which keeps it smaller and quicker to build:

```toml
orba = { version = "…", features = ["sqlite", "postgres"] }
```

| Feature | Turns on |
|---|---|
| (none) | The shell, chat, grid, logs, themes, the assistant with its model providers. Settings and chat history are kept in JSON files. |
| `sqlite` | `orba::data::Database`, `SyncStore`, the vector store, and SQLite in `orba::db`. Settings and chat history move into one SQLite file. |
| `postgres`, `mysql`, `sqlserver` | That database in `orba::db` |
| `agents` | Coding agents over ACP (`orba::acp`), and their entries on the settings page |
| `mcp` | MCP servers and their skills (`orba::mcp`) |
| `retrieval` | `orba::retrieval` (also turns on `sqlite`) |
| `sync` | `orba::sync` (also turns on `sqlite`) |
| `terminal` | A terminal (`orba::term`): a local shell or any byte stream, in a view. Building it needs Zig 0.15.2 on `PATH`. |
| `code` | Highlighting code in GPUI Kit's code editor, in the theme's colours. Brings JSON; add the languages an app shows through GPUI Kit's features, such as `gpui-kit = { version = "0.11", features = ["tree-sitter-rust"] }` |
| `full` | All of them |

A guide section that needs a feature says so.

Some guides mention examples such as `examples/dbclient`. Those are in the Orba repository, not in an app made with `orba new`. So is `PLAN.md`, which lists what is built and the known limits of each part.
