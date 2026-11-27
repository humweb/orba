use std::sync::Arc;

use forge_ai::on_runtime;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use mysql_async::consts::ColumnType;
use mysql_async::prelude::{Protocol, Queryable};
use mysql_async::{OptsBuilder, Params, Pool, Row, SslOpts, TxOpts};

use crate::{Address, ColumnInfo, ColumnKind, Connection, Driver, QueryResult, Statement, TableInfo, Value, as_text, kind_of, number};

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
                .pass(Some(address.password.clone()))
                // Count the rows a change found, as the other databases do,
                // not only those it left different.
                .client_found_rows(true);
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
        mysql_async::Value::Date(year, month, day, hour, minute, second, micros) => {
            let mut text = format!("{year:04}-{month:02}-{day:02}");
            if kind != MYSQL_TYPE_DATE && kind != MYSQL_TYPE_NEWDATE {
                text.push_str(&format!(" {hour:02}:{minute:02}:{second:02}"));
                if micros > 0 {
                    text.push_str(&format!(".{micros:06}"));
                }
            }
            Value::Text(text)
        }
        // A length of time, which can be negative or longer than a day.
        mysql_async::Value::Time(negative, days, hours, minutes, seconds, micros) => {
            let mut text = format!("{}{:02}:{minutes:02}:{seconds:02}", if negative { "-" } else { "" }, days * 24 + u32::from(hours));
            if micros > 0 {
                text.push_str(&format!(".{micros:06}"));
            }
            Value::Text(text)
        }
    }
}

fn bind(value: &Value) -> anyhow::Result<mysql_async::Value> {
    Ok(match value {
        Value::Null => mysql_async::Value::NULL,
        Value::Bool(flag) => mysql_async::Value::Int((*flag).into()),
        Value::Int(whole) => mysql_async::Value::Int(*whole),
        Value::Float(float) => mysql_async::Value::Double(*float),
        Value::Text(text) => mysql_async::Value::Bytes(text.clone().into_bytes()),
        Value::Bytes(_) => anyhow::bail!("binary values cannot be sent"),
    })
}

async fn gather<P: Protocol>(mut results: mysql_async::QueryResult<'_, '_, P>) -> anyhow::Result<QueryResult> {
    let columns = results.columns().map(|columns| columns.iter().map(|column| (column.name_str().into_owned(), column.column_type())).collect::<Vec<_>>());
    let affected = results.affected_rows();
    let rows: Vec<Row> = results.collect().await.map_err(explain)?;
    let Some(columns) = columns.filter(|columns| !columns.is_empty()) else {
        return Ok(QueryResult { columns: Vec::new(), rows: Vec::new(), affected: Some(affected) });
    };
    let rows = rows.into_iter().map(|row| row.unwrap().into_iter().zip(&columns).map(|(cell, (_, kind))| value(cell, *kind)).collect()).collect();
    Ok(QueryResult { columns: columns.into_iter().map(|(name, _)| name).collect(), rows, affected: None })
}

/// Runs a statement, sending its values apart from it. One with no
/// values goes as plain text, which is the only way MySQL takes some
/// statements.
async fn run(connection: &mut impl Queryable, statement: &Statement) -> anyhow::Result<QueryResult> {
    let result = run_unchecked(connection, statement).await?;
    statement.check(&result)?;
    Ok(result)
}

async fn run_unchecked(connection: &mut impl Queryable, statement: &Statement) -> anyhow::Result<QueryResult> {
    if statement.params.is_empty() {
        return gather(connection.query_iter(statement.sql.as_str()).await.map_err(explain)?).await;
    }
    let values = statement.params.iter().map(bind).collect::<anyhow::Result<Vec<_>>>()?;
    gather(connection.exec_iter(statement.sql.as_str(), Params::Positional(values)).await.map_err(explain)?).await
}

/// The choices in a type written as `enum('a','b')`.
fn choices(column_type: &str) -> Vec<String> {
    let Some(inner) = column_type.strip_prefix("enum(").and_then(|rest| rest.strip_suffix(')')) else { return Vec::new() };
    let mut found = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            continue;
        }
        let mut choice = String::new();
        while let Some(c) = chars.next() {
            match c {
                // A doubled quote is a quote inside the choice.
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    choice.push('\'');
                }
                '\'' => break,
                other => choice.push(other),
            }
        }
        found.push(choice);
    }
    found
}

impl Connection for MySqlConnection {
    fn dialect(&self) -> &'static str {
        "mysql"
    }

    fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        let pool = self.pool.clone();
        on_runtime(async move {
            let mut connection = pool.get_conn().await.map_err(explain)?;
            run(&mut connection, &statement).await
        })
        .boxed()
    }

    fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>> {
        let pool = self.pool.clone();
        on_runtime(async move {
            let mut connection = pool.get_conn().await.map_err(explain)?;
            // Dropped without being committed, it undoes itself.
            let mut transaction = connection.start_transaction(TxOpts::default()).await.map_err(explain)?;
            let mut results = Vec::with_capacity(statements.len());
            for statement in &statements {
                results.push(run(&mut transaction, statement).await?);
            }
            transaction.commit().await.map_err(explain)?;
            Ok(results)
        })
        .boxed()
    }

    fn columns(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<ColumnInfo>>> {
        let query = self.execute(
            Statement::new(
                "SELECT column_name, data_type, column_type, is_nullable, column_default, extra FROM information_schema.columns
                 WHERE table_name = ? AND table_schema = COALESCE(?, DATABASE()) ORDER BY ordinal_position",
            )
            .bind(table.name.as_str())
            .bind(table.schema.clone()),
        );
        async move {
            Ok(query
                .await?
                .rows
                .iter()
                .map(|row| {
                    let (type_name, full, extra) = (as_text(&row[1]), as_text(&row[2]), as_text(&row[5]).to_lowercase());
                    let choices = choices(&full);
                    ColumnInfo {
                        name: as_text(&row[0]),
                        kind: if full.starts_with("tinyint(1)") {
                            // How MySQL stores what it lets you declare as BOOLEAN.
                            ColumnKind::Bool
                        } else if !choices.is_empty() || matches!(type_name.as_str(), "set" | "year" | "bit") {
                            ColumnKind::Text
                        } else {
                            kind_of(&type_name)
                        },
                        type_name,
                        nullable: as_text(&row[3]) == "YES",
                        choices,
                        generated: row[4] != Value::Null || extra.contains("auto_increment") || extra.contains("generated"),
                    }
                })
                .collect())
        }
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
