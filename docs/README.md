# Forge guides

Forge is a Rust framework for desktop apps with AI built in. An app made with it runs on the user's machine; a server is optional.

These guides are written to be read by a person or by an AI coding agent. The Rust samples in them are compiled against the framework when its tests run, and the test file in the testing guide is run as well, so what they show is what works.

| Guide | Read it when |
|---|---|
| [Getting started](getting-started.md) | Starting an app, or finding your way around one |
| [Views and state](views.md) | Writing any screen: layout, state, events, background work, common mistakes |
| [The app shell](app-shell.md) | Pages, navigation, commands, menus, notifications, themes, icons |
| [Data grids and logs](data-grid.md) | Showing, searching, sorting and editing tables of data |
| [The assistant](assistant.md) | Chat, tools the model can call, model providers, structured output, retrieval |
| [Agents and MCP](agents-and-mcp.md) | Claude Code and other coding agents; MCP servers and their skills |
| [Data](data.md) | Local database, settings, credentials, sync, and client databases |
| [Testing](testing.md) | Driving a real window from a test |
| [Packaging](packaging.md) | Building the app you ship |

Where things are:

| Crate | Path in an app | What it is |
|---|---|---|
| `forge` | `forge::` | The app: shell, chat, grid, logs, settings, themes, icons, notifications |
| GPUI Kit | `forge::kit::` | The UI toolkit: `div`, `Render`, `Entity`, `Context`, `Window` |
| Components | `forge::ui::` | Buttons, inputs, dialogs and the rest, plus `Card` and typography |
| `forge-ai` | `forge::ai::` | Models, tools, the agent loop |
| `forge-acp` | `forge::acp::` | Coding agents run as their own program |
| `forge-mcp` | `forge::mcp::` | MCP servers and their skills |
| `forge-data` | `forge::data::` | Local SQLite, settings, credentials, synced documents |
| `forge-db` | `forge::db::` | SQLite, PostgreSQL, MySQL and SQL Server behind one interface |
| `forge-retrieval` | `forge::retrieval::` | Indexing documents for a model to search |
| `forge-sync` | `forge::sync::` | Reconciling offline changes with a server |

Some guides mention examples such as `examples/dbclient`. Those are in the Forge repository, not in an app made with `forge new`. So is `PLAN.md`, which lists what is built and the known limits of each part.
