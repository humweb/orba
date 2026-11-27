//! A model served by a Forge server (`forge-server`), which holds the
//! provider API key so the desktop app never has to.

use anyhow::anyhow;
use serde::{Deserialize, Serialize};

use crate::sse::stream_sse;
use crate::{ChatMessage, ChatModel, Event, EventStream, Request, ToolSpec};

/// The body of `POST /v1/chat` on a Forge server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Which of the server's models to use; its first model when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    /// The chat this turn belongs to, for per-chat usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// Instructions for this turn. See [`Request::system`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// A JSON Schema the reply must match. See [`Request::output_schema`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<serde_json::Value>,
}

/// One server-sent event of a `POST /v1/chat` response.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ChatFrame {
    Event(Event),
    /// The turn failed; nothing follows.
    Error(String),
}

/// A [`ChatModel`] that relays each turn through a Forge server.
///
/// Only the model call happens on the server. Tools still run where the
/// [`Agent`](crate::Agent) runs, so a desktop app's tools keep working.
pub struct RemoteModel {
    client: reqwest::Client,
    base_url: String,
    token: Option<String>,
    model: Option<String>,
}

impl RemoteModel {
    /// `base_url` is the server's address, such as `https://api.example.com`.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            client: crate::http::client(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            token: None,
            model: None,
        }
    }

    /// The bearer token that identifies this app's user to the server.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Uses your own HTTP client, for example one that trusts a private
    /// certificate authority.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    /// Picks one of the server's models by name instead of its default.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }
}

impl ChatModel for RemoteModel {
    fn name(&self) -> String {
        self.model.clone().unwrap_or_else(|| "Forge server".to_owned())
    }

    fn stream(&self, request: Request) -> EventStream {
        let body = ChatRequest {
            model: self.model.clone(),
            messages: request.messages,
            tools: request.tools,
            conversation: request.conversation,
            system: request.system,
            max_output_tokens: request.max_output_tokens,
            output_schema: request.output_schema,
        };
        let mut http = self.client.post(format!("{}/v1/chat", self.base_url)).json(&body);
        if let Some(token) = &self.token {
            http = http.bearer_auth(token);
        }
        // A Forge server refuses a used-up quota without a retry time.
        let retry = crate::http::Retry { rate_limits_without_hint: false, ..Default::default() };
        stream_sse(http, retry, |data| {
            let Some(data) = data else { return Ok(Vec::new()) };
            match serde_json::from_str::<ChatFrame>(data)? {
                ChatFrame::Event(event) => Ok(vec![event]),
                ChatFrame::Error(message) => Err(anyhow!(message)),
            }
        })
    }
}
