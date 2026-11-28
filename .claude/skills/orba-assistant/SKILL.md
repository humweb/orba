---
name: orba-assistant
description: Add or change AI features in an Orba app: a chat page, tools the model can call, model providers, structured output, document search, coding agents such as Claude Code over ACP, MCP servers and their skills. Use for anything involving a model.
---

# AI in an Orba app

Read `docs/assistant.md` for chat, tools and providers, and `docs/agents-and-mcp.md` for coding agents and MCP.

## A chat page with a tool

```rust,no_run
use orba::ai::tool;
use orba::chat::ChatShell;
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::AppShell;
use orba::{Orba, Plugin, Registry};

/// Convert an amount between two currencies. Call this whenever the
/// user asks what an amount is worth in another currency.
#[tool]
async fn convert(
    /// The amount to convert.
    amount: f64,
    /// Three-letter code of the currency it is in, such as USD.
    from: String,
    /// Three-letter code of the currency wanted.
    to: String,
) -> anyhow::Result<String> {
    Ok(format!("{amount} {from} is about {} {to}", amount * 0.9))
}

struct Tools;

impl Plugin for Tools {
    fn id(&self) -> &'static str {
        "app.tools"
    }

    fn register(&self, registry: &mut Registry) {
        registry.tool(convert_tool());
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("My App").local_data("my-app")?.plugin(Tools).run(|window, cx| {
        AppShell::new("My App", window, cx)
            .page("assistant", "Assistant", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
            .icon(Lucide::Bot)
            .with_settings()
    });
    Ok(())
}
```

## What to remember

- The chat uses the model the user chose in Settings. The app needs `local_data(...)` and `.with_settings()` for that to exist. Do not hard-code API keys.
- A tool's doc comment is its description for the model: say what it does and when to call it. Document each argument.
- `#[tool]` on `fn name` generates `name_tool()`. Register it in a plugin.
- `#[tool(requires_approval)]` for anything that changes, deletes, sends or spends. The chat then asks the user first.
- Tools return text. Keep it short: it is sent to the model again on every later turn.
- Tool bodies run off the UI thread and may be async. They cannot touch views. A tool reaches the app's store through a `static OnceLock` set in `main`, and a page that shows data a tool may change checks a write counter on a timer: both patterns are in `docs/assistant.md` under "A tool that uses the app's data".
- Default model for Claude is `claude-opus-5-5`. Let the user choose in Settings rather than fixing a model in code.
- For Claude Code, Codex, Gemini CLI or OpenCode as the model, use `orba::acp::AcpAgent` (feature `agents`; then offered in Settings). Such an agent uses its own tools, not the app's.
- For an MCP server (feature `mcp`), `registry.mcp_server(McpServer::spawn_blocking(name, command)?)`. Its tools ask for approval per call.
- For tests use `orba::ai::MockModel::default()`; never call a real model from a test.
