# Forge

A Rust framework for desktop apps with AI built in, on GPUI Kit. "Forge" is a working name. `PLAN.md` records what is built and the known limits of each part; keep it true.

## Making an app with it

```sh
cargo run -p forge-cli -- new my-app          # in the folder the app should be created in
cargo run -p forge-cli -- new my-app --template data
```

The new app has its own `CLAUDE.md`, the guides and the skills. Open the agent there to build the app. To work on an app inside this repository instead, add it under `examples/`.

Guides are in `docs/` (start with `docs/README.md`); skills are in `.claude/skills/`. The Rust in both is compiled by `cargo test -p forge --doc`, so a guide that stops matching the framework fails the tests.

## Layout

| Path | What |
|---|---|
| `crates/forge` | The app crate: shell, chat, grid, logs, settings, themes, icons, notifications. Re-exports the rest. |
| `crates/forge-ai` | Models, tools, the agent loop, structured output, embeddings |
| `crates/forge-acp` | Coding agents over the Agent Client Protocol |
| `crates/forge-mcp` | MCP servers and their skills |
| `crates/forge-data` | SQLite, settings, keychain, vector store, synced documents |
| `crates/forge-db` | SQLite, PostgreSQL, MySQL, SQL Server behind one interface |
| `crates/forge-retrieval`, `forge-sync`, `forge-net`, `forge-server`, `forge-plugin`, `forge-macros` | As named |
| `crates/forge-cli` | The `forge` command: `new`, `templates`, `skills`, `package` |
| `templates/` | The apps `forge new` starts from; real crates, built with the workspace |
| `examples/` | `hello`, `chat`, `gallery`, `studio`, `dbclient`, `ops`, `plugins`, `server`, `stream_bench` |
| `docs/`, `.claude/skills/` | Guides and skills, copied into every new app |

## Commands

```sh
cargo check --workspace
cargo test --workspace                    # a few minutes the first time
cargo test -p forge --test data_views     # one test file
cargo test -p forge --doc                 # the guides' and skills' code samples
cargo test -p forge --release --test perf -- --ignored --nocapture --test-threads 1   # performance numbers
cargo run -p dbclient                     # an example
```

Tests marked `#[ignore]` need something outside the repository (database servers in containers, a real agent, an API key) and say what in their attribute.

## How changes are made here

- Verify before claiming. A feature is done when a test that can fail exercises it, and, for anything on screen, when it has been seen working.
- Tests use real things where they can: a real window that is not shown, real child processes, real local servers on port 0. Stand-ins are hand-written against the published protocol, not the library under test.
- Anything that waits on disk or network stays off the UI thread.
- When a part gains or loses a limit, update `PLAN.md` in the same change.
- When a public API changes, update the guide and skill that show it; `cargo test -p forge --doc` says which.
- Comments and messages are written for someone who was not there: say what a thing is for, in plain words.
- Commit each verified step on its own. Do not push or open pull requests unless asked.
