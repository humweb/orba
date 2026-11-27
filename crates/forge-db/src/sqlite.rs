use std::sync::Arc;

use anyhow::Context as _;
use forge_ai::on_runtime;
use forge_data::Database;
use forge_data::rusqlite::types::ValueRef;
use futures::FutureExt as _;
use futures::future::BoxFuture;

use crate::{Connection, Driver, QueryResult, TableInfo, Value};

pub(crate) struct Sqlite;

impl Driver for Sqlite {
    fn name(&self) -> &'static str {
        "SQLite"
    }

    fn schemes(&self) -> &'static [&'static str] {
        &["sqlite"]
    }

    fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
        let path = address.strip_prefix("sqlite:").unwrap_or(address).to_owned();
        on_runtime(async move {
            let db = match path.as_str() {
                ":memory:" | "" => Database::open_in_memory()?,
                file => Database::open(file.strip_prefix("//").unwrap_or(file))?,
            };
            Ok(Arc::new(SqliteConnection { db }) as Arc<dyn Connection>)
        })
        .boxed()
    }
}

/// A local SQLite database, also usable directly over a
/// [`Database`] the app already has open.
pub struct SqliteConnection {
    db: Database,
}

impl SqliteConnection {
    pub fn new(db: Database) -> Self {
        Self { db }
    }
}

fn run(db: &Database, sql: &str) -> anyhow::Result<QueryResult> {
    db.with(|connection| {
        let mut statement = connection.prepare(sql)?;
        let columns: Vec<String> = statement.column_names().into_iter().map(str::to_owned).collect();
        if columns.is_empty() {
            let affected = statement.execute([])?;
            return Ok(QueryResult { columns, rows: Vec::new(), affected: Some(affected as u64) });
        }
        let mut rows = Vec::new();
        let mut results = statement.query([])?;
        while let Some(row) = results.next()? {
            let mut values = Vec::with_capacity(columns.len());
            for column in 0..columns.len() {
                values.push(match row.get_ref(column)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(value) => Value::Int(value),
                    ValueRef::Real(value) => Value::Float(value),
                    ValueRef::Text(text) => Value::Text(String::from_utf8_lossy(text).into_owned()),
                    ValueRef::Blob(bytes) => Value::Bytes(bytes.len()),
                });
            }
            rows.push(values);
        }
        Ok(QueryResult { columns, rows, affected: None })
    })
}

impl Connection for SqliteConnection {
    fn dialect(&self) -> &'static str {
        "sqlite"
    }

    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let (db, sql) = (self.db.clone(), sql.to_owned());
        // SQLite is called directly, which blocks, so it gets a thread of its own.
        on_runtime(async move { tokio::task::spawn_blocking(move || run(&db, &sql)).await.context("the query was abandoned")? }).boxed()
    }

    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>> {
        let query = self.query("SELECT name, type FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name");
        async move {
            Ok(query
                .await?
                .rows
                .into_iter()
                .filter_map(|row| match (&row[0], &row[1]) {
                    (Value::Text(name), Value::Text(kind)) => Some(TableInfo { schema: None, name: name.clone(), is_view: kind == "view" }),
                    _ => None,
                })
                .collect())
        }
        .boxed()
    }

    fn quote(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn literal(&self, value: &Value) -> anyhow::Result<String> {
        crate::standard_literal(value, "1", "0")
    }

    fn primary_key(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<String>>> {
        // SQLite has no information schema; it describes a table this way.
        let name = self.literal(&Value::Text(table.name.clone())).unwrap_or_else(|_| "''".to_owned());
        let query = self.query(&format!("SELECT name FROM pragma_table_info({name}) WHERE pk > 0 ORDER BY pk"));
        async move {
            Ok(query
                .await?
                .rows
                .into_iter()
                .filter_map(|row| match row.into_iter().next() {
                    Some(Value::Text(column)) => Some(column),
                    _ => None,
                })
                .collect())
        }
        .boxed()
    }
}
