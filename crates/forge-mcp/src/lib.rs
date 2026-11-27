//! Forge MCP: connects to Model Context Protocol servers and exposes their
//! tools through the same [`Tool`] interface as tools written in Rust.
//!
//! A server can also publish [skills](skills): instructions for a kind
//! of task, with the files they refer to, which a model loads only when
//! it takes on that task. [`McpServer::skill_tools`] gives a model the
//! means to do that.

mod skills;

pub use skills::{Skill, SkillFile};

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use forge_ai::{Tool, runtime};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{Peer, RunningService};
use rmcp::transport::{IntoTransport, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt as _};
use serde_json::Value;
use tokio::process::Command;

/// The longest tool name model providers accept.
const MAX_TOOL_NAME: usize = 64;

/// A connection to one MCP server.
///
/// The server is stopped when the last clone of this handle and every tool
/// made from it are dropped, or when [`Self::shutdown`] is called. Call
/// `shutdown` before the app exits: handles that are still alive when the
/// process ends are never dropped, which would leave a child server running.
#[derive(Clone)]
pub struct McpServer {
    name: String,
    peer: Peer<RoleClient>,
    /// Owns the connection and, for a spawned server, its child process.
    service: Arc<tokio::sync::Mutex<Option<RunningService<RoleClient, ()>>>>,
    tools: Arc<Vec<rmcp::model::Tool>>,
    call_timeout: Duration,
}

impl McpServer {
    /// Starts `command` as a child process and connects over its stdin and
    /// stdout. `name` identifies the server in tool names.
    pub async fn spawn(name: impl Into<String>, command: Command) -> anyhow::Result<Self> {
        let name = name.into();
        // The connection's background tasks need Tokio, whatever executor the
        // caller is on.
        runtime()
            .spawn(async move {
                let transport = TokioChildProcess::new(command)
                    .with_context(|| format!("could not start MCP server `{name}`"))?;
                Self::start(name, transport).await
            })
            .await?
    }

    /// Like [`Self::spawn`], for code that is not async, such as app startup.
    /// Must not be called from inside an async task.
    pub fn spawn_blocking(name: impl Into<String>, command: Command) -> anyhow::Result<Self> {
        runtime().block_on(Self::spawn(name, command))
    }

    /// Connects over an existing transport, such as an in-memory pipe or a socket.
    pub async fn connect<T, E, A>(name: impl Into<String>, transport: T) -> anyhow::Result<Self>
    where
        T: IntoTransport<RoleClient, E, A> + Send + 'static,
        E: std::error::Error + Send + Sync + 'static,
        A: 'static,
    {
        let name = name.into();
        runtime().spawn(Self::start(name, transport)).await?
    }

    async fn start<T, E, A>(name: String, transport: T) -> anyhow::Result<Self>
    where
        T: IntoTransport<RoleClient, E, A>,
        E: std::error::Error + Send + Sync + 'static,
    {
        let service = ()
            .serve(transport)
            .await
            .map_err(|error| anyhow!("could not initialize MCP server `{name}`: {error}"))?;
        let tools = service
            .list_all_tools()
            .await
            .map_err(|error| anyhow!("could not list the tools of MCP server `{name}`: {error}"))?;
        Ok(Self {
            name,
            peer: service.peer().clone(),
            service: Arc::new(tokio::sync::Mutex::new(Some(service))),
            tools: Arc::new(tools),
            call_timeout: Duration::from_secs(120),
        })
    }

    /// How long one tool call may take before it fails. Two minutes by default.
    pub fn call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Closes the connection and stops a spawned server, killing it if it
    /// does not exit. Tools from this server fail after this. Safe to call
    /// more than once.
    pub async fn shutdown(&self) {
        let service = self.service.clone();
        let stop = async move {
            if let Some(service) = service.lock().await.take() {
                let _ = service.cancel().await;
            }
        };
        let _ = runtime().spawn(stop).await;
    }

    /// Like [`Self::shutdown`], for code that is not async, such as app exit.
    /// Must not be called from inside an async task.
    pub fn shutdown_blocking(&self) {
        runtime().block_on(self.shutdown());
    }

    /// The server's tools, each requiring the user's approval per call.
    ///
    /// An MCP server is separate code that can do anything its process can,
    /// and what it says about its own tools, including "read-only" hints, is
    /// not verified. Approval is therefore the default.
    pub fn tools(&self) -> Vec<Tool> {
        self.build_tools(true)
    }

    /// The server's tools without approval prompts. Use only for servers you
    /// control and whose every tool is safe to run unattended.
    pub fn trusted_tools(&self) -> Vec<Tool> {
        self.build_tools(false)
    }

    fn build_tools(&self, requires_approval: bool) -> Vec<Tool> {
        self.tools
            .iter()
            .map(|tool| {
                let server = self.clone();
                let remote_name = tool.name.to_string();
                let description = tool
                    .description
                    .as_deref()
                    .or(tool.title.as_deref())
                    .unwrap_or_default()
                    .to_owned();
                let schema = Value::Object((*tool.input_schema).clone());
                Tool::raw(tool_name(&self.name, &remote_name), description, schema, move |input| {
                    let server = server.clone();
                    let remote_name = remote_name.clone();
                    async move { server.call(remote_name, input).await }
                })
                .requires_approval(requires_approval)
            })
            .collect()
    }

    async fn call(&self, tool: String, input: Value) -> anyhow::Result<String> {
        let mut params = CallToolRequestParams::new(tool.clone());
        match input {
            Value::Object(arguments) => params = params.with_arguments(arguments),
            Value::Null => {}
            other => bail!("tool input must be a JSON object, got {other}"),
        }
        let result = tokio::time::timeout(self.call_timeout, self.peer.call_tool(params))
            .await
            .map_err(|_| anyhow!("`{tool}` did not answer within {:?}", self.call_timeout))?
            .map_err(|error| anyhow!("MCP server `{}` failed: {error}", self.name))?;
        let failed = result.is_error == Some(true);
        let text = result_text(result);
        if failed { Err(anyhow!("{text}")) } else { Ok(text) }
    }
}

/// The name a server's tool is given on the model side: unique across servers
/// and limited to the characters and length providers accept.
fn tool_name(server: &str, tool: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
    };
    let mut name = format!("mcp__{}__{}", clean(server), clean(tool));
    name.truncate(MAX_TOOL_NAME);
    name
}

/// Flattens a tool result into text for the model. Content that is not text
/// is named rather than dropped silently.
fn result_text(result: CallToolResult) -> String {
    let parts: Vec<String> = result
        .content
        .into_iter()
        .map(|block| match block {
            ContentBlock::Text(text) => text.text,
            ContentBlock::Image(_) => "[image omitted]".to_owned(),
            ContentBlock::Audio(_) => "[audio omitted]".to_owned(),
            ContentBlock::Resource(_) => "[embedded resource omitted]".to_owned(),
            ContentBlock::ResourceLink(link) => format!("[resource: {}]", link.uri),
            _ => "[unsupported content omitted]".to_owned(),
        })
        .collect();
    match (parts.is_empty(), result.structured_content) {
        (true, Some(structured)) => structured.to_string(),
        _ => parts.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::tool_name;

    #[test]
    fn tool_names_are_namespaced_sanitized_and_bounded() {
        assert_eq!(tool_name("files", "read"), "mcp__files__read");
        assert_eq!(tool_name("my server", "ns/tool.v2"), "mcp__my_server__ns_tool_v2");
        assert_eq!(tool_name("s", &"x".repeat(200)).len(), 64);
    }
}
