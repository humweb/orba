use std::sync::Arc;

use anyhow::Context as _;
use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql as _, ToSql};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt as _};

use crate::{Address, ColumnInfo, ColumnKind, Connection, Driver, QueryResult, Statement, TableInfo, Value, as_text, kind_of, placeholders};

type Link = Client<Compat<TcpStream>>;

pub(crate) struct SqlServer;

impl Driver for SqlServer {
    fn name(&self) -> &'static str {
        "SQL Server"
    }

    fn schemes(&self) -> &'static [&'static str] {
        &["sqlserver", "mssql"]
    }

    fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
        let address = Address::parse(address);
        on_runtime(async move {
            let address = address?;
            let mut config = Config::new();
            config.host(&address.host);
            config.port(address.port.unwrap_or(1433));
            config.authentication(AuthMethod::sql_server(&address.user, &address.password));
            if !address.database.is_empty() {
                config.database(&address.database);
            }
            // The server encrypts the login either way; this is about the rest.
            config.encryption(if address.flag("encrypt") { EncryptionLevel::Required } else { EncryptionLevel::Off });
            if address.flag("trust_cert") {
                config.trust_cert();
            }
            let tcp = TcpStream::connect(config.get_addr()).await.context("could not reach the server")?;
            tcp.set_nodelay(true)?;
            let client = Client::connect(config, tcp.compat_write()).await?;
            Ok(Arc::new(SqlServerConnection { client: Arc::new(Mutex::new(client)) }) as Arc<dyn Connection>)
        })
        .boxed()
    }
}

struct SqlServerConnection {
    /// One statement at a time: the protocol allows no more on a connection.
    client: Arc<Mutex<Link>>,
}

fn value(data: ColumnData<'static>) -> Value {
    fn text<T: ToString>(value: Option<T>) -> Value {
        value.map_or(Value::Null, |value| Value::Text(value.to_string()))
    }
    fn whole<T: Into<i64>>(value: Option<T>) -> Value {
        value.map_or(Value::Null, |value| Value::Int(value.into()))
    }
    match data {
        ColumnData::U8(value) => whole(value),
        ColumnData::I16(value) => whole(value),
        ColumnData::I32(value) => whole(value),
        ColumnData::I64(value) => whole(value),
        ColumnData::F32(value) => value.map_or(Value::Null, |value| Value::Float(value.into())),
        ColumnData::F64(value) => value.map_or(Value::Null, Value::Float),
        ColumnData::Bit(value) => value.map_or(Value::Null, Value::Bool),
        ColumnData::String(value) => text(value),
        ColumnData::Guid(value) => text(value),
        ColumnData::Xml(value) => text(value.map(|xml| xml.into_owned().into_string())),
        ColumnData::Numeric(value) => value.map_or(Value::Null, |value| crate::number(&value.to_string())),
        ColumnData::Binary(value) => value.map_or(Value::Null, |bytes| Value::Bytes(bytes.len())),
        // Dates and times, written the way people write them.
        ref date @ (ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_)) => {
            text(chrono::NaiveDateTime::from_sql(date).ok().flatten().map(|at| at.format("%Y-%m-%d %H:%M:%S%.f").to_string()))
        }
        ref date @ ColumnData::Date(_) => text(chrono::NaiveDate::from_sql(date).ok().flatten()),
        ref time @ ColumnData::Time(_) => text(chrono::NaiveTime::from_sql(time).ok().flatten()),
        ref at @ ColumnData::DateTimeOffset(_) => text(chrono::DateTime::<chrono::Utc>::from_sql(at).ok().flatten().map(|at| at.to_rfc3339())),
    }
}

/// A value on its way in.
struct Param<'a>(&'a Value);

impl ToSql for Param<'_> {
    fn to_sql(&self) -> ColumnData<'_> {
        match self.0 {
            // Binary is refused before it gets this far.
            Value::Null | Value::Bytes(_) => ColumnData::String(None),
            Value::Bool(flag) => ColumnData::Bit(Some(*flag)),
            Value::Int(whole) => ColumnData::I64(Some(*whole)),
            Value::Float(float) => ColumnData::F64(Some(*float)),
            Value::Text(text) => ColumnData::String(Some(text.as_str().into())),
        }
    }
}

