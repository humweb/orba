use forge::ai::{Anthropic, MockModel, NoArgs, OpenAiCompatible, RemoteModel, Tool};
use forge::chat::ChatShell;
use forge::data::{ChatStore, Database, app_data_dir};
use forge::mcp::McpServer;
use forge::{Forge, Plugin, Registry};

/// Contributes the chat model, chosen from the environment:
/// `FORGE_SERVER_URL` (with `FORGE_SERVER_TOKEN`) selects a Forge server,
/// `ANTHROPIC_API_KEY` Claude, `OLLAMA_MODEL` a local Ollama model, and with
/// none set an offline mock replies.
struct Models;

impl Plugin for Models {
    fn id(&self) -> &'static str {
        "example.models"
    }

    fn register(&self, registry: &mut Registry) {
        if let Ok(url) = std::env::var("FORGE_SERVER_URL") {
            let mut server = RemoteModel::new(url);
            if let Ok(token) = std::env::var("FORGE_SERVER_TOKEN") {
                server = server.token(token);
            }
            registry.model(server);
        } else if let Ok(claude) = Anthropic::from_env() {
            registry.model(claude);
        } else if let Ok(model) = std::env::var("OLLAMA_MODEL") {
            registry.model(OpenAiCompatible::ollama(model));
        } else {
            registry.model(MockModel::default());
        }
    }
}

/// Contributes a tool the model can call to learn the current time.
struct Clock;

impl Plugin for Clock {
    fn id(&self) -> &'static str {
        "example.clock"
    }

    fn register(&self, registry: &mut Registry) {
        registry.tool(Tool::new(
            "current_time",
            "Get the current time. Call this whenever the user asks what time or date it is.",
            |_: NoArgs| async {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
                Ok(format!("{} seconds since the Unix epoch (UTC)", now.as_secs()))
            },
        ));
    }
}

/// Contributes a tool with a side effect, so each call asks the user first.
struct Bell;

impl Plugin for Bell {
    fn id(&self) -> &'static str {
        "example.bell"
    }

    fn register(&self, registry: &mut Registry) {
        let ring = Tool::new(
            "ring_bell",
            "Ring the terminal bell to get the user's attention. Call this only when the user asks for it.",
            |_: NoArgs| async {
                print!("\x07");
                Ok("The bell rang.".to_owned())
            },
        );
        registry.tool(ring.requires_approval(true));
    }
}

/// Connects the MCP server named by `FORGE_MCP_SERVER`, a command line such
/// as `npx -y @modelcontextprotocol/server-filesystem /tmp`, if it is set.
struct Mcp;

impl Plugin for Mcp {
    fn id(&self) -> &'static str {
        "example.mcp"
    }

    fn register(&self, registry: &mut Registry) {
        let Ok(command_line) = std::env::var("FORGE_MCP_SERVER") else { return };
        let mut words = command_line.split_whitespace();
        let Some(program) = words.next() else { return };
        let mut command = tokio::process::Command::new(program);
        command.args(words);
        match McpServer::spawn_blocking("server", command) {
            Ok(server) => {
                registry.mcp_server(server);
            }
            Err(error) => eprintln!("MCP server not connected: {error:#}"),
        }
    }
}

/// Opens the history database: `FORGE_CHAT_DB` if set, otherwise the user's app data folder.
fn open_history() -> anyhow::Result<ChatStore> {
    let path = match std::env::var_os("FORGE_CHAT_DB") {
        Some(path) => path.into(),
        None => app_data_dir("forge-chat")?.join("chat.db"),
    };
    ChatStore::new(Database::open(path)?)
}

fn main() -> anyhow::Result<()> {
    Forge::new("Forge Chat").plugin(Models).plugin(Clock).plugin(Bell).plugin(Mcp).chat_history(open_history()?).run(ChatShell::new);
    Ok(())
}
