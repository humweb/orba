//! Where the server keeps its record of model calls.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};

use forge_ai::{Event, EventStream};
use forge_data::rusqlite::{self, OptionalExtension as _, params};
use forge_data::{Database, Migration};
use forge_net::usage::{CallUsage, CallerUsage, ConversationUsage, UsageTotal};
use futures::Stream;

/// One model call and who made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageRecord {
    pub caller: String,
    pub call: CallUsage,
}

/// Stores one [`UsageRecord`] per model call and answers the questions
/// limits and usage reports ask. Calls come from request handlers, so
/// implementations should be quick.
pub trait UsageStore: Send + Sync + 'static {
    fn record(&self, record: &UsageRecord) -> anyhow::Result<()>;

    /// A caller's usage at or after `since`, optionally for one chat only.
    fn total(&self, caller: &str, since: u64, conversation: Option<&str>) -> anyhow::Result<UsageTotal>;

    /// A caller's usage per chat at or after `since`, most recently used first.
    fn conversations(&self, caller: &str, since: u64) -> anyhow::Result<Vec<ConversationUsage>>;

    /// A caller's latest calls, newest first.
    fn recent(&self, caller: &str, since: u64, conversation: Option<&str>, limit: u32) -> anyhow::Result<Vec<CallUsage>>;

    /// Every caller's usage at or after `since`, the heaviest user first.
    fn callers(&self, since: u64) -> anyhow::Result<Vec<CallerUsage>>;
}

/// Heaviest first, then by name so the order is the same every time.
fn rank(callers: &mut [CallerUsage]) {
    callers.sort_by(|a, b| b.total.tokens.total_tokens().cmp(&a.total.tokens.total_tokens()).then_with(|| a.caller.cmp(&b.caller)));
}

/// Seconds since the Unix epoch.
pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_secs()).unwrap_or(0)
}

/// Keeps usage in memory. Everything is forgotten when the server stops, so
/// limits start over too; use [`SqliteUsage`] for anything you bill or cap.
#[derive(Default)]
pub struct MemoryUsage {
    records: Mutex<Vec<UsageRecord>>,
}

impl MemoryUsage {
    fn matching(&self, caller: &str, since: u64, conversation: Option<&str>) -> Vec<CallUsage> {
        let records = self.records.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        records
            .iter()
            .filter(|record| record.caller == caller && record.call.at >= since)
            .filter(|record| conversation.is_none_or(|wanted| record.call.conversation.as_deref() == Some(wanted)))
            .map(|record| record.call.clone())
            .collect()
    }
}

impl UsageStore for MemoryUsage {
    fn record(&self, record: &UsageRecord) -> anyhow::Result<()> {
        self.records.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(record.clone());
        Ok(())
    }

    fn total(&self, caller: &str, since: u64, conversation: Option<&str>) -> anyhow::Result<UsageTotal> {
        let mut total = UsageTotal::default();
        for call in self.matching(caller, since, conversation) {
            total.add(&call.tokens);
        }
        Ok(total)
    }

    fn conversations(&self, caller: &str, since: u64) -> anyhow::Result<Vec<ConversationUsage>> {
        let mut by_chat: BTreeMap<String, ConversationUsage> = BTreeMap::new();
        for call in self.matching(caller, since, None) {
            let Some(conversation) = call.conversation else { continue };
            let entry = by_chat.entry(conversation.clone()).or_insert_with(|| ConversationUsage {
                conversation,
                total: UsageTotal::default(),
                last_used: 0,
            });
            entry.total.add(&call.tokens);
            entry.last_used = entry.last_used.max(call.at);
        }
        let mut chats: Vec<_> = by_chat.into_values().collect();
        chats.sort_by(|a, b| b.last_used.cmp(&a.last_used));
        Ok(chats)
    }

    fn recent(&self, caller: &str, since: u64, conversation: Option<&str>, limit: u32) -> anyhow::Result<Vec<CallUsage>> {
        let mut calls = self.matching(caller, since, conversation);
        calls.reverse();
        calls.truncate(limit as usize);
        Ok(calls)
    }

    fn callers(&self, since: u64) -> anyhow::Result<Vec<CallerUsage>> {
        let mut totals: BTreeMap<String, UsageTotal> = BTreeMap::new();
        for record in self.records.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().filter(|record| record.call.at >= since) {
            totals.entry(record.caller.clone()).or_default().add(&record.call.tokens);
        }
        let mut callers: Vec<CallerUsage> = totals.into_iter().map(|(caller, total)| CallerUsage { caller, total }).collect();
        rank(&mut callers);
        Ok(callers)
    }
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "CREATE TABLE forge_usage (
              id INTEGER PRIMARY KEY,
              caller TEXT NOT NULL,
              model TEXT NOT NULL,
              conversation TEXT,
              input_tokens INTEGER NOT NULL,
              output_tokens INTEGER NOT NULL,
              cache_read_tokens INTEGER NOT NULL,
              cache_write_tokens INTEGER NOT NULL,
              at INTEGER NOT NULL,
              completed INTEGER NOT NULL
          );
          CREATE INDEX forge_usage_by_caller ON forge_usage (caller, at);
          CREATE INDEX forge_usage_by_conversation ON forge_usage (caller, conversation, at);",
}];

const TOTAL_COLUMNS: &str = "COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), \
                             COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cache_write_tokens), 0)";

/// Keeps usage in a SQLite database, one row per model call in the
/// `forge_usage` table, so it survives restarts and can be queried for
/// billing with ordinary SQL.
#[derive(Clone)]
pub struct SqliteUsage {
    db: Database,
}

