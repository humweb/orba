# Orba

A Rust framework for desktop apps with AI built in, on GPUI Kit. The name reads as "Orba: Rust Blocks for Apps". `PLAN.md` records what is built and the known limits of each part; keep it true.

## Making an app with it

```sh
cargo run -p orba-cli -- new my-app          # in the folder the app should be created in
cargo run -p orba-cli -- new my-app --template data
```

The new app has its own `CLAUDE.md`, the guides and the skills. Open the agent there to build the app. To work on an app inside this repository instead, add it under `examples/`.

Guides are in `docs/` (start with `docs/README.md`); skills are in `.claude/skills/`. The Rust in both is compiled by `cargo test -p orba --doc --all-features`, so a guide that stops matching the framework fails the tests.

## Layout

| Path | What |
|---|---|
| `crates/orba` | The app crate: shell, chat, grid, logs, settings, themes, icons, notifications, the shared UI pieces (`ui`, `dialog`, `files`, `format`) and languages (`locale`, strings in `locales/*.toml`). Re-exports the rest. |
| `crates/orba-ai` | Models, tools, the agent loop, structured output, embeddings |
| `crates/orba-acp` | Coding agents over the Agent Client Protocol |
| `crates/orba-mcp` | MCP servers and their skills |
| `crates/orba-data` | SQLite, settings, keychain, vector store, synced documents |
| `crates/orba-db` | SQLite, PostgreSQL, MySQL, SQL Server behind one interface |
| `crates/orba-term` | A terminal: libghostty-vt on a PTY or any byte stream, and its GPUI view (Orba's `terminal` feature; needs Zig 0.15.2) |
| `crates/orba-retrieval`, `orba-sync`, `orba-net`, `orba-server`, `orba-plugin`, `orba-macros` | As named |
| `crates/orba-cli` | The `orba` command: `new`, `templates`, `skills`, `package` |
| `templates/` | The apps `orba new` starts from; real crates, built with the workspace |
| `examples/` | `hello`, `chat`, `gallery`, `patterns` (the design guide's reference app), `studio`, `dbclient`, `ops`, `plugins`, `server`, `terminal`, `stream_bench` |
| `docs/`, `.claude/skills/` | Guides and skills, copied into every new app |
| `site/`, `scripts/site.sh` | The website (mdBook), published to GitHub Pages: a front page (`site/home.md`), the guides, and its look (`site/theme/orba.css`) |
| `scripts/release.sh` | Checks and publishes every crate together |
| `.github/workflows/` | `ci.yml` (tests), `pages.yml` (the website), `release.yml` (publish from a tag) |

## Commands

```sh
cargo check --workspace
cargo test --workspace --all-features     # a few minutes the first time; every feature, as CI does
cargo test -p orba --test data_views     # one test file
cargo test -p orba --doc --all-features  # the guides' and skills' code samples
cargo test -p orba --release --test perf -- --ignored --nocapture --test-threads 1   # performance numbers
cargo run -p dbclient                     # an example
```

Tests marked `#[ignore]` need something outside the repository (database servers in containers, a real agent, an API key) and say what in their attribute.

## How changes are made here

- Verify before claiming. A feature is done when a test that can fail exercises it, and, for anything on screen, when it has been seen working.
- Tests use real things where they can: a real window that is not shown, real child processes, real local servers on port 0. Stand-ins are hand-written against the published protocol, not the library under test.
- Anything that waits on disk or network stays off the UI thread.
- When a part gains or loses a limit, update `PLAN.md` in the same change.
- Text an app shows comes from `crates/orba/locales/en.toml` through `locale::t`, never a literal; add the key to every language file (a test fails otherwise). New screens are built from the pieces in `orba::ui` and follow `docs/design.md`.
- When a public API changes, update the guide and skill that show it; `cargo test -p orba --doc --all-features` says which.
- After changing a guide, a skill or a template, run `ORBA_UPDATE_BUNDLE=1 cargo test -p orba-cli bundle`: the command carries its own copies, and a test fails when they fall behind.
- `scripts/release.sh` checks everything and does a dry run of publishing. `--publish` really publishes, which cannot be undone; do not run that unless asked.
- Comments and messages are written for someone who was not there: say what a thing is for, in plain words.
- Commit each verified step on its own. Do not push or open pull requests unless asked.
