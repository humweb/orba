use std::sync::Arc;

use anyhow::Context as _;
use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql as _};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt as _};

use crate::{Address, Connection, Driver, QueryResult, TableInfo, Value};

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
    client: Arc<Mutex<Client<Compat<TcpStream>>>>,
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

impl Connection for SqlServerConnection {
    fn dialect(&self) -> &'static str {
        "sqlserver"
    }

    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let (client, sql) = (self.client.clone(), sql.to_owned());
        on_runtime(async move {
            let mut client = client.lock().await;
            let mut stream = client.simple_query(sql).await?;
            let columns: Vec<String> = stream.columns().await?.map(|columns| columns.iter().map(|column| column.name().to_owned()).collect()).unwrap_or_default();
            if columns.is_empty() {
                // Run to the end so an error in the statement is reported.
                stream.into_results().await?;
                return Ok(QueryResult { columns, rows: Vec::new(), affected: None });
            }
            let rows = stream.into_first_result().await?;
            Ok(QueryResult { columns, rows: rows.into_iter().map(|row| row.into_iter().map(value).collect()).collect(), affected: None })
        })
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

    fn select_page(&self, table: &TableInfo, limit: u64, offset: u64) -> String {
        // SQL Server pages only over an ordering, so one that changes nothing is given.
        format!("SELECT * FROM {} ORDER BY (SELECT NULL) OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY", self.table_name(table))
    }
}
