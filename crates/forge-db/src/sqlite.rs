use std::sync::Arc;

use anyhow::{Context as _, bail};
use forge_ai::on_runtime;
use forge_data::Database;
use forge_data::rusqlite::types::{Value as SqlValue, ValueRef};
use forge_data::rusqlite::{self, params_from_iter};
use futures::FutureExt as _;
use futures::future::BoxFuture;

use crate::{ColumnInfo, Connection, Driver, QueryResult, Statement, TableInfo, Value, as_text, kind_of};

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

fn bind(value: &Value) -> anyhow::Result<SqlValue> {
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) => SqlValue::Integer((*flag).into()),
        Value::Int(whole) => SqlValue::Integer(*whole),
        Value::Float(float) => SqlValue::Real(*float),
        Value::Text(text) => SqlValue::Text(text.clone()),
        Value::Bytes(_) => bail!("binary values cannot be sent"),
    })
}

fn run(connection: &rusqlite::Connection, statement: &Statement) -> anyhow::Result<QueryResult> {
    let values = statement.params.iter().map(bind).collect::<anyhow::Result<Vec<_>>>()?;
    let mut prepared = connection.prepare(&statement.sql)?;
    if prepared.parameter_count() != values.len() {
        bail!("the statement has {} placeholders but {} values were given", prepared.parameter_count(), values.len());
    }
    let columns: Vec<String> = prepared.column_names().into_iter().map(str::to_owned).collect();
    if columns.is_empty() {
        let affected = prepared.execute(params_from_iter(values))?;
        return Ok(QueryResult { columns, rows: Vec::new(), affected: Some(affected as u64) });
    }
    let mut rows = Vec::new();
    let mut results = prepared.query(params_from_iter(values))?;
    while let Some(row) = results.next()? {
        let mut cells = Vec::with_capacity(columns.len());
        for column in 0..columns.len() {
            cells.push(match row.get_ref(column)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(value) => Value::Int(value),
                ValueRef::Real(value) => Value::Float(value),
                ValueRef::Text(text) => Value::Text(String::from_utf8_lossy(text).into_owned()),
                ValueRef::Blob(bytes) => Value::Bytes(bytes.len()),
            });
        }
        rows.push(cells);
    }
    Ok(QueryResult { columns, rows, affected: None })
}

impl Connection for SqliteConnection {
    fn dialect(&self) -> &'static str {
        "sqlite"
    }

    fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let db = self.db.clone();
        // SQLite is called directly, which blocks, so it gets a thread of its own.
        on_runtime(async move { tokio::task::spawn_blocking(move || db.with(|connection| run(connection, &statement))).await.context("the query was abandoned")? }).boxed()
    }

    fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>> {
        let db = self.db.clone();
        on_runtime(async move {
            tokio::task::spawn_blocking(move || {
                db.with(|connection| {
                    // Dropped without being committed, it undoes itself.
                    let transaction = connection.transaction()?;
                    let results = statements.iter().map(|statement| run(&transaction, statement)).collect::<anyhow::Result<Vec<_>>>()?;
                    transaction.commit()?;
                    Ok(results)
                })
            })
            .await
            .context("the transaction was abandoned")?
        })
        .boxed()
    }

    fn columns(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<ColumnInfo>>> {
        let query = self.execute(Statement::new("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?)").bind(table.name.as_str()));
        async move {
            let rows = query.await?.rows;
            let key_columns = rows.iter().filter(|row| row[4] != Value::Int(0)).count();
            Ok(rows
                .iter()
                .map(|row| {
                    let type_name = as_text(&row[1]);
                    // A lone whole-number key is the row's own number, which SQLite hands out.
                    let numbered = key_columns == 1 && row[4] != Value::Int(0) && type_name.eq_ignore_ascii_case("integer");
                    ColumnInfo {
                        name: as_text(&row[0]),
                        kind: kind_of(&type_name),
                        nullable: row[2] == Value::Int(0) && !numbered,
                        choices: Vec::new(),
                        generated: numbered || row[3] != Value::Null,
                        type_name,
                    }
                })
                .collect())
        }
        .boxed()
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
        let query = self.execute(Statement::new("SELECT name FROM pragma_table_info(?) WHERE pk > 0 ORDER BY pk").bind(table.name.as_str()));
        async move { Ok(query.await?.rows.into_iter().filter_map(crate::first_text).collect()) }.boxed()
    }
}
