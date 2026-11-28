# Agents and MCP

Coding agents need Orba's `agents` feature; MCP servers need `mcp`.

## Coding agents

Claude Code, Codex, Gemini CLI, OpenCode and other agents that speak the [Agent Client Protocol](https://agentclientprotocol.com) can be used as the model behind a chat. The agent runs as its own program with its own tools and sign-in. The chat shows what it says and does, and asks the user when it wants permission.

They are on the settings page already. In code:

```rust
use std::sync::Arc;

use orba::acp::AcpAgent;
use orba::chat::ChatShell;
use orba::kit::*;

fn coding_chat(window: &mut Window, cx: &mut App) -> Entity<ChatShell> {
    let agent = AcpAgent::claude_code()
        // The folder it reads, changes and runs things in.
        .cwd("/path/to/project");
    cx.new(|cx| ChatShell::with_model(Arc::new(agent), window, cx))
}
```

| Agent | Constructor | Needs |
|---|---|---|
| Claude Code | `AcpAgent::claude_code()` | Node.js, and Claude Code signed in on the machine |
| Codex | `AcpAgent::codex()` | Node.js, and a Codex sign-in |
| Gemini CLI | `AcpAgent::gemini()` | `gemini` installed and signed in |
| OpenCode | `AcpAgent::opencode()` | `opencode` installed |
| Any other | `AcpAgent::new("Name", "program").arg("--acp")` | The program on the user's path |

`.model("...")` and `.mode("...")` choose among what the agent offers; `.protocol(2)` asks for version 2 of the protocol where the agent has it. Typing `/` in the chat offers the agent's commands once it has started.

The app's own tools are not passed to such an agent: it uses its own.

## MCP servers

An MCP server's tools become tools the assistant can call.

```rust,no_run
use orba::mcp::McpServer;
use orba::{Plugin, Registry};
use tokio::process::Command;

struct Files;

impl Plugin for Files {
    fn id(&self) -> &'static str {
        "app.files"
    }

    fn register(&self, registry: &mut Registry) {
        let mut command = Command::new("npx");
        command.args(["-y", "@modelcontextprotocol/server-filesystem", "/Users/me/Documents"]);
        match McpServer::spawn_blocking("files", command) {
            // Each call asks the user first. `trusted_tools()` does not.
            Ok(server) => {
                registry.mcp_server(server);
            }
            Err(error) => eprintln!("{error:#}"),
        }
    }
}
```

`registry.mcp_server(server)` adds the server's tools to every chat, each asking for approval. An app that uses `tokio::process::Command` directly needs `tokio` in its `Cargo.toml`.

## Skills from MCP servers

A server can publish skills: written procedures for a kind of task, with supporting files. The model sees only their names and descriptions until it loads one.

```rust
use orba::ai::Tool;
use orba::mcp::McpServer;

async fn skills_for_the_model(server: &McpServer) -> anyhow::Result<Vec<Tool>> {
    // One tool that loads a skill, described with the list of skills, and
    // one that reads a loaded skill's files. Empty if the server has none.
    server.skill_tools().await
}

async fn list(server: &McpServer) -> anyhow::Result<()> {
    for skill in server.skills().await? {
        println!("{}: {}", skill.name, skill.description);
    }
    Ok(())
}
```

Every file is checked against what the server listed before it is used; a skill that changed since it was listed is refused. Loading asks the user each time.
