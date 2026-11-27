//! Forge Sync: an app that works offline and catches up when it can.
//!
//! The app reads and writes a [`SyncStore`] on its own machine and never
//! waits on a network. A [`Syncer`] exchanges edits with a server when one
//! is reachable: it sends what was changed here and takes in what was
//! changed elsewhere. If the server cannot be reached, nothing is lost and
//! the next attempt carries on from the same place.
//!
//! On the server, a [`SyncHub`] keeps each user's documents and hands every
//! copy of the app the edits it has not seen:
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! use forge_data::Database;
//! use forge_sync::{SyncEndpoint, SyncHub};
//!
//! let hub = SyncHub::new(Database::open("sync.db")?)?;
//! // With forge-server:
//! // Server::new().bearer_tokens(..).endpoint::<SyncEndpoint, _, _>(move |caller, request| {
//! //     let hub = hub.clone();
//! //     async move { hub.exchange(&caller.id, request) }
//! // })
//! # Ok(())
//! # }
//! ```
//!
//! When one document is edited in two places before they sync, the later
//! edit wins and the earlier is dropped; see [`SyncStore`] for what that
//! means in practice.

use anyhow::Context as _;
use forge_data::rusqlite::{OptionalExtension as _, params};
use forge_data::{Database, Migration};
use forge_net::{ApiError, CallError, Client, Endpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use forge_data::{Change, SyncStore};

/// What a copy of the app sends when it syncs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncRequest {
    /// How far through the server's history this copy has read.
    pub cursor: u64,
    /// Edits made on this copy since it last synced.
    pub changes: Vec<Change>,
}

/// What the server answers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncResponse {
    /// Where the server's history now ends. Sent back next time.
    pub cursor: u64,
    /// Edits this copy has not seen, including any that beat its own.
    pub changes: Vec<Change>,
}

/// `POST /v1/sync`: exchange edits with the server.
pub struct SyncEndpoint;

impl Endpoint for SyncEndpoint {
    const PATH: &'static str = "/v1/sync";
    type Request = SyncRequest;
    type Response = SyncResponse;
}

/// What one sync did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Local edits delivered to the server.
    pub sent: usize,
    /// Edits from elsewhere that changed something here.
    pub received: usize,
}

/// Reconciles a [`SyncStore`] with a server.
#[derive(Clone)]
pub struct Syncer {
    store: SyncStore,
    client: Client,
}

impl Syncer {
    /// `client` is pointed at the server and carries the user's token.
    pub fn new(store: SyncStore, client: Client) -> Self {
        Self { store, client }
    }

    /// Sends local edits and takes in remote ones. Safe to call at any
    /// time and as often as wanted: on a timer, when the network returns,
    /// after a save.
    ///
    /// An `Err` of [`CallError::Transport`] means the server could not be
    /// reached. The app is simply offline; everything stays as it was and
    /// the next call tries again.
    pub async fn sync(&self) -> Result<SyncOutcome, CallError> {
        let local = |error: anyhow::Error| CallError::Transport(format!("the local store failed: {error:#}"));
        let pending = self.store.pending().map_err(local)?;
        let request = SyncRequest { cursor: self.store.cursor().map_err(local)?, changes: pending.clone() };
        let response = self.client.call::<SyncEndpoint>(request).await?;
        // Take in what the server has first: if one of its edits beats one
        // of ours, ours is replaced rather than left marked as delivered.
        let received = self.store.apply(&response.changes).map_err(local)?;
        self.store.mark_sent(&pending).map_err(local)?;
        self.store.set_cursor(response.cursor).map_err(local)?;
        Ok(SyncOutcome { sent: pending.len(), received })
    }

    /// Whether there are local edits the server has not been sent.
    pub fn has_pending(&self) -> bool {
        self.store.pending().map(|pending| !pending.is_empty()).unwrap_or(false)
    }
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_sync_docs (
              owner TEXT NOT NULL,
              collection TEXT NOT NULL,
              id TEXT NOT NULL,
              data TEXT,
              version TEXT NOT NULL,
              seq INTEGER NOT NULL,
              PRIMARY KEY (owner, collection, id)
          ) WITHOUT ROWID;
          CREATE UNIQUE INDEX forge_sync_docs_history ON forge_sync_docs (owner, seq);",
}, Migration {
    version: 2,
    // Where each owner's history has got to. Kept apart from the documents
    // so that removing documents can never make it go backwards: a copy
    // that had read up to 9 must never be handed something numbered 8.
    sql: "CREATE TABLE forge_sync_history (owner TEXT PRIMARY KEY, seq INTEGER NOT NULL) WITHOUT ROWID;
          INSERT INTO forge_sync_history SELECT owner, MAX(seq) FROM forge_sync_docs GROUP BY owner;",
}];

