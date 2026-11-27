use anyhow::Context as _;
use serde_json::{Value, json};

use crate::sse::{Step, stream_sse};
use crate::{ChatMessage, ChatModel, ChatStream};

/// Any server speaking the OpenAI chat-completions protocol: OpenAI itself,
/// Ollama, LM Studio, vLLM and most gateways.
#[derive(Clone)]
pub struct OpenAiCompatible {
    base_url: String,
    api_key: Option<String>,
    model: String,
    system: Option<String>,
    client: reqwest::Client,
}

impl OpenAiCompatible {
    /// `base_url` includes the version path, e.g. `https://api.openai.com/v1`.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: None,
            model: model.into(),
            system: None,
            client: reqwest::Client::new(),
        }
    }

    /// A local Ollama server on its default port. Needs no API key.
    pub fn ollama(model: impl Into<String>) -> Self {
        Self::new("http://localhost:11434/v1", model)
    }

    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }
}

impl ChatModel for OpenAiCompatible {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn stream(&self, messages: Vec<ChatMessage>) -> ChatStream {
        let mut wire: Vec<Value> = Vec::with_capacity(messages.len() + 1);
        if let Some(system) = &self.system {
            wire.push(json!({ "role": "system", "content": system }));
        }
        wire.extend(messages.iter().map(|m| json!({ "role": m.role.as_str(), "content": m.content })));

        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&json!({ "model": self.model, "stream": true, "messages": wire }));
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        stream_sse(request, on_event)
    }
}

fn on_event(data: &str) -> anyhow::Result<Step> {
    if data == "[DONE]" {
        return Ok(Step::Done);
    }
    let event: Value = serde_json::from_str(data).context("malformed event from the server")?;
    if let Some(message) = event["error"]["message"].as_str() {
        anyhow::bail!("{message}");
    }
    match event["choices"][0]["delta"]["content"].as_str() {
        Some(text) if !text.is_empty() => Ok(Step::Delta(text.to_owned())),
        _ => Ok(Step::Skip),
    }
}
