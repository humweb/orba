//! Turning text into vectors, for finding passages by meaning.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

use anyhow::{Context as _, bail};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use serde_json::{Value, json};

use crate::http::{Retry, send};
use crate::on_runtime;

/// Turns texts into vectors whose closeness reflects how alike the texts
/// are. The same embedder must be used to store documents and to search
/// them: vectors from different models cannot be compared.
pub trait Embedder: Send + Sync + 'static {
    /// Identifies the model, so stored vectors can be matched to it.
    fn name(&self) -> String;

    /// One vector per text, in the same order. The future can be awaited
    /// on any executor.
    fn embed(&self, texts: Vec<String>) -> BoxFuture<'static, anyhow::Result<Vec<Vec<f32>>>>;
}

/// The most texts sent in one request. Providers cap this; staying well
/// under keeps a large document from failing as a whole.
const BATCH: usize = 64;

/// Embeddings from any server that speaks the OpenAI embeddings protocol:
/// OpenAI itself, Ollama, and most local model servers.
#[derive(Clone)]
pub struct OpenAiEmbeddings {
    base_url: String,
    api_key: Option<String>,
    model: String,
    retry: Retry,
    client: reqwest::Client,
}

impl OpenAiEmbeddings {
    /// `base_url` includes the version path, e.g. `https://api.openai.com/v1`.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: None,
            model: model.into(),
            retry: Retry::default(),
            client: crate::http::client(),
        }
    }

    /// A local Ollama server on its default port, e.g. with `nomic-embed-text`.
    pub fn ollama(model: impl Into<String>) -> Self {
        Self::new("http://localhost:11434/v1", model)
    }

    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }
}

impl Embedder for OpenAiEmbeddings {
    fn name(&self) -> String {
        self.model.clone()
    }

    fn embed(&self, texts: Vec<String>) -> BoxFuture<'static, anyhow::Result<Vec<Vec<f32>>>> {
        let this = self.clone();
        on_runtime(async move {
            let mut vectors = Vec::with_capacity(texts.len());
            for batch in texts.chunks(BATCH) {
                let mut http = this.client.post(format!("{}/embeddings", this.base_url)).json(&json!({ "model": this.model, "input": batch }));
                if let Some(key) = &this.api_key {
                    http = http.bearer_auth(key);
                }
                let reply: Value = send(http, this.retry).await?.json().await.context("unreadable reply")?;
                let mut data: Vec<&Value> = reply["data"].as_array().context("the reply has no embeddings")?.iter().collect();
                if data.len() != batch.len() {
                    bail!("asked for {} embeddings and got {}", batch.len(), data.len());
                }
                // The protocol numbers each one; do not rely on their order.
                data.sort_by_key(|item| item["index"].as_u64().unwrap_or(0));
                for item in data {
                    let vector: Vec<f32> = item["embedding"]
                        .as_array()
                        .context("an embedding is missing")?
                        .iter()
                        .map(|number| number.as_f64().unwrap_or(0.0) as f32)
                        .collect();
                    vectors.push(vector);
                }
            }
            Ok(vectors)
        })
        .boxed()
    }
}

/// An embedder that needs no model and no network: it counts words. Texts
/// that share words land close together, so it finds passages by their
/// vocabulary rather than their meaning. Good for tests, demos and small
/// sets of notes; use a real embedding model to match on meaning.
#[derive(Clone, Copy, Debug)]
pub struct WordEmbedder {
    pub dimensions: usize,
}

impl Default for WordEmbedder {
    fn default() -> Self {
        Self { dimensions: 512 }
    }
}

impl WordEmbedder {
    fn vector(&self, text: &str) -> Vec<f32> {
        let mut vector = vec![0.0f32; self.dimensions.max(1)];
        let words: Vec<String> =
            text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 1).map(str::to_lowercase).collect();
        let mut count = |token: &str, weight: f32| {
            let mut hasher = DefaultHasher::new();
            token.hash(&mut hasher);
            let slot = (hasher.finish() % vector.len() as u64) as usize;
            vector[slot] += weight;
        };
        for word in &words {
            count(word, 1.0);
        }
        // Neighbouring pairs give a little credit for matching phrases.
        for pair in words.windows(2) {
            count(&format!("{} {}", pair[0], pair[1]), 0.5);
        }
        let length = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 0.0 {
            vector.iter_mut().for_each(|x| *x /= length);
        }
        vector
    }
}

impl Embedder for WordEmbedder {
    fn name(&self) -> String {
        format!("forge-words-{}", self.dimensions)
    }

    fn embed(&self, texts: Vec<String>) -> BoxFuture<'static, anyhow::Result<Vec<Vec<f32>>>> {
        let vectors = texts.iter().map(|text| self.vector(text)).collect();
        futures::future::ready(Ok(vectors)).boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn similarity(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[test]
    fn texts_that_share_words_are_closer_than_texts_that_do_not() {
        let embedder = WordEmbedder::default();
        let texts = vec![
            "How do I reset my password?".to_owned(),
            "To reset your password, open Settings and choose Reset Password.".to_owned(),
            "Our office is closed on public holidays.".to_owned(),
        ];
        let vectors = futures::executor::block_on(embedder.embed(texts)).unwrap();
        assert_eq!(vectors.len(), 3);
        assert!(vectors.iter().all(|vector| vector.len() == 512));
        assert!(similarity(&vectors[0], &vectors[1]) > similarity(&vectors[0], &vectors[2]) + 0.2);
        // Unit length, so closeness is a plain dot product.
        assert!((similarity(&vectors[1], &vectors[1]) - 1.0).abs() < 1e-5);
        // Nothing to count is not an error.
        let empty = futures::executor::block_on(embedder.embed(vec!["?!".into()])).unwrap();
        assert!(empty[0].iter().all(|x| *x == 0.0));
    }
}
