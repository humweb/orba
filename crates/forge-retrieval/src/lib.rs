//! Forge Retrieval: let a model answer from your own documents.
//!
//! An [`Index`] splits documents into passages, stores each with an
//! embedding vector in a local SQLite database, and finds the passages
//! closest to a question. [`Index::tool`] hands that search to a model, so
//! it looks things up instead of being sent every document on every turn.
//!
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use std::sync::Arc;
//! use forge_ai::{Agent, MockModel, WordEmbedder};
//! use forge_data::Database;
//! use forge_retrieval::Index;
//!
//! let index = Index::new(Database::open("docs.db")?, Arc::new(WordEmbedder::default()), "handbook")?;
//! index.add_file("handbook/leave-policy.md").await?;
//! let agent = Agent::new(Arc::new(MockModel::default())).tool(index.tool());
//! # Ok(())
//! # }
//! ```

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, bail};
use forge_ai::{Embedder, Tool};
use forge_data::{Database, VectorStore};
use schemars::JsonSchema;
use serde::Deserialize;

pub use forge_data::Hit;

/// How documents are cut into passages.
#[derive(Clone, Copy, Debug)]
pub struct Chunking {
    /// The most characters in a passage. Smaller passages match more
    /// precisely and cost less to hand to a model; larger ones keep more
    /// context together.
    pub max_chars: usize,
    /// How many characters from the end of one passage are repeated at the
    /// start of the next, so a sentence cut by the boundary is still found.
    pub overlap: usize,
}

impl Default for Chunking {
    fn default() -> Self {
        Self { max_chars: 1200, overlap: 150 }
    }
}

/// Cuts `text` into passages, breaking between paragraphs where it can,
/// then between words, and inside a word only when the word alone is too
/// long. Every character of the text ends up in some passage.
pub fn chunk_text(text: &str, chunking: Chunking) -> Vec<String> {
    let max = chunking.max_chars.max(1);
    let overlap = chunking.overlap.min(max / 2);
    // Leave room for the text each passage repeats from the one before.
    let pieces = cut(text, if overlap > 0 { max - overlap - 1 } else { max });
    if overlap == 0 {
        return pieces;
    }
    let mut passages: Vec<String> = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        let carried = if index == 0 { String::new() } else { tail(&pieces[index - 1], overlap) };
        passages.push(if carried.is_empty() { piece.clone() } else { format!("{carried} {piece}") });
    }
    passages
}

/// The last `chars` characters of `text`, starting at a word. Empty if
/// that stretch holds no whole word.
fn tail(text: &str, chars: usize) -> String {
    let start = text.char_indices().rev().nth(chars.saturating_sub(1)).map_or(0, |(at, _)| at);
    match text[start..].split_once(char::is_whitespace) {
        _ if start == 0 => text.to_owned(),
        Some((_, rest)) => rest.trim().to_owned(),
        None => String::new(),
    }
}

/// Cuts `text` into pieces of at most `max` characters with nothing
/// repeated and nothing but whitespace left out.
fn cut(text: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut length = 0;
    let close = |current: &mut String, length: &mut usize, pieces: &mut Vec<String>| {
        if !current.trim().is_empty() {
            pieces.push(current.trim().to_owned());
        }
        current.clear();
        *length = 0;
    };

    for paragraph in text.split("\n\n").map(str::trim).filter(|paragraph| !paragraph.is_empty()) {
        let size = paragraph.chars().count();
        if length > 0 && length + 2 + size <= max {
            current.push_str("\n\n");
            current.push_str(paragraph);
            length += 2 + size;
            continue;
        }
        close(&mut current, &mut length, &mut pieces);
        if size <= max {
            current.push_str(paragraph);
            length = size;
            continue;
        }
        // A paragraph too long for one piece is filled word by word.
        for word in paragraph.split_inclusive(char::is_whitespace) {
            let mut rest = word;
            let mut size = rest.chars().count();
            if length + rest.trim_end().chars().count() > max {
                close(&mut current, &mut length, &mut pieces);
            }
            // A single word longer than a piece is cut where it must be.
            while rest.trim_end().chars().count() > max {
                let at = rest.char_indices().nth(max).map_or(rest.len(), |(at, _)| at);
                pieces.push(rest[..at].to_owned());
                rest = &rest[at..];
                size = rest.chars().count();
            }
            current.push_str(rest);
            length += size;
        }
    }
    close(&mut current, &mut length, &mut pieces);
    pieces
}

