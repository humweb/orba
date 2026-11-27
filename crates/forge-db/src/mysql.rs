use std::sync::Arc;

use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use mysql_async::consts::ColumnType;
use mysql_async::prelude::Queryable as _;
use mysql_async::{OptsBuilder, Pool, Row, SslOpts};

use crate::{Address, Connection, Driver, QueryResult, TableInfo, Value, number};

pub(crate) struct MySql;

impl Driver for MySql {
    fn name(&self) -> &'static str {
        "MySQL"
    }

    fn schemes(&self) -> &'static [&'static str] {
        &["mysql", "mariadb"]
    }

    fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
        let address = Address::parse(address);
        on_runtime(async move {
            let address = address?;
            let mut options = OptsBuilder::default()
                .ip_or_hostname(address.host.clone())
                .tcp_port(address.port.unwrap_or(3306))
                .user(Some(address.user.clone()))
                .pass(Some(address.password.clone()));
            if !address.database.is_empty() {
                options = options.db_name(Some(address.database.clone()));
            }
            if address.flag("require_ssl") || address.flag("sslmode") {
                options = options.ssl_opts(Some(SslOpts::default().with_danger_accept_invalid_certs(address.flag("trust_cert"))));
            }
            let pool = Pool::new(options);
            // Fail now, with the reason, rather than on the first query.
            drop(pool.get_conn().await.map_err(explain)?);
            Ok(Arc::new(MySqlConnection { pool }) as Arc<dyn Connection>)
        })
        .boxed()
    }
}

/// The server's own words for what went wrong, without the wrapping
/// that would otherwise repeat them.
fn explain(error: mysql_async::Error) -> anyhow::Error {
    match error {
        mysql_async::Error::Server(server) => anyhow::anyhow!("{} (error {})", server.message, server.code),
        other => anyhow::anyhow!(other.to_string()),
    }
}

struct MySqlConnection {
    pool: Pool,
}

fn value(value: mysql_async::Value, kind: ColumnType) -> Value {
    use ColumnType::*;
    match value {
        mysql_async::Value::NULL => Value::Null,
        mysql_async::Value::Int(whole) => Value::Int(whole),
        mysql_async::Value::UInt(whole) => i64::try_from(whole).map(Value::Int).unwrap_or_else(|_| Value::Text(whole.to_string())),
        mysql_async::Value::Float(float) => Value::Float(float.into()),
        mysql_async::Value::Double(float) => Value::Float(float),
        mysql_async::Value::Bytes(bytes) => match kind {
            MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_LONG | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_INT24 | MYSQL_TYPE_YEAR | MYSQL_TYPE_FLOAT
            | MYSQL_TYPE_DOUBLE | MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => number(&String::from_utf8_lossy(&bytes)),
            // A text column is sent with a blob type but is valid text; real
            // binary is not.
            _ => match String::from_utf8(bytes) {
                Ok(text) => Value::Text(text),
                Err(binary) => Value::Bytes(binary.as_bytes().len()),
            },
        },
        // Dates and times, written the way MySQL itself writes them.
        other => Value::Text(other.as_sql(true).trim_matches('\'').to_owned()),
    }
}

impl Connection for MySqlConnection {
    fn dialect(&self) -> &'static str {
        "mysql"
    }

    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let (pool, sql) = (self.pool.clone(), sql.to_owned());
        on_runtime(async move {
            let mut connection = pool.get_conn().await.map_err(explain)?;
            let mut results = connection.query_iter(sql).await.map_err(explain)?;
            let columns = results.columns().map(|columns| columns.iter().map(|column| (column.name_str().into_owned(), column.column_type())).collect::<Vec<_>>());
            let affected = results.affected_rows();
            let rows: Vec<Row> = results.collect().await.map_err(explain)?;
            let Some(columns) = columns.filter(|columns| !columns.is_empty()) else {
                return Ok(QueryResult { columns: Vec::new(), rows: Vec::new(), affected: Some(affected) });
            };
            let rows = rows
                .into_iter()
                .map(|row| row.unwrap().into_iter().zip(&columns).map(|(cell, (_, kind))| value(cell, *kind)).collect())
                .collect();
            Ok(QueryResult { columns: columns.into_iter().map(|(name, _)| name).collect(), rows, affected: None })
        })
        .boxed()
    }

    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>> {
        let query = self.query(
            "SELECT table_schema, table_name, table_type FROM information_schema.tables
             WHERE table_schema = DATABASE() ORDER BY table_name",
        );
        async move { Ok(query.await?.rows.into_iter().filter_map(crate::table_from_row).collect()) }.boxed()
    }

    fn quote(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }

    fn literal(&self, value: &Value) -> anyhow::Result<String> {
        match value {
            // MySQL reads a backslash in text as the start of an escape,
            // so one that is meant as a backslash has to be doubled.
            Value::Text(text) => crate::standard_literal(&Value::Text(text.replace('\\', "\\\\")), "1", "0"),
            other => crate::standard_literal(other, "1", "0"),
        }
    }
}
