use std::sync::Arc;

use anyhow::Context as _;
use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use tokio::sync::Mutex;
use tokio_postgres::types::private::BytesMut;
use tokio_postgres::types::{Format, FromSql, IsNull, Kind, ToSql, Type, to_sql_checked};
use tokio_postgres::{Client, Config, GenericClient, NoTls, SimpleQueryMessage};

use crate::{Address, ColumnInfo, Connection, Driver, QueryResult, Statement, TableInfo, Value, as_text, kind_of, number, placeholders};

type Failure = Box<dyn std::error::Error + Sync + Send>;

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
            Ok(Arc::new(PostgresConnection { client: Arc::new(Mutex::new(client)) }) as Arc<dyn Connection>)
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
    /// One caller at a time, so that nobody else's statement lands in the
    /// middle of a transaction.
    client: Arc<Mutex<Client>>,
}

/// A value on its way in. It is sent as text and the server reads it as
/// whatever the statement needs there, the same as it would a quoted
/// value, except that it never passes through the SQL.
#[derive(Debug)]
struct Param<'a>(&'a Value);

impl ToSql for Param<'_> {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Failure> {
        match self.0 {
            Value::Null => return Ok(IsNull::Yes),
            Value::Bool(flag) => out.extend_from_slice(if *flag { b"true" } else { b"false" }),
            Value::Int(whole) => out.extend_from_slice(whole.to_string().as_bytes()),
            Value::Float(float) => out.extend_from_slice(float.to_string().as_bytes()),
            Value::Text(text) => out.extend_from_slice(text.as_bytes()),
            Value::Bytes(_) => return Err("binary values cannot be sent".into()),
        }
        Ok(IsNull::No)
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

/// A value on its way out of a statement that bound values, which the
/// server answers in its own packed form rather than as text.
struct Raw(Value);

impl<'a> FromSql<'a> for Raw {
    fn from_sql(kind: &Type, raw: &'a [u8]) -> Result<Self, Failure> {
        Ok(Raw(unpack(kind, raw).unwrap_or(Value::Bytes(raw.len()))))
    }