/// A searchable set of documents. Cheap to clone; clones share the store.
#[derive(Clone)]
pub struct Index {
    store: VectorStore,
    embedder: Arc<dyn Embedder>,
    collection: String,
    chunking: Chunking,
}

#[derive(Deserialize, JsonSchema)]
struct SearchArgs {
    /// What to look for, in plain words. A question or a description of
    /// the passage wanted works better than single keywords.
    query: String,
}

impl Index {
    /// Opens the collection named `collection` in `db`. Different
    /// collections in one database are searched separately.
    pub fn new(db: Database, embedder: Arc<dyn Embedder>, collection: impl Into<String>) -> anyhow::Result<Self> {
        Ok(Self { store: VectorStore::new(db)?, embedder, collection: collection.into(), chunking: Chunking::default() })
    }

    pub fn chunking(mut self, chunking: Chunking) -> Self {
        self.chunking = chunking;
        self
    }

    /// Stores a document under the name `source`, replacing what was
    /// stored under that name before. Returns how many passages it made.
    pub async fn add_text(&self, source: &str, text: &str) -> anyhow::Result<usize> {
        self.check_model()?;
        let passages = chunk_text(text, self.chunking);
        let vectors = self.embedder.embed(passages.clone()).await.with_context(|| format!("could not embed {source}"))?;
        if vectors.len() != passages.len() {
            bail!("the embedder returned {} vectors for {} passages", vectors.len(), passages.len());
        }
        let stored: Vec<(String, Vec<f32>)> = passages.into_iter().zip(vectors).collect();
        self.store.replace_source(&self.collection, source, &self.embedder.name(), &stored)?;
        Ok(stored.len())
    }

    /// Stores a text file under its path. Files that are not text, such as
    /// PDFs, are refused: extract their text first.
    pub async fn add_file(&self, path: impl AsRef<Path>) -> anyhow::Result<usize> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let text = String::from_utf8(bytes).ok().with_context(|| format!("{} is not a text file", path.display()))?;
        self.add_text(&path.to_string_lossy(), &text).await
    }

    /// Removes a document. Returns whether it was there.
    pub fn remove(&self, source: &str) -> anyhow::Result<bool> {
        Ok(self.store.remove_source(&self.collection, source)? > 0)
    }

    /// The documents stored, with how many passages each has.
    pub fn sources(&self) -> anyhow::Result<Vec<(String, usize)>> {
        self.store.sources(&self.collection)
    }

    /// The `limit` passages closest to `query`, closest first.
    pub async fn search(&self, query: &str, limit: usize) -> anyhow::Result<Vec<Hit>> {
        self.check_model()?;
        let vector = self.embedder.embed(vec![query.to_owned()]).await?.into_iter().next().context("the embedder returned nothing")?;
        self.store.search(&self.collection, &vector, limit)
    }

    /// Vectors from one embedder mean nothing to another, so a collection
    /// built with a different one has to be rebuilt, not quietly searched.
    fn check_model(&self) -> anyhow::Result<()> {
        let name = self.embedder.name();
        match self.store.models(&self.collection)?.into_iter().find(|model| *model != name) {
            Some(other) => bail!(
                "the `{}` collection was built with the embedder `{other}` and cannot be used with `{name}`; \
                 remove its documents and add them again",
                self.collection
            ),
            None => Ok(()),
        }
    }

    /// A tool named `search_documents` that lets a model search this index.
    /// It returns the closest few passages with where each came from, which
    /// costs far fewer tokens than putting the documents in the prompt.
    pub fn tool(&self) -> Tool {
        let index = self.clone();
        Tool::new(
            "search_documents",
            "Search the user's documents for passages relevant to a question. Call this before answering \
             anything the documents might cover, and say which source an answer came from.",
            move |args: SearchArgs| {
                let index = index.clone();
                async move {
                    let hits = index.search(&args.query, 4).await?;
                    if hits.is_empty() {
                        return Ok("No documents matched.".to_owned());
                    }
                    let passages: Vec<String> =
                        hits.iter().map(|hit| format!("<passage source=\"{}\">\n{}\n</passage>", hit.source, hit.text)).collect();
                    Ok(passages.join("\n\n"))
                }
            },
        )
    }
}