/// The server's side of sync: each user's documents, and the order their
/// edits arrived in. One user's documents are never shown to another.
#[derive(Clone)]
pub struct SyncHub {
    db: Database,
}

impl SyncHub {
    /// Wraps `db`, creating the tables if needed.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.sync.hub", MIGRATIONS).context("could not set up the sync hub")?;
        Ok(Self { db })
    }

    /// Handles one sync for `owner`: takes in their edits, keeping for each
    /// document whichever edit is latest, and returns what they have not
    /// seen.
    pub fn exchange(&self, owner: &str, request: SyncRequest) -> Result<SyncResponse, ApiError> {
        self.run(owner, &request).map_err(|error| {
            eprintln!("forge-sync: sync failed for {owner}: {error:#}");
            ApiError::internal("sync is unavailable right now")
        })
    }

    /// Drops the markers left by documents deleted more than `older_than`
    /// ago, for every user. Returns how many were dropped. Run it now and
    /// then, with a period longer than any copy of the app stays offline:
    /// a copy that syncs later will not hear of those deletions.
    pub fn forget_deletions(&self, older_than: std::time::Duration) -> anyhow::Result<usize> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0);
        let cutoff = format!("{:015}", now.saturating_sub(older_than.as_millis() as u64));
        self.db.with(|c| Ok(c.execute("DELETE FROM forge_sync_docs WHERE data IS NULL AND version < ?1", [cutoff])?))
    }

    fn run(&self, owner: &str, request: &SyncRequest) -> anyhow::Result<SyncResponse> {
        self.db.with(|c| {
            let transaction = c.transaction()?;
            let mut seq: u64 = transaction
                .query_row("SELECT seq FROM forge_sync_history WHERE owner = ?1", [owner], |row| row.get::<_, i64>(0))
                .optional()?
                .unwrap_or(0) as u64;
            let started_at = seq;
            for change in &request.changes {
                let current: Option<String> = transaction
                    .query_row(
                        "SELECT version FROM forge_sync_docs WHERE owner = ?1 AND collection = ?2 AND id = ?3",
                        (owner, &change.collection, &change.id),
                        |row| row.get(0),
                    )
                    .optional()?;
                // An edit older than the one held loses. The winner goes
                // back to this copy below, since it has not seen it.
                if current.is_some_and(|current| current >= change.version) {
                    continue;
                }
                seq += 1;
                transaction.execute(
                    "INSERT INTO forge_sync_docs (owner, collection, id, data, version, seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (owner, collection, id) DO UPDATE SET data = excluded.data, version = excluded.version, seq = excluded.seq",
                    params![owner, change.collection, change.id, change.data.as_ref().map(Value::to_string), change.version, seq as i64],
                )?;
            }
            let changes = {
                let mut statement = transaction.prepare(
                    "SELECT collection, id, data, version FROM forge_sync_docs WHERE owner = ?1 AND seq > ?2 ORDER BY seq",
                )?;
                let rows = statement
                    .query_map(params![owner, request.cursor as i64], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter()
                    .map(|(collection, id, data, version)| Change {
                        collection,
                        id,
                        data: data.and_then(|json| serde_json::from_str(&json).ok()),
                        version,
                    })
                    // Its own edits need not be sent back to it.
                    .filter(|change| !request.changes.iter().any(|sent| sent.version == change.version))
                    .collect()
            };
            if seq != started_at {
                transaction.execute(
                    "INSERT INTO forge_sync_history (owner, seq) VALUES (?1, ?2) ON CONFLICT (owner) DO UPDATE SET seq = excluded.seq",
                    params![owner, seq as i64],
                )?;
            }
            transaction.commit()?;
            Ok(SyncResponse { cursor: seq, changes })
        })
    }
}
