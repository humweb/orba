//! Unattended work at half price: Anthropic's Message Batches API.
//!
//! A batch is a set of independent requests that the provider answers
//! within a day, usually within the hour, for half the usual cost. It suits
//! work nobody is waiting on: summarizing a backlog, classifying records,
//! running an evaluation. It does not suit chat, and a batch request cannot
//! run a tool loop: each one is a single model call.
//!
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use std::time::Duration;
//! use forge_ai::{Anthropic, BatchItem, BatchOutcome, ChatMessage, Request};
//!
//! let claude = Anthropic::from_env()?;
//! let items = ["first document", "second document"].iter().enumerate().map(|(index, text)| BatchItem {
//!     id: format!("doc-{index}"),
//!     request: Request::new(vec![ChatMessage::user(format!("Summarize: {text}"))]),
//! });
//! let batch = claude.submit_batch(items.collect()).await?;
//! // Keep `batch.id` somewhere durable; results can be collected days later.
//! for result in claude.wait_for_batch(&batch.id, Duration::from_secs(60)).await? {
//!     if let BatchOutcome::Succeeded { message, .. } = result.outcome {
//!         println!("{}: {}", result.id, message.text());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

use std::collections::HashSet;
use std::future::Future;
use std::time::Duration;

use anyhow::{Context as _, bail};
use reqwest::Method;
use serde_json::{Value, json};

use crate::http::send;
use crate::{Anthropic, ChatMessage, Part, Request, Role, StopReason, ToolCall, Usage, on_runtime};

/// One request in a batch.
#[derive(Clone, Debug)]
pub struct BatchItem {
    /// Your name for this request, used to match its result. 1 to 64
    /// letters, digits, `_` or `-`, unique within the batch.
    pub id: String,
    pub request: Request,
}

/// Where a batch has got to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchStatus {
    /// The provider's id for the batch. Results are fetched with it.
    pub id: String,
    /// Whether every request has finished one way or another.
    pub ended: bool,
    pub processing: u64,
    pub succeeded: u64,
    pub errored: u64,
    pub canceled: u64,
    pub expired: u64,
}

/// How one request in a batch ended.
#[derive(Clone, Debug, PartialEq)]
pub enum BatchOutcome {
    Succeeded { message: ChatMessage, stop: StopReason, usage: Usage },
    /// The request was invalid or the provider failed on it.
    Failed(String),
    Canceled,
    /// The batch ran out of time before reaching this request. Submit it again.
    Expired,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatchResult {
    /// The [`BatchItem::id`] this answers.
    pub id: String,
    pub outcome: BatchOutcome,
}

fn status(json: &Value) -> anyhow::Result<BatchStatus> {
    let count = |name: &str| json["request_counts"][name].as_u64().unwrap_or(0);
    Ok(BatchStatus {
        id: json["id"].as_str().context("the batch has no id")?.to_owned(),
        ended: json["processing_status"] == "ended",
        processing: count("processing"),
        succeeded: count("succeeded"),
        errored: count("errored"),
        canceled: count("canceled"),
        expired: count("expired"),
    })
}

/// Reads one line of a batch's results.
fn result(line: &Value) -> BatchResult {
    let outcome = match line["result"]["type"].as_str() {
        Some("succeeded") => succeeded(&line["result"]["message"]),
        Some("canceled") => BatchOutcome::Canceled,
        Some("expired") => BatchOutcome::Expired,
        _ => {
            let error = &line["result"]["error"];
            let message = error["error"]["message"].as_str().or_else(|| error["message"].as_str());
            BatchOutcome::Failed(message.unwrap_or("the provider reported an error").to_owned())
        }
    };
    BatchResult { id: line["custom_id"].as_str().unwrap_or_default().to_owned(), outcome }
}

fn succeeded(message: &Value) -> BatchOutcome {
    let stop = match message["stop_reason"].as_str() {
        Some("refusal") => {
            let reason = message["stop_details"]["explanation"].as_str();
            return BatchOutcome::Failed(format!("the model declined this request{}", reason.map(|r| format!(": {r}")).unwrap_or_default()));
        }
        Some("tool_use") => StopReason::ToolUse,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("pause_turn") => StopReason::Pause,
        _ => StopReason::EndTurn,
    };
    let parts = message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match block["type"].as_str() {
            Some("text") => block["text"].as_str().filter(|text| !text.is_empty()).map(|text| Part::Text(text.to_owned())),
            Some("tool_use") => Some(Part::ToolCall(ToolCall {
                id: block["id"].as_str().unwrap_or_default().to_owned(),
                name: block["name"].as_str().unwrap_or_default().to_owned(),
                input: if block["input"].is_object() { block["input"].clone() } else { json!({}) },
                malformed_input: None,
            })),
            _ => Some(Part::Opaque(block.clone())),
        })
        .collect();
    let count = |name: &str| message["usage"][name].as_u64().unwrap_or(0);
    let usage = Usage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_read_tokens: count("cache_read_input_tokens"),
        cache_write_tokens: count("cache_creation_input_tokens"),
    };
    BatchOutcome::Succeeded { message: ChatMessage { role: Role::Assistant, parts }, stop, usage }
}