impl SqliteUsage {
    /// Wraps `db`, creating the usage table if needed.
    pub fn new(db: Database) -> anyhow::Result<Self> {
        db.migrate("forge.usage", MIGRATIONS)?;
        Ok(Self { db })
    }
}

/// SQLite integers are signed; counts never get near the difference.
fn stored(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

fn count(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, i64>(index)?.max(0) as u64)
}

fn read_total(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<UsageTotal> {
    Ok(UsageTotal {
        calls: count(row, first)?,
        tokens: forge_ai::Usage {
            input_tokens: count(row, first + 1)?,
            output_tokens: count(row, first + 2)?,
            cache_read_tokens: count(row, first + 3)?,
            cache_write_tokens: count(row, first + 4)?,
        },
    })
}

impl UsageStore for SqliteUsage {
    fn record(&self, record: &UsageRecord) -> anyhow::Result<()> {
        let call = &record.call;
        self.db.with(|c| {
            c.execute(
                "INSERT INTO forge_usage (caller, model, conversation, input_tokens, output_tokens,
                     cache_read_tokens, cache_write_tokens, at, completed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    record.caller,
                    call.model,
                    call.conversation,
                    stored(call.tokens.input_tokens),
                    stored(call.tokens.output_tokens),
                    stored(call.tokens.cache_read_tokens),
                    stored(call.tokens.cache_write_tokens),
                    stored(call.at),
                    call.completed,
                ],
            )?;
            Ok(())
        })
    }

    fn total(&self, caller: &str, since: u64, conversation: Option<&str>) -> anyhow::Result<UsageTotal> {
        self.db.with(|c| {
            let sql = format!(
                "SELECT {TOTAL_COLUMNS} FROM forge_usage
                 WHERE caller = ?1 AND at >= ?2 AND (?3 IS NULL OR conversation = ?3)"
            );
            let total = c.query_row(&sql, params![caller, stored(since), conversation], |row| read_total(row, 0)).optional()?;
            Ok(total.unwrap_or_default())
        })
    }

    fn conversations(&self, caller: &str, since: u64) -> anyhow::Result<Vec<ConversationUsage>> {
        self.db.with(|c| {
            let sql = format!(
                "SELECT conversation, MAX(at), {TOTAL_COLUMNS} FROM forge_usage
                 WHERE caller = ?1 AND at >= ?2 AND conversation IS NOT NULL
                 GROUP BY conversation ORDER BY MAX(at) DESC, MAX(id) DESC"
            );
            let mut statement = c.prepare(&sql)?;
            let rows = statement
                .query_map(params![caller, stored(since)], |row| {
                    Ok(ConversationUsage { conversation: row.get(0)?, last_used: count(row, 1)?, total: read_total(row, 2)? })
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    fn recent(&self, caller: &str, since: u64, conversation: Option<&str>, limit: u32) -> anyhow::Result<Vec<CallUsage>> {
        self.db.with(|c| {
            let mut statement = c.prepare(
                "SELECT model, conversation, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                        at, completed
                 FROM forge_usage
                 WHERE caller = ?1 AND at >= ?2 AND (?3 IS NULL OR conversation = ?3)
                 ORDER BY id DESC LIMIT ?4",
            )?;
            let rows = statement
                .query_map(params![caller, stored(since), conversation, limit], |row| {
                    Ok(CallUsage {
                        model: row.get(0)?,
                        conversation: row.get(1)?,
                        tokens: forge_ai::Usage {
                            input_tokens: count(row, 2)?,
                            output_tokens: count(row, 3)?,
                            cache_read_tokens: count(row, 4)?,
                            cache_write_tokens: count(row, 5)?,
                        },
                        at: count(row, 6)?,
                        completed: row.get(7)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    fn callers(&self, since: u64) -> anyhow::Result<Vec<CallerUsage>> {
        self.db.with(|c| {
            let sql = format!("SELECT caller, {TOTAL_COLUMNS} FROM forge_usage WHERE at >= ?1 GROUP BY caller");
            let mut statement = c.prepare(&sql)?;
            let mut callers: Vec<CallerUsage> = statement
                .query_map(params![stored(since)], |row| Ok(CallerUsage { caller: row.get(0)?, total: read_total(row, 1)? }))?
                .collect::<Result<_, _>>()?;
            rank(&mut callers);
            Ok(callers)
        })
    }
}

/// Passes a model's events through while noting its usage, and records the
/// call when the stream is dropped. That covers a reply that finished, one
/// that failed, and one the app stopped halfway.
pub(crate) struct Metered {
    inner: EventStream,
    store: Arc<dyn UsageStore>,
    record: UsageRecord,
}

impl Metered {
    pub(crate) fn new(inner: EventStream, store: Arc<dyn UsageStore>, caller: String, model: String, conversation: Option<String>) -> Self {
        let call = CallUsage { model, conversation, tokens: Default::default(), at: 0, completed: false };
        Self { inner, store, record: UsageRecord { caller, call } }
    }
}

impl Stream for Metered {
    type Item = anyhow::Result<Event>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.inner.as_mut().poll_next(cx);
        match &next {
            Poll::Ready(Some(Ok(Event::Usage(usage)))) => self.record.call.tokens = *usage,
            Poll::Ready(Some(Ok(Event::Finished(_)))) => self.record.call.completed = true,
            _ => {}
        }
        next
    }
}

impl Drop for Metered {
    fn drop(&mut self) {
        self.record.call.at = now();
        if let Err(error) = self.store.record(&self.record) {
            eprintln!("forge-server: could not record usage for {}: {error:#}", self.record.caller);
        }
    }
}
