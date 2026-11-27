use std::sync::Arc;

use anyhow::Context as _;
use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use tokio_postgres::types::Type;
use tokio_postgres::{Client, Config, NoTls, SimpleQueryMessage};

use crate::{Address, Connection, Driver, QueryResult, TableInfo, Value, number};

pub(crate) struct Postgres;

impl Driver for Postgres {
    fn name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn schemes(&self) -> &'static [&'static str] {
        &["postgres", "postgresql"]
    }

    fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
        let address = Address::parse(address);
        on_runtime(async move {
            let address = address?;
            let mut config = Config::new();
            config.host(&address.host).port(address.port.unwrap_or(5432)).user(&address.user).password(&address.password);
            if !address.database.is_empty() {
                config.dbname(&address.database);
            }
            let encrypted = matches!(address.option("sslmode"), Some("require" | "verify-ca" | "verify-full"));
            let client = if encrypted {
                let mut tls = native_tls::TlsConnector::builder();
                if address.flag("trust_cert") {
                    tls.danger_accept_invalid_certs(true);
                }
                let tls = postgres_native_tls::MakeTlsConnector::new(tls.build().context("could not set up encryption")?);
                let (client, connection) = config.connect(tls).await.map_err(explain)?;
                // The connection does the talking; it ends when the client is dropped.
                tokio::spawn(connection);
                client
            } else {
                let (client, connection) = config.connect(NoTls).await.map_err(explain)?;
                tokio::spawn(connection);
                client
            };
            Ok(Arc::new(PostgresConnection { client: Arc::new(client) }) as Arc<dyn Connection>)
        })
        .boxed()
    }
}

/// PostgreSQL's errors print as the bare words "db error"; what went
/// wrong is one level down.
fn explain(error: tokio_postgres::Error) -> anyhow::Error {
    match error.as_db_error() {
        Some(detail) => {
            let mut message = detail.message().to_owned();
            if let Some(hint) = detail.hint() {
                message.push_str(&format!(" ({hint})"));
            }
            anyhow::anyhow!(message)
        }
        None => anyhow::anyhow!(error),
    }
}

struct PostgresConnection {
    client: Arc<Client>,
}

/// Turns a value sent as text into the kind its column holds.
fn value(text: Option<&str>, kind: Option<&Type>) -> Value {
    let Some(text) = text else { return Value::Null };
    match kind {
        Some(kind) if *kind == Type::BOOL => Value::Bool(text == "t"),
        Some(kind) if [Type::INT2, Type::INT4, Type::INT8, Type::OID, Type::FLOAT4, Type::FLOAT8, Type::NUMERIC].contains(kind) => number(text),
        // Sent as `\x` followed by two characters a byte.
        Some(kind) if *kind == Type::BYTEA => Value::Bytes(text.len().saturating_sub(2) / 2),
        _ => Value::Text(text.to_owned()),
    }
}

async fn run(client: &Client, sql: &str) -> anyhow::Result<QueryResult> {
    // Asking how the statement is shaped gives each column's type. A
    // statement that cannot be asked about, such as several at once, still
    // runs; its values just all come back as text.
    let kinds: Option<Vec<Type>> = client.prepare(sql).await.ok().map(|statement| statement.columns().iter().map(|column| column.type_().clone()).collect());
    let mut result = QueryResult::default();
    for message in client.simple_query(sql).await.map_err(explain)? {
        match message {
            SimpleQueryMessage::RowDescription(columns) => result.columns = columns.iter().map(|column| column.name().to_owned()).collect(),
            SimpleQueryMessage::Row(row) => {
                if result.columns.is_empty() {
                    result.columns = row.columns().iter().map(|column| column.name().to_owned()).collect();
                }
                let values = (0..row.len()).map(|index| value(row.get(index), kinds.as_ref().and_then(|kinds| kinds.get(index)))).collect();
                result.rows.push(values);
            }
            SimpleQueryMessage::CommandComplete(count) => result.affected = Some(count),
            _ => {}
        }
    }
    if !result.columns.is_empty() {
        result.affected = None;
    }
    Ok(result)
}

impl Connection for PostgresConnection {
    fn dialect(&self) -> &'static str {
        "postgres"
    }

    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let (client, sql) = (self.client.clone(), sql.to_owned());
        on_runtime(async move { run(&client, &sql).await }).boxed()
    }

    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>> {
        let query = self.query(
            "SELECT table_schema, table_name, table_type FROM information_schema.tables
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY table_schema, table_name",
        );
        async move { Ok(query.await?.rows.into_iter().filter_map(crate::table_from_row).collect()) }.boxed()
    }

    fn quote(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}
