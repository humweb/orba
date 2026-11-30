# Orba

[![CI](https://github.com/humweb/orba/actions/workflows/ci.yml/badge.svg)](https://github.com/humweb/orba/actions/workflows/ci.yml)
[![Guides](https://img.shields.io/badge/guides-humweb.github.io%2Forba-2b46d9)](https://humweb.github.io/orba/)
[![Rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-f0a92b)](rust-toolchain.toml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-161a33)](LICENSE)

**Orba: Rust Blocks for Apps.** A framework for building desktop apps in Rust, with AI built in.

An Orba app is a native program that runs on the user's own machine. It has a real UI, keeps its data locally, talks to model providers directly with the user's own key, and needs no server. A server is there if you want one.

> **Status: early.** Orba is not yet on crates.io. It is developed and run on macOS. Its tests also pass on Linux, and all but one on Windows, but no app has been run on either. [`PLAN.md`](PLAN.md) lists what is built and the known limits of every part, plainly.

## What you get

| | |
|---|---|
| **UI** | [GPUI Kit](https://crates.io/crates/gpui-kit) components, an app shell with pages, a command palette and settings, light and dark themes that apps share and users can edit, every Lucide icon, notifications |
| **Data views** | A grid that stays fast at 200,000 rows, with search, sort, typed in-cell editors, undo, and keyboard editing; a log viewer |
| **Assistant** | A complete chat view: streaming, tools with approval, attachments, reasoning, usage, saved conversations |
| **Models** | Anthropic, OpenAI, xAI, Gemini, Mistral, DeepSeek, Groq, OpenRouter, Ollama, chosen by the user in the app; keys kept in the system keychain |
| **Agents** | Claude Code, Codex, Gemini CLI, OpenCode or any agent that speaks the Agent Client Protocol, used as the model behind a chat |
| **Tools** | Plain Rust functions the model can call, MCP servers, and the skills MCP servers publish |
| **Local data** | SQLite with migrations, settings, credentials, a vector store, documents that sync when back online |
| **Databases** | SQLite, PostgreSQL, MySQL and SQL Server behind one interface, with bound parameters and transactions |
| **Server (optional)** | A model proxy with auth, usage tracking and limits, TLS, and Anthropic- and OpenAI-compatible endpoints |

## A first app

Orba needs Rust 1.100 or later.

```sh
git clone https://github.com/humweb/orba.git && cd orba
cargo run -p orba-cli -- new my-app       # run this in the folder to create the app in
cd my-app && cargo run
```

That gives you an app with pages, an assistant, a tool the assistant can call, and a settings page. This is all of it:

```rust,no_run
use orba::ai::tool;
use orba::chat::ChatShell;
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::AppShell;
use orba::ui::StyledExt as _;
use orba::{Orba, Plugin, Registry};

/// Get the current date and time. Call this whenever the user asks what
/// the time or date is.
#[tool]
fn current_time() -> anyhow::Result<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(format!("{} seconds since the Unix epoch (UTC)", now.as_secs()))
}

struct Tools;

impl Plugin for Tools {
    fn id(&self) -> &'static str {
        "app.tools"
    }

    fn register(&self, registry: &mut Registry) {
        registry.tool(current_time_tool());
    }
}

struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().p_6().child("Welcome")
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("My App").local_data("my-app")?.plugin(Tools).run(|window, cx| {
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

Other starting points: `orba new my-console --template data` (a table of records and a log, no AI) and `--template minimal` (one window, one view).

## Building apps with an AI coding agent

Every app made with `orba new` comes with a `CLAUDE.md`, the guides, and skills for Claude Code, so an agent opened in the project knows the framework:

```sh
cd my-app && claude       # then ask for the app you want
```

The code in the guides and skills is compiled with Orba's tests, so they cannot drift from the framework. `orba skills` brings an existing app's copy up to date.

## Guides

Also as a website: <https://humweb.github.io/orba/>.

| Guide | Covers |
|---|---|
| [Getting started](docs/getting-started.md) | A new app, and finding your way around one |
| [Views and state](docs/views.md) | Layout, state, events, background work, common mistakes |
| [The app shell](docs/app-shell.md) | Pages, navigation, commands, menus, notifications, themes, icons |
| [Themes](docs/themes.md) | Themes the app ships, the user's own, sharing them between apps, the theme editor |
| [Data grids and logs](docs/data-grid.md) | Tables: search, sort, edit, undo, save |
| [The assistant](docs/assistant.md) | Chat, tools, model providers, structured output, retrieval |
| [Agents and MCP](docs/agents-and-mcp.md) | Coding agents, MCP servers and their skills |
| [Data](docs/data.md) | Local database, settings, credentials, sync, other databases |
| [Testing](docs/testing.md) | Driving a real window from a test |
| [Packaging](docs/packaging.md) | Building the app you ship |

## Examples

```sh
cargo run -p studio       # a standalone app: assistant, synced notes, settings
cargo run -p dbclient     # a database client: browse, edit and query any of the four databases
cargo run -p ops          # a cluster console in the style of Lens, on sample data
cargo run -p gallery      # the components
```

Also `hello`, `chat`, `plugins`, `server` and `stream_bench`, all in [`examples/`](examples).

## The crates

App authors depend on `orba`, which re-exports the rest.

| Crate | What it is |
|---|---|
| `orba` | The app: shell, chat, grid, logs, settings, themes, icons, notifications |
| `orba-ai` | Models, tools, the agent loop, structured output, embeddings |
| `orba-acp` | Coding agents over the Agent Client Protocol |
| `orba-mcp` | MCP servers and their skills |
| `orba-data` | SQLite, settings, keychain, vector store, synced documents |
| `orba-db` | SQLite, PostgreSQL, MySQL, SQL Server behind one interface |
| `orba-retrieval` | Indexing documents for a model to search |
| `orba-sync` | Reconciling offline changes with a server |
| `orba-net` | Typed calls and streams between app and server |
| `orba-server` | The optional server |
| `orba-plugin` | Plugins written in JavaScript |
| `orba-macros` | The `#[tool]` macro |
| `orba-cli` | The `orba` command: `new`, `templates`, `skills`, `package` |

## Working on Orba

```sh
cargo test --workspace          # a few minutes the first time
cargo test -p orba --doc        # the code samples in the guides, skills and this file
```

[`CLAUDE.md`](CLAUDE.md) has the layout and how changes are made here.

## Licence

Apache-2.0. See [`LICENSE`](LICENSE).