/// Whether a statement only changes rows, so that the answer worth
/// having is how many. When in doubt the answer is no, which loses the
/// count but never a result.
fn only_changes_rows(sql: &str) -> bool {
    let start: String = sql.trim_start().chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
    matches!(start.as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE") && !sql.to_ascii_uppercase().contains("OUTPUT")
}

/// Runs a statement, sending its values apart from it.
async fn run(client: &mut Link, statement: &Statement) -> anyhow::Result<QueryResult> {
    let result = run_unchecked(client, statement).await?;
    statement.check(&result)?;
    Ok(result)
}

async fn run_unchecked(client: &mut Link, statement: &Statement) -> anyhow::Result<QueryResult> {
    if statement.params.iter().any(|value| matches!(value, Value::Bytes(_))) {
        anyhow::bail!("binary values cannot be sent");
    }
    let bound = !statement.params.is_empty();
    let sql = if bound { placeholders(&statement.sql, statement.params.len(), |index| format!("@P{index}"))? } else { statement.sql.clone() };
    let values: Vec<Param> = statement.params.iter().map(Param).collect();
    let values: Vec<&dyn ToSql> = values.iter().map(|value| value as &dyn ToSql).collect();
    if only_changes_rows(&sql) {
        let done = client.execute(sql, &values).await?;
        return Ok(QueryResult { columns: Vec::new(), rows: Vec::new(), affected: Some(done.rows_affected().iter().sum()) });
    }
    let mut stream = if bound { client.query(sql, &values).await? } else { client.simple_query(sql).await? };
    let columns: Vec<String> = stream.columns().await?.map(|columns| columns.iter().map(|column| column.name().to_owned()).collect()).unwrap_or_default();
    if columns.is_empty() {
        // Run to the end so an error in the statement is reported.
        stream.into_results().await?;
        return Ok(QueryResult { columns, rows: Vec::new(), affected: None });
    }
    let rows = stream.into_first_result().await?;
    Ok(QueryResult { columns, rows: rows.into_iter().map(|row| row.into_iter().map(value).collect()).collect(), affected: None })
}

async fn command(client: &mut Link, sql: &'static str) -> anyhow::Result<()> {
    client.simple_query(sql).await?.into_results().await?;
    Ok(())
}

impl Connection for SqlServerConnection {
    fn dialect(&self) -> &'static str {
        "sqlserver"
    }

    fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let client = self.client.clone();
        on_runtime(async move { run(&mut *client.lock().await, &statement).await }).boxed()
    }

    fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>> {
        let client = self.client.clone();
        on_runtime(async move {
            let mut client = client.lock().await;
            command(&mut client, "BEGIN TRANSACTION").await?;
            let mut results = Vec::with_capacity(statements.len());
            for statement in &statements {
                match run(&mut client, statement).await {
                    Ok(result) => results.push(result),
                    Err(error) => {
                        // Some errors end the transaction by themselves; either way none of it stays.
                        let _ = command(&mut client, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
                        return Err(error);
                    }
                }
            }
            command(&mut client, "COMMIT TRANSACTION").await?;
            Ok(results)
        })
        .boxed()
    }

    fn columns(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<ColumnInfo>>> {
        let mut statement = Statement::new(
            "SELECT c.COLUMN_NAME, c.DATA_TYPE, c.IS_NULLABLE,
                    CASE WHEN c.COLUMN_DEFAULT IS NOT NULL
                           OR COLUMNPROPERTY(OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME)), c.COLUMN_NAME, 'IsIdentity') = 1
                           OR COLUMNPROPERTY(OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME)), c.COLUMN_NAME, 'IsComputed') = 1
                         THEN 1 ELSE 0 END
               FROM INFORMATION_SCHEMA.COLUMNS c WHERE c.TABLE_NAME = ?",
        )
        .bind(table.name.as_str());
        if let Some(schema) = &table.schema {
            statement.sql.push_str(" AND c.TABLE_SCHEMA = ?");
            statement.params.push(Value::Text(schema.clone()));
        }
        statement.sql.push_str(" ORDER BY c.ORDINAL_POSITION");
        let query = self.execute(statement);
        async move {
            Ok(query
                .await?
                .rows
                .iter()
                .map(|row| {
                    let type_name = as_text(&row[1]);
                    // Despite the name, a counter the server keeps, not a time.
                    let counter = matches!(type_name.as_str(), "timestamp" | "rowversion");
                    ColumnInfo {
                        name: as_text(&row[0]),
                        kind: if counter { ColumnKind::Binary } else { kind_of(&type_name) },
                        type_name,
                        nullable: as_text(&row[2]) == "YES",
                        choices: Vec::new(),
                        generated: counter || row[3] == Value::Int(1),
                    }
                })
                .collect())
        }
        .boxed()
    }

    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>> {
        let query = self.query("SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM INFORMATION_SCHEMA.TABLES ORDER BY TABLE_SCHEMA, TABLE_NAME");
        async move { Ok(query.await?.rows.into_iter().filter_map(crate::table_from_row).collect()) }.boxed()
    }

    fn quote(&self, name: &str) -> String {
        format!("[{}]", name.replace(']', "]]"))
    }

    fn literal(&self, value: &Value) -> anyhow::Result<String> {
        match value {
            // Without the N, text outside the database's code page is lost.
            Value::Text(_) => Ok(format!("N{}", crate::standard_literal(value, "1", "0")?)),
            other => crate::standard_literal(other, "1", "0"),
        }
    }

    fn select_ordered(&self, table: &TableInfo, by: &[String], limit: u64, offset: u64) -> String {
        // SQL Server pages only over an ordering, so when none is asked for one that changes nothing is given.
        let order = if by.is_empty() { "(SELECT NULL)".to_owned() } else { by.iter().map(|name| self.quote(name)).collect::<Vec<_>>().join(", ") };
        format!("SELECT * FROM {} ORDER BY {order} OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY", self.table_name(table))
    }
}