    fn from_sql_null(_: &Type) -> Result<Self, Failure> {
        Ok(Raw(Value::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// Reads a whole number of `N` bytes, most significant first.
fn whole<const N: usize>(raw: &[u8]) -> Option<[u8; N]> {
    raw.try_into().ok()
}

/// The moment PostgreSQL counts dates and times from.
fn epoch() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap_or_default().and_time(chrono::NaiveTime::MIN)
}

fn moment(raw: &[u8], suffix: &str) -> Option<Value> {
    let micros = i64::from_be_bytes(whole(raw)?);
    Some(Value::Text(match micros {
        i64::MAX => "infinity".to_owned(),
        i64::MIN => "-infinity".to_owned(),
        _ => format!("{}{suffix}", epoch().checked_add_signed(chrono::Duration::microseconds(micros))?.format("%Y-%m-%d %H:%M:%S%.f")),
    }))
}

/// An exact decimal: groups of four digits, with a count of how many
/// groups come before the point and how many digits are kept after it.
fn decimal(raw: &[u8]) -> Option<String> {
    let field = |index: usize| Some(i16::from_be_bytes(whole(raw.get(index * 2..index * 2 + 2)?)?));
    let (count, weight, sign, scale) = (field(0)? as usize, field(1)? as i64, field(2)? as u16, field(3)? as usize);
    match sign {
        0xC000 => return Some("NaN".to_owned()),
        0xD000 => return Some("Infinity".to_owned()),
        0xF000 => return Some("-Infinity".to_owned()),
        _ => {}
    }
    let group = |index: i64| if index >= 0 && (index as usize) < count { field(4 + index as usize) } else { Some(0) };
    let mut text = String::new();
    if sign == 0x4000 {
        text.push('-');
    }
    if weight < 0 {
        text.push('0');
    }
    for index in 0..=weight {
        let digits = group(index)?;
        text.push_str(&if index == 0 { digits.to_string() } else { format!("{digits:04}") });
    }
    if scale > 0 {
        let mut fraction = String::new();
        let mut index = weight + 1;
        while fraction.len() < scale {
            fraction.push_str(&format!("{:04}", group(index)?));
            index += 1;
        }
        text.push('.');
        text.push_str(&fraction[..scale]);
    }
    Some(text)
}

/// A list, written the way PostgreSQL writes one: `{1,2,3}`.
fn list(member: &Type, raw: &[u8]) -> Option<Value> {
    let int = |at: usize| Some(i32::from_be_bytes(whole(raw.get(at..at + 4)?)?));
    match int(0)? {
        0 => return Some(Value::Text("{}".to_owned())),
        1 => {}
        // Lists of lists are left as a size.
        _ => return None,
    }
    let count = int(12)?;
    let mut at = 20;
    let mut items = Vec::new();
    for _ in 0..count {
        let length = int(at)?;
        at += 4;
        if length < 0 {
            items.push("NULL".to_owned());
            continue;
        }
        let item = raw.get(at..at + length as usize)?;
        at += length as usize;
        items.push(match unpack(member, item)? {
            Value::Text(text) if text.is_empty() || text.contains([',', '"', '\\', '{', '}', ' ']) => {
                format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
            }
            other => as_text(&other),
        });
    }
    Some(Value::Text(format!("{{{}}}", items.join(","))))
}

/// Turns a value in the server's packed form into the kind its column
/// holds. `None` means it could not be read, and only its size is shown.
fn unpack(kind: &Type, raw: &[u8]) -> Option<Value> {
    match kind.kind() {
        // A type defined as a narrower version of another is packed the same.
        Kind::Domain(base) => return unpack(base, raw),
        Kind::Array(member) => return list(member, raw),
        _ => {}
    }
    Some(match *kind {
        Type::BOOL => Value::Bool(*raw.first()? != 0),
        Type::INT2 => Value::Int(i16::from_be_bytes(whole(raw)?).into()),
        Type::INT4 => Value::Int(i32::from_be_bytes(whole(raw)?).into()),
        Type::INT8 => Value::Int(i64::from_be_bytes(whole(raw)?)),
        Type::OID => Value::Int(u32::from_be_bytes(whole(raw)?).into()),
        Type::FLOAT4 => Value::Float(f32::from_be_bytes(whole(raw)?).to_string().parse().ok()?),
        Type::FLOAT8 => Value::Float(f64::from_be_bytes(whole(raw)?)),
        Type::NUMERIC => number(&decimal(raw)?),
        Type::DATE => match i32::from_be_bytes(whole(raw)?) {
            i32::MAX => Value::Text("infinity".to_owned()),
            i32::MIN => Value::Text("-infinity".to_owned()),
            days => Value::Text(epoch().date().checked_add_signed(chrono::Duration::days(days.into()))?.to_string()),
        },
        Type::TIME => {
            let micros = i64::from_be_bytes(whole(raw)?);
            Value::Text((chrono::NaiveTime::MIN + chrono::Duration::microseconds(micros)).format("%H:%M:%S%.f").to_string())
        }
        Type::TIMESTAMP => moment(raw, "")?,
        // Kept as the moment it is, said in universal time.
        Type::TIMESTAMPTZ => moment(raw, "+00")?,
        Type::UUID => {
            let hex: String = whole::<16>(raw)?.iter().map(|byte| format!("{byte:02x}")).collect();
            Value::Text(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
        }
        Type::BYTEA => Value::Bytes(raw.len()),
        // One byte saying which version of the format follows, then the text.
        Type::JSONB => Value::Text(String::from_utf8(raw.get(1..)?.to_vec()).ok()?),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::JSON | Type::UNKNOWN => Value::Text(String::from_utf8(raw.to_vec()).ok()?),
        _ if matches!(kind.kind(), Kind::Enum(_)) => Value::Text(String::from_utf8(raw.to_vec()).ok()?),
        // Anything else that happens to be sent as readable text.
        _ => match std::str::from_utf8(raw) {
            Ok(text) if !text.contains(|c: char| c.is_control() && !c.is_whitespace()) => Value::Text(text.to_owned()),
            _ => return None,
        },
    })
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

async fn run_plain(client: &impl GenericClient, sql: &str) -> anyhow::Result<QueryResult> {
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

/// Runs a statement, sending its values apart from it.
async fn run(client: &impl GenericClient, statement: &Statement) -> anyhow::Result<QueryResult> {
    let result = run_unchecked(client, statement).await?;
    statement.check(&result)?;
    Ok(result)
}

async fn run_unchecked(client: &impl GenericClient, statement: &Statement) -> anyhow::Result<QueryResult> {
    if statement.params.is_empty() {
        return run_plain(client, &statement.sql).await;
    }
    let sql = placeholders(&statement.sql, statement.params.len(), |index| format!("${index}"))?;
    let prepared = client.prepare(&sql).await.map_err(explain)?;
    let values: Vec<Param> = statement.params.iter().map(Param).collect();
    let values: Vec<&(dyn ToSql + Sync)> = values.iter().map(|value| value as &(dyn ToSql + Sync)).collect();
    let columns: Vec<String> = prepared.columns().iter().map(|column| column.name().to_owned()).collect();
    if columns.is_empty() {
        let affected = client.execute(&prepared, &values).await.map_err(explain)?;
        return Ok(QueryResult { columns, rows: Vec::new(), affected: Some(affected) });
    }
    let mut rows = Vec::new();
    for row in client.query(&prepared, &values).await.map_err(explain)? {
        let cells = (0..row.len()).map(|index| row.try_get::<_, Raw>(index).map(|raw| raw.0)).collect::<Result<Vec<_>, _>>().map_err(explain)?;
        rows.push(cells);
    }
    Ok(QueryResult { columns, rows, affected: None })
}

impl Connection for PostgresConnection {
    fn dialect(&self) -> &'static str {
        "postgres"
    }

    fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let client = self.client.clone();
        on_runtime(async move { run(&*client.lock().await, &statement).await }).boxed()
    }

    fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>> {
        let client = self.client.clone();
        on_runtime(async move {
            let mut client = client.lock().await;
            // Dropped without being committed, it undoes itself.
            let transaction = client.transaction().await.map_err(explain)?;
            let mut results = Vec::with_capacity(statements.len());
            for statement in &statements {
                results.push(run(&transaction, statement).await?);
            }
            transaction.commit().await.map_err(explain)?;
            Ok(results)
        })
        .boxed()
    }

    fn columns(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<ColumnInfo>>> {
        let mut statement = Statement::new(
            "SELECT c.column_name::text, c.data_type::text, c.udt_name::text, c.is_nullable::text,
                    (c.column_default IS NOT NULL OR c.is_identity = 'YES' OR c.is_generated = 'ALWAYS') AS filled_in,
                    (SELECT string_agg(e.enumlabel::text, chr(31) ORDER BY e.enumsortorder)
                       FROM pg_enum e JOIN pg_type t ON t.oid = e.enumtypid JOIN pg_namespace n ON n.oid = t.typnamespace
                      WHERE t.typname = c.udt_name AND n.nspname = c.udt_schema) AS choices
               FROM information_schema.columns c WHERE c.table_name = ?",
        )
        .bind(table.name.as_str());
        if let Some(schema) = &table.schema {
            statement.sql.push_str(" AND c.table_schema = ?");
            statement.params.push(Value::Text(schema.clone()));
        }
        statement.sql.push_str(" ORDER BY c.ordinal_position");
        let query = self.execute(statement);
        async move {
            Ok(query
                .await?
                .rows
                .iter()
                .map(|row| {
                    let standard = as_text(&row[1]);
                    // Types the standard has no name for go by their own.
                    let type_name = if matches!(standard.as_str(), "USER-DEFINED" | "ARRAY") { as_text(&row[2]) } else { standard.clone() };
                    let choices: Vec<String> = match &row[5] {
                        Value::Text(labels) => labels.split('\u{1f}').map(str::to_owned).collect(),
                        _ => Vec::new(),
                    };
                    ColumnInfo {
                        name: as_text(&row[0]),
                        kind: if choices.is_empty() && standard != "ARRAY" { kind_of(&standard) } else { crate::ColumnKind::Text },
                        type_name,
                        nullable: as_text(&row[3]) == "YES",
                        choices,
                        generated: row[4] == Value::Bool(true),
                    }
                })
                .collect())
        }
        .boxed()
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