fn check_ids(items: &[BatchItem]) -> anyhow::Result<()> {
    if items.is_empty() {
        bail!("a batch needs at least one request");
    }
    let mut seen = HashSet::new();
    for item in items {
        let valid = (1..=64).contains(&item.id.len()) && item.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            bail!("`{}` cannot be a batch request id: use 1 to 64 letters, digits, `_` or `-`", item.id);
        }
        if !seen.insert(item.id.as_str()) {
            bail!("the batch request id `{}` is used more than once", item.id);
        }
    }
    Ok(())
}

impl Anthropic {
    /// The body of one batch request: the same as a live one, without the
    /// settings that only make sense when someone is watching it stream.
    fn batch_params(&self, request: &Request) -> Value {
        let mut params = self.body(request);
        if let Some(object) = params.as_object_mut() {
            object.remove("stream");
            object.remove("fallbacks");
        }
        for tool in params["tools"].as_array_mut().into_iter().flatten() {
            if let Some(tool) = tool.as_object_mut() {
                tool.remove("eager_input_streaming");
            }
        }
        params
    }

    /// Hands a set of requests to the provider to answer in its own time,
    /// at half the usual price. Returns as soon as they are accepted.
    ///
    /// Each request uses this model's settings. Requests that share a long
    /// system prompt share its cache as well, on a best-effort basis.
    pub fn submit_batch(&self, items: Vec<BatchItem>) -> impl Future<Output = anyhow::Result<BatchStatus>> + Send + 'static {
        let checked = check_ids(&items);
        let requests: Vec<Value> =
            items.iter().map(|item| json!({ "custom_id": item.id, "params": self.batch_params(&item.request) })).collect();
        let http = self.request(Method::POST, "/v1/messages/batches", false).json(&json!({ "requests": requests }));
        let retry = self.retry();
        on_runtime(async move {
            checked?;
            status(&send(http, retry).await?.json().await.context("unreadable reply")?)
        })
    }

    /// How far a batch has got.
    pub fn batch_status(&self, batch_id: &str) -> impl Future<Output = anyhow::Result<BatchStatus>> + Send + 'static {
        let http = self.request(Method::GET, &format!("/v1/messages/batches/{batch_id}"), false);
        let retry = self.retry();
        on_runtime(async move { status(&send(http, retry).await?.json().await.context("unreadable reply")?) })
    }

    /// Asks the provider to stop a batch. Requests already answered keep
    /// their results; the rest come back as canceled.
    pub fn cancel_batch(&self, batch_id: &str) -> impl Future<Output = anyhow::Result<BatchStatus>> + Send + 'static {
        let http = self.request(Method::POST, &format!("/v1/messages/batches/{batch_id}/cancel"), false);
        let retry = self.retry();
        on_runtime(async move { status(&send(http, retry).await?.json().await.context("unreadable reply")?) })
    }

    /// The results of a batch that has ended, in no particular order: match
    /// them to your requests by id. Results stay available for 29 days.
    pub fn batch_results(&self, batch_id: &str) -> impl Future<Output = anyhow::Result<Vec<BatchResult>>> + Send + 'static {
        let http = self.request(Method::GET, &format!("/v1/messages/batches/{batch_id}/results"), false);
        let retry = self.retry();
        on_runtime(async move {
            let body = send(http, retry).await?.text().await.context("unreadable reply")?;
            // One JSON object per line.
            body.lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str::<Value>(line).map(|line| result(&line)).context("unreadable result"))
                .collect()
        })
    }

    /// Checks a batch every `poll` until it has ended, then returns its
    /// results. This can take up to a day, so for anything that must survive
    /// a restart, store the batch id and call [`Self::batch_results`] later.
    pub fn wait_for_batch(&self, batch_id: &str, poll: Duration) -> impl Future<Output = anyhow::Result<Vec<BatchResult>>> + Send + 'static {
        let (this, batch_id) = (self.clone(), batch_id.to_owned());
        on_runtime(async move {
            while !this.batch_status(&batch_id).await?.ended {
                tokio::time::sleep(poll).await;
            }
            this.batch_results(&batch_id).await
        })
    }
}
