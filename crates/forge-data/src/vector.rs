use anyhow::Context as _;
use rusqlite::params;

use crate::{Database, Migration};

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_chunks (
              id INTEGER PRIMARY KEY,
              collection TEXT NOT NULL,
              source TEXT NOT NULL,
              position INTEGER NOT NULL,
              text TEXT NOT NULL,
              model TEXT NOT NULL,
              embedding BLOB NOT NULL
          );
          CREATE INDEX forge_chunks_by_source ON forge_chunks (collection, source, position);",
}];

/// A stored passage that matched a search.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Where the passage came from, as given when it was stored.
    pub source: String,
    /// Which piece of that source this is, counting from zero.
    pub position: usize,
    pub text: String,
    /// How close the match is, from -1 to 1. Higher is closer.
    pub score: f32,
}

/// Passages of text stored with their embedding vectors, searched by
/// closeness. Each named collection is searched on its own.
///
/// A search compares the query with every passage in the collection. That
/// is exact and takes a few milliseconds for tens of thousands of
/// passages; beyond roughly a hundred thousand, use a dedicated vector
/// database instead.
#[derive(Clone)]
pub struct VectorStore {
    db: Database,
}

fn encode(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

impl VectorStore {
    /// Wraps `db`, creating the passage table if needed.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.vectors", MIGRATIONS).context("could not set up the vector store")?;
        Ok(Self { db })
    }

    /// Stores a source's passages, replacing any stored for it before, so
    /// a changed document can simply be stored again. `model` names the
    /// embedder the vectors came from.
    pub fn replace_source(&self, collection: &str, source: &str, model: &str, passages: &[(String, Vec<f32>)]) -> anyhow::Result<()> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            transaction.execute("DELETE FROM forge_chunks WHERE collection = ?1 AND source = ?2", (collection, source))?;
            for (position, (text, vector)) in passages.iter().enumerate() {
                transaction.execute(
                    "INSERT INTO forge_chunks (collection, source, position, text, model, embedding) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![collection, source, position as i64, text, model, encode(vector)],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
    }

    /// Removes a source's passages. Returns how many there were.
    pub fn remove_source(&self, collection: &str, source: &str) -> anyhow::Result<usize> {
        self.db.with(|c| Ok(c.execute("DELETE FROM forge_chunks WHERE collection = ?1 AND source = ?2", (collection, source))?))
    }

    /// Each source in a collection with how many passages it has, by name.
    pub fn sources(&self, collection: &str) -> anyhow::Result<Vec<(String, usize)>> {
        self.db.with(|c| {
            let mut statement =
                c.prepare("SELECT source, COUNT(*) FROM forge_chunks WHERE collection = ?1 GROUP BY source ORDER BY source")?;
            let rows = statement
                .query_map([collection], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as usize)))?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    /// The embedders whose vectors a collection holds. More than one means
    /// some passages cannot be compared with any given query.
    pub fn models(&self, collection: &str) -> anyhow::Result<Vec<String>> {
        self.db.with(|c| {
            let mut statement = c.prepare("SELECT DISTINCT model FROM forge_chunks WHERE collection = ?1 ORDER BY model")?;
            let rows = statement.query_map([collection], |row| row.get(0))?.collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    /// The `limit` passages closest to `query`, closest first. Passages
    /// whose vectors are a different size from the query's are skipped.
    pub fn search(&self, collection: &str, query: &[f32], limit: usize) -> anyhow::Result<Vec<Hit>> {
        if limit == 0 || query.is_empty() {
            return Ok(Vec::new());
        }
        let query_length = query.iter().map(|x| x * x).sum::<f32>().sqrt();
        self.db.with(|c| {
            // First pass: score every passage from its stored bytes, keeping
            // only the best few. No text is read and nothing is copied.
            let mut best: Vec<(f32, i64)> = Vec::with_capacity(limit + 1);
            let mut statement = c.prepare("SELECT id, embedding FROM forge_chunks WHERE collection = ?1")?;
            let mut rows = statement.query([collection])?;
            while let Some(row) = rows.next()? {
                let bytes = row.get_ref(1)?.as_blob()?;
                if bytes.len() != query.len() * 4 {
                    continue;
                }
                let (mut dot, mut length) = (0.0f32, 0.0f32);
                for (chunk, q) in bytes.chunks_exact(4).zip(query) {
                    let x = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    dot += x * q;
                    length += x * x;
                }
                let scale = length.sqrt() * query_length;
                if scale <= 0.0 {
                    continue;
                }
                let score = dot / scale;
                if best.len() < limit || score > best[best.len() - 1].0 {
                    let at = best.partition_point(|(kept, _)| *kept >= score);
                    best.insert(at, (score, row.get(0)?));
                    best.truncate(limit);
                }
            }
            drop(rows);
            // Second pass: the text of the winners only.
            let mut fetch = c.prepare("SELECT source, position, text FROM forge_chunks WHERE id = ?1")?;
            best.into_iter()
                .map(|(score, id)| {
                    Ok(fetch.query_row([id], |row| Ok(Hit { source: row.get(0)?, position: row.get::<_, i64>(1)? as usize, text: row.get(2)?, score }))?)
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> VectorStore {
        VectorStore::new(Database::open_in_memory().unwrap()).unwrap()
    }

    fn passage(text: &str, vector: [f32; 3]) -> (String, Vec<f32>) {
        (text.to_owned(), vector.to_vec())
    }

    #[test]
    fn search_returns_the_closest_passages_first_within_one_collection() {
        let store = store();
        store
            .replace_source("docs", "guide.md", "m", &[passage("north", [0.0, 1.0, 0.0]), passage("north-east", [1.0, 1.0, 0.0])])
            .unwrap();
        store.replace_source("docs", "faq.md", "m", &[passage("south", [0.0, -1.0, 0.0])]).unwrap();
        store.replace_source("other", "x", "m", &[passage("elsewhere", [0.0, 1.0, 0.0])]).unwrap();

        let hits = store.search("docs", &[0.0, 2.0, 0.0], 2).unwrap();

        let found: Vec<(&str, &str, usize)> = hits.iter().map(|hit| (hit.text.as_str(), hit.source.as_str(), hit.position)).collect();
        assert_eq!(found, [("north", "guide.md", 0), ("north-east", "guide.md", 1)]);
        // Length does not matter, only direction.
        assert!((hits[0].score - 1.0).abs() < 1e-6);
        assert!((hits[1].score - 0.7071).abs() < 1e-3);
        assert_eq!(store.search("docs", &[0.0, 1.0, 0.0], 10).unwrap().last().unwrap().score, -1.0);
        assert!(store.search("empty", &[0.0, 1.0, 0.0], 5).unwrap().is_empty());
    }

    #[test]
    fn storing_a_source_again_replaces_it_and_sources_can_be_removed() {
        let store = store();
        store.replace_source("docs", "a", "m", &[passage("old one", [1.0, 0.0, 0.0]), passage("old two", [0.0, 1.0, 0.0])]).unwrap();
        store.replace_source("docs", "b", "m", &[passage("keep", [0.0, 0.0, 1.0])]).unwrap();

        store.replace_source("docs", "a", "m", &[passage("new", [1.0, 0.0, 0.0])]).unwrap();

        assert_eq!(store.sources("docs").unwrap(), [("a".to_owned(), 1), ("b".to_owned(), 1)]);
        let texts: Vec<String> = store.search("docs", &[1.0, 1.0, 1.0], 10).unwrap().into_iter().map(|hit| hit.text).collect();
        assert!(texts.contains(&"new".to_owned()) && !texts.iter().any(|text| text.starts_with("old")));
        assert_eq!(store.remove_source("docs", "a").unwrap(), 1);
        assert_eq!(store.remove_source("docs", "a").unwrap(), 0);
        assert_eq!(store.sources("docs").unwrap(), [("b".to_owned(), 1)]);
    }

    #[test]
    fn vectors_survive_reopening_and_ones_of_another_size_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vectors.db");
        {
            let store = VectorStore::new(Database::open(&path).unwrap()).unwrap();
            store.replace_source("docs", "small", "model-a", &[passage("three wide", [0.25, -0.5, 0.125])]).unwrap();
            store.replace_source("docs", "big", "model-b", &[("four wide".to_owned(), vec![1.0, 0.0, 0.0, 0.0])]).unwrap();
        }
        let store = VectorStore::new(Database::open(&path).unwrap()).unwrap();

        let hits = store.search("docs", &[0.25, -0.5, 0.125], 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "three wide");
        assert!((hits[0].score - 1.0).abs() < 1e-6, "the vector should come back exactly as stored");
        assert_eq!(store.models("docs").unwrap(), ["model-a", "model-b"]);
    }
}
