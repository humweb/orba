use anyhow::{Context as _, anyhow, bail};
use serde_json::{Value, json};

use crate::sse::{Step, stream_sse};
use crate::{ChatMessage, ChatModel, ChatStream};

const API_VERSION: &str = "2026-10-21";
/// Enables `fallbacks`: on a safety decline the API re-runs the request on a
/// fallback model inside the same call instead of stopping.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Claude through the Anthropic Messages API, streamed.
#[derive(Clone)]
pub struct Anthropic {
    api_key: String,
    base_url: String,
    model: String,
    max_tokens: u32,
    effort: String,
    system: Option<String>,
    fallbacks: bool,
    client: reqwest::Client,
}

impl Anthropic {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: "https://api.anthropic.com".into(),
            model: "claude-opus-5-5".into(),
            max_tokens: 64_000,
            effort: "medium".into(),
            system: None,
            fallbacks: true,
            client: reqwest::Client::new(),
        }
    }

    /// Reads the key from `ANTHROPIC_API_KEY` and, if set, the host from `ANTHROPIC_BASE_URL`.
    pub fn from_env() -> anyhow::Result<Self> {
        let key = std::env::var("ANTHROPIC_API_KEY").context("ANTHROPIC_API_KEY is not set")?;
        let model = Self::new(key);
        Ok(match std::env::var("ANTHROPIC_BASE_URL") {
            Ok(url) if !url.is_empty() => model.base_url(url),
            _ => model,
        })
    }

    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    pub fn max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    /// Thinking depth and overall token spend: `low`, `medium`, `high`, `xhigh` or `max`.
    pub fn effort(mut self, effort: impl Into<String>) -> Self {
        self.effort = effort.into();
        self
    }

    /// Whether a safety decline is retried on a fallback model. On by default.
    /// Turn it off for platforms that reject the parameter.
    pub fn fallbacks(mut self, fallbacks: bool) -> Self {
        self.fallbacks = fallbacks;
        self
    }

    /// Points at a different host, e.g. a proxy that keeps the API key server-side.
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    fn body(&self, messages: &[ChatMessage]) -> Value {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| json!({ "role": m.role.as_str(), "content": m.content }))
            .collect();
        let mut body = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "stream": true,
            "thinking": { "type": "adaptive" },
            "output_config": { "effort": self.effort },
            "messages": messages,
        });
        if let Some(system) = &self.system {
            body["system"] = json!(system);
        }
        if self.fallbacks {
            body["fallbacks"] = json!("default");
        }
        body
    }
}

impl ChatModel for Anthropic {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn stream(&self, messages: Vec<ChatMessage>) -> ChatStream {
        let mut request = self
            .client
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .json(&self.body(&messages));
        if self.fallbacks {
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        stream_sse(request, on_event)
    }
}

fn on_event(data: &str) -> anyhow::Result<Step> {
    let event: Value = serde_json::from_str(data).context("malformed event from the API")?;
    match event["type"].as_str() {
        Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
            Ok(Step::Delta(event["delta"]["text"].as_str().unwrap_or_default().to_owned()))
        }
        Some("message_delta") => match event["delta"]["stop_reason"].as_str() {
            // The model (and any fallback) declined; text streamed so far is partial.
            Some("refusal") => {
                let reason = event["delta"]["stop_details"]["explanation"].as_str();
                Err(anyhow!("the model declined this request{}", reason.map(|r| format!(": {r}")).unwrap_or_default()))
            }
            Some("max_tokens") => Err(anyhow!("the reply was cut off at the max_tokens limit")),
            _ => Ok(Step::Skip),
        },
        Some("message_stop") => Ok(Step::Done),
        Some("error") => {
            bail!("{}", event["error"]["message"].as_str().unwrap_or("the API reported an error"))
        }
        // Thinking, tool and ping events carry no reply text.
        _ => Ok(Step::Skip),
    }
}
