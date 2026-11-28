//! Orba DB: one way to talk to many databases.
//!
//! A [`Connection`] runs SQL and lists tables, whatever is on the other
//! end. Orba comes with drivers for SQLite, PostgreSQL, MySQL (and
//! MariaDB) and SQL Server, chosen by the address:
//!
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use orba_db::Drivers;
//!
//! let drivers = Drivers::built_in();
//! let db = drivers.connect("postgres://app:secret@localhost:5432/shop").await?;
//! let result = db.query("SELECT id, name FROM customers ORDER BY id").await?;
//! for table in db.tables().await? {
//!     println!("{}", table.name);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! | Database | Address |
//! |---|---|
//! | SQLite | `sqlite:///path/to/file.db`, or `sqlite::memory:` |
//! | PostgreSQL | `postgres://user:password@host:5432/database` |
//! | MySQL, MariaDB | `mysql://user:password@host:3306/database` |
//! | SQL Server | `sqlserver://user:password@host:1433/database` |
//!
//! Add `?sslmode=require` (PostgreSQL), `?require_ssl=true` (MySQL) or
//! `?encrypt=true` (SQL Server) to encrypt the connection, and
//! `&trust_cert=true` to accept a certificate that cannot be verified,
//! such as a development server's.
//!
//! Values never go into the SQL itself. Put a `?` where each belongs and
//! hand the values over separately, so nothing a person types can be read
//! as part of the statement:
//!
//! ```no_run
//! # async fn run(db: std::sync::Arc<dyn orba_db::Connection>) -> anyhow::Result<()> {
//! use orba_db::Statement;
//!
//! let found = db.execute(Statement::new("SELECT * FROM customers WHERE name = ? AND active = ?").bind("O'Brien").bind(true)).await?;
//! // Several statements that must all happen, or none:
//! db.transaction(vec![
//!     Statement::new("UPDATE accounts SET balance = balance - ? WHERE id = ?").bind(50).bind(1),
//!     Statement::new("UPDATE accounts SET balance = balance + ? WHERE id = ?").bind(50).bind(2),
//! ])
//! .await?;
//! # Ok(())
//! # }
//! ```
//!
//! An address holds a password. Keep it in a
//! [`SecretStore`](orba_data::SecretStore), not in settings or source.
//!
//! Any other database is added by implementing [`Driver`] and
//! [`Connection`] and calling [`Drivers::register`].

#[cfg(feature = "mysql")]
mod mysql;
#[cfg(feature = "postgres")]
mod postgres;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(feature = "sqlserver")]
mod sqlserver;

use std::sync::Arc;

use anyhow::{Context as _, bail};
use futures::future::BoxFuture;

/// One value from a database.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Text, and everything best shown as text: dates, times, UUIDs, JSON,
    /// and numbers too precise to hold as a float.
    Text(String),
    /// Binary data, kept as its length only.
    Bytes(usize),
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::Text(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::Text(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Value::Int(value.into())
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::Float(value)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Value::Null, Into::into)
    }
}

/// SQL with a `?` wherever a value belongs, and the values to put there.
/// The values are sent to the database apart from the SQL, so whatever
/// they contain is only ever data.
///
/// On PostgreSQL the `?` operator on JSON cannot be written in a
/// statement that binds values; use `jsonb_exists` instead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Value>,
    /// How many rows the statement must change, if that matters. See
    /// [`expecting`](Self::expecting).
    pub expected: Option<u64>,
}

impl Statement {
    pub fn new(sql: impl Into<String>) -> Self {
        Self { sql: sql.into(), params: Vec::new(), expected: None }
    }

    /// Makes the statement fail unless it changes exactly this many rows.
    /// In a [transaction](Connection::transaction) that undoes everything,
    /// which is how to save a change to a row only if the row is still
    /// there. Run on its own, a statement that changed the wrong number
    /// of rows has already changed them, and the error only says so.
    pub fn expecting(mut self, rows: u64) -> Self {
        self.expected = Some(rows);
        self
    }

    /// Checks a result against what was expected. For drivers to call.
    pub fn check(&self, result: &QueryResult) -> anyhow::Result<()> {
        match (self.expected, result.affected) {
            (Some(expected), Some(changed)) if changed != expected => {
                bail!("the statement changed {changed} rows where {expected} was expected; a row may have been changed or removed by someone else")
            }
            (Some(_), None) => bail!("the statement was expected to change rows, but the database gave no count"),
            _ => Ok(()),
        }
    }

    /// Supplies the value for the next `?`.
    pub fn bind(mut self, value: impl Into<Value>) -> Self {
        self.params.push(value.into());
        self
    }
}

impl From<&str> for Statement {
    fn from(sql: &str) -> Self {
        Statement::new(sql)
    }
}

/// What a column holds, as far as choosing how to show and edit it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    Text,
    Integer,
    /// A number with a fractional part, exact or not.
    Decimal,
    Bool,
    Date,
    Time,
    DateTime,
    Binary,
}

/// One column of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: ColumnKind,
    /// The type as the database names it, such as `numeric` or `varchar`.
    pub type_name: String,
    pub nullable: bool,
    /// The values the column allows, if it only allows some: an enum.
    pub choices: Vec<String>,
    /// Whether the database fills the column in when a row is added
    /// without it: an auto-numbered id, or a column with a default.
    pub generated: bool,
}

/// Works out a column's kind from its type's name.
pub fn kind_of(type_name: &str) -> ColumnKind {
    let name = type_name.to_ascii_lowercase();
    let has = |part: &str| name.contains(part);
    if has("interval") || has("point") || has("range") {
        ColumnKind::Text
    } else if has("bool") || name == "bit" {
        ColumnKind::Bool
    } else if has("timestamp") || has("datetime") {
        ColumnKind::DateTime
    } else if has("date") {
        ColumnKind::Date
    } else if has("time") {
        ColumnKind::Time
    } else if has("int") || has("serial") {
        ColumnKind::Integer
    } else if has("numeric") || has("decimal") || has("real") || has("double") || has("float") || has("money") {
        ColumnKind::Decimal
    } else if has("blob") || has("binary") || has("bytea") || name == "image" {
        ColumnKind::Binary
    } else {
        ColumnKind::Text
    }
}

/// Rewrites the `?` placeholders in `sql` the way a database writes its
/// own, such as `$1` or `@P1`, and checks there is one for each value.
/// A `?` inside quotes or a comment is text, not a placeholder.
pub fn placeholders(sql: &str, values: usize, name: impl Fn(usize) -> String) -> anyhow::Result<String> {
    let mut out = String::with_capacity(sql.len() + values * 2);
    let mut count = 0;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '?' => {
                count += 1;
                out.push_str(&name(count));
            }
            // Text, quoted names, and MySQL's and SQL Server's ways of quoting names.
            '\'' | '"' | '`' | '[' => {
                let close = if c == '[' { ']' } else { c };
                out.push(c);
                while let Some(inner) = chars.next() {
                    out.push(inner);
                    if inner == close {
                        // A doubled quote is a quote inside the text.
                        if chars.peek() == Some(&close) {
                            out.push(chars.next().unwrap_or(close));
                        } else {
                            break;
                        }
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                out.push(c);
                for inner in chars.by_ref() {
                    out.push(inner);
                    if inner == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                out.push(c);
                let mut last = ' ';
                for inner in chars.by_ref() {
                    out.push(inner);
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
            }
            other => out.push(other),
        }
    }
    if count != values {
        bail!("the statement has {count} placeholders but {values} values were given");
    }
    Ok(out)
}

/// What a statement returned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryResult {
    /// The name of each result column. Empty for a statement that returns
    /// no rows, such as an `UPDATE`.
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// How many rows the statement changed, where the database says.
    pub affected: Option<u64>,
}

/// A table or view in a database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    /// The schema or database the table is in, where there is such a thing.
    pub schema: Option<String>,
    pub name: String,
    pub is_view: bool,
}

/// An open connection to a database. Cheap to share; statements run one
/// after another on it.
///
/// The futures returned can be awaited on any executor, including a UI
/// thread: the work happens on Orba's shared runtime.
pub trait Connection: Send + Sync + 'static {
    /// The kind of database, such as `postgres`.
    fn dialect(&self) -> &'static str;

    /// Runs one SQL statement as written, with no values to bind. For SQL
    /// the app wrote, or that the person using it typed in. To use a value
    /// from anywhere else, use [`execute`](Self::execute).
    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
        self.execute(Statement::new(sql))
    }

    /// Runs a statement, sending its values apart from its SQL.
    fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>>;

    /// Runs several statements so that either all of them take effect or
    /// none do. If one fails, the ones before it are undone and its error
    /// is returned.
    fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>>;

    /// The columns of a table, in order, with what each holds. Unless a
    /// driver says more, this reads the standard `information_schema`,
    /// which knows nothing of enums or auto-numbered columns.
    fn columns(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<ColumnInfo>>> {
        let mut statement =
            Statement::new("SELECT column_name, data_type, is_nullable, column_default FROM information_schema.columns WHERE table_name = ?").bind(table.name.as_str());
        if let Some(schema) = &table.schema {
            statement.sql.push_str(" AND table_schema = ?");
            statement.params.push(Value::Text(schema.clone()));
        }
        statement.sql.push_str(" ORDER BY ordinal_position");
        let query = self.execute(statement);
        Box::pin(async move {
            Ok(query
                .await?
                .rows
                .iter()
                .map(|row| {
                    let type_name = as_text(&row[1]);
                    ColumnInfo {
                        name: as_text(&row[0]),
                        kind: kind_of(&type_name),
                        type_name,
                        nullable: as_text(&row[2]).eq_ignore_ascii_case("yes"),
                        choices: Vec::new(),
                        generated: row[3] != Value::Null,
                    }
                })
                .collect())
        })
    }

    /// The tables and views a person would want to browse, leaving out the
    /// database's own.
    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>>;

    /// A name written so the database reads it as a name, whatever
    /// characters it contains.
    fn quote(&self, name: &str) -> String;

    /// A statement that reads `limit` rows of a table starting `offset`
    /// rows in. Databases differ in how this is said.
    fn select_page(&self, table: &TableInfo, limit: u64, offset: u64) -> String {
        self.select_ordered(table, &[], limit, offset)
    }

    /// The same, with the rows in the order of the columns named in
    /// `by`. Give it the table's primary key: a database is free to hand
    /// back unordered rows differently each time, so only ordered pages
    /// are sure not to repeat or skip rows.
    fn select_ordered(&self, table: &TableInfo, by: &[String], limit: u64, offset: u64) -> String {
        let order = if by.is_empty() { String::new() } else { format!(" ORDER BY {}", by.iter().map(|name| self.quote(name)).collect::<Vec<_>>().join(", ")) };
        format!("SELECT * FROM {}{order} LIMIT {limit} OFFSET {offset}", self.table_name(table))
    }

    /// A value written so the database reads it as that value and nothing
    /// else, whatever characters it contains. Use it for every value put
    /// into a statement. Binary data cannot be written this way.
    fn literal(&self, value: &Value) -> anyhow::Result<String> {
        standard_literal(value, "TRUE", "FALSE")
    }

    /// The columns that identify one row of a table, in order. Empty if
    /// the table has no primary key.
    fn primary_key(&self, table: &TableInfo) -> BoxFuture<'static, anyhow::Result<Vec<String>>> {
        let mut statement = Statement::new(
            "SELECT kcu.column_name FROM information_schema.table_constraints tc
             JOIN information_schema.key_column_usage kcu
               ON kcu.constraint_name = tc.constraint_name AND kcu.table_schema = tc.table_schema AND kcu.table_name = tc.table_name
             WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_name = ?",
        )
        .bind(table.name.as_str());
        if let Some(schema) = &table.schema {
            statement.sql.push_str(" AND tc.table_schema = ?");
            statement.params.push(Value::Text(schema.clone()));
        }
        statement.sql.push_str(" ORDER BY kcu.ordinal_position");
        let query = self.execute(statement);
        Box::pin(async move { Ok(query.await?.rows.into_iter().filter_map(|row| first_text(row)).collect()) })
    }

    /// A statement that adds a row with these columns set. Columns left
    /// out take whatever the database gives them: a default, the next id.
    fn insert_row(&self, table: &TableInfo, values: &[(String, Value)]) -> anyhow::Result<Statement> {
        if values.is_empty() {
            bail!("a new row needs a value in at least one column");
        }
        let names: Vec<String> = values.iter().map(|(name, _)| self.quote(name)).collect();
        let marks = vec!["?"; values.len()].join(", ");
        Ok(Statement {
            sql: format!("INSERT INTO {} ({}) VALUES ({marks})", self.table_name(table), names.join(", ")),
            params: values.iter().map(|(_, value)| value.clone()).collect(),
            expected: None,
        })
    }

    /// A statement that changes columns of the one row identified by
    /// `key`, which is that row's primary key: each column and its value.
    /// Refuses when there is no key, since the change could then land on
    /// any number of rows.
    fn update_row(&self, table: &TableInfo, changes: &[(String, Value)], key: &[(String, Value)]) -> anyhow::Result<Statement> {
        if changes.is_empty() {
            bail!("nothing was changed");
        }
        let (condition, key_values) = self.row_condition(table, key)?;
        let sets: Vec<String> = changes.iter().map(|(name, _)| format!("{} = ?", self.quote(name))).collect();
        let mut params: Vec<Value> = changes.iter().map(|(_, value)| value.clone()).collect();
        params.extend(key_values);
        Ok(Statement { sql: format!("UPDATE {} SET {} WHERE {condition}", self.table_name(table), sets.join(", ")), params, expected: None })
    }

    /// A statement that removes the one row identified by `key`.
    fn delete_row(&self, table: &TableInfo, key: &[(String, Value)]) -> anyhow::Result<Statement> {
        let (condition, params) = self.row_condition(table, key)?;
        Ok(Statement { sql: format!("DELETE FROM {} WHERE {condition}", self.table_name(table)), params, expected: None })
    }

    /// The part of a statement that picks out one row by its key.
    fn row_condition(&self, table: &TableInfo, key: &[(String, Value)]) -> anyhow::Result<(String, Vec<Value>)> {
        if key.is_empty() {
            bail!("`{}` has no primary key, so there is no safe way to say which row is meant", table.name);
        }
        let mut conditions = Vec::with_capacity(key.len());
        for (name, value) in key {
            if *value == Value::Null {
                bail!("the row's key column `{name}` has no value, so the row cannot be identified");
            }
            conditions.push(format!("{} = ?", self.quote(name)));
        }
        Ok((conditions.join(" AND "), key.iter().map(|(_, value)| value.clone()).collect()))
    }

    /// A table's full name, quoted.
    fn table_name(&self, table: &TableInfo) -> String {
        match &table.schema {
            Some(schema) => format!("{}.{}", self.quote(schema), self.quote(&table.name)),
            None => self.quote(&table.name),
        }
    }
}

/// A value as standard SQL writes it: text in single quotes with any
/// single quote doubled. `yes` and `no` are how this database writes true
/// and false.
pub fn standard_literal(value: &Value, yes: &str, no: &str) -> anyhow::Result<String> {
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(value) => if *value { yes } else { no }.to_owned(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) if value.is_finite() => value.to_string(),
        Value::Float(_) => bail!("a number that is not finite cannot be stored"),
        Value::Text(text) => {
            // No database stores this character in text, and one that
            // stops reading at it would see a different statement.
            if text.contains('\0') {
                bail!("text containing a zero byte cannot be stored");
            }
            format!("'{}'", text.replace('\'', "''"))
        }
        Value::Bytes(_) => bail!("binary data cannot be written into a statement"),
    })
}

/// Knows how to open connections to one kind of database.
pub trait Driver: Send + Sync + 'static {
    /// What the driver is called, for messages.
    fn name(&self) -> &'static str;

    /// The address prefixes it answers to, such as `postgres` and `postgresql`.
    fn schemes(&self) -> &'static [&'static str];

    fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>>;
}

/// The drivers an app can connect with.
#[derive(Clone, Default)]
pub struct Drivers {
    drivers: Vec<Arc<dyn Driver>>,
}

impl Drivers {
    /// No drivers at all. Add your own with [`register`](Self::register).
    pub fn none() -> Self {
        Self::default()
    }

    /// SQLite, PostgreSQL, MySQL and SQL Server.
    pub fn built_in() -> Self {
        #[allow(unused_mut)]
        let mut drivers = Self::none();
        #[cfg(feature = "sqlite")]
        {
            drivers = drivers.register(sqlite::Sqlite);
        }
        #[cfg(feature = "postgres")]
        {
            drivers = drivers.register(postgres::Postgres);
        }
        #[cfg(feature = "mysql")]
        {
            drivers = drivers.register(mysql::MySql);
        }
        #[cfg(feature = "sqlserver")]
        {
            drivers = drivers.register(sqlserver::SqlServer);
        }
        drivers
    }

    /// Adds a driver. One added later is tried first, so an app can
    /// replace a built-in driver with its own.
    pub fn register(mut self, driver: impl Driver) -> Self {
        self.drivers.insert(0, Arc::new(driver));
        self
    }

    /// The name and address prefixes of each driver.
    pub fn list(&self) -> Vec<(&'static str, &'static [&'static str])> {
        self.drivers.iter().map(|driver| (driver.name(), driver.schemes())).collect()
    }

    /// Opens a connection to the database at `address`, using the driver
    /// that answers to its prefix.
    pub fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
        let scheme = address.split(':').next().unwrap_or_default().to_ascii_lowercase();
        let driver = self.drivers.iter().find(|driver| driver.schemes().contains(&scheme.as_str())).cloned();
        let known: Vec<&str> = self.drivers.iter().flat_map(|driver| driver.schemes().iter().copied()).collect();
        let shown = redact(address);
        Box::pin(async move {
            let Some(driver) = driver else {
                // A known kind left out of this build says which feature brings it.
                let feature = match scheme.as_str() {
                    "sqlite" => Some("sqlite"),
                    "postgres" | "postgresql" => Some("postgres"),
                    "mysql" | "mariadb" => Some("mysql"),
                    "sqlserver" | "mssql" => Some("sqlserver"),
                    _ => None,
                };
                if let Some(feature) = feature {
                    bail!("this app was built without the {feature} driver; turn on Orba's `{feature}` feature to reach `{scheme}:` databases");
                }
                bail!("no database driver answers to `{scheme}:`; the address should start with one of: {}", known.join(", "));
            };
            driver.connect(&shown.original).await.with_context(|| format!("could not connect to {}", shown.safe))
        })
    }
}

#[cfg(feature = "sqlite")]
pub use sqlite::SqliteConnection;

/// The first value of a row, if it is text.
pub(crate) fn first_text(row: Vec<Value>) -> Option<String> {
    match row.into_iter().next() {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// A value of a row read as text, whatever it is.
pub(crate) fn as_text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Int(whole) => whole.to_string(),
        Value::Float(float) => float.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null | Value::Bytes(_) => String::new(),
    }
}

/// Reads a row of `information_schema.tables`: schema, name, kind.
#[cfg_attr(not(any(feature = "postgres", feature = "mysql", feature = "sqlserver")), allow(dead_code))]
pub(crate) fn table_from_row(row: Vec<Value>) -> Option<TableInfo> {
    match (&row[0], &row[1], &row[2]) {
        (Value::Text(schema), Value::Text(name), Value::Text(kind)) => {
            Some(TableInfo { schema: Some(schema.clone()), name: name.clone(), is_view: kind.to_ascii_uppercase().contains("VIEW") })
        }
        _ => None,
    }
}

struct Redacted {
    original: String,
    safe: String,
}

/// An address with its password taken out, for messages and logs.
fn redact(address: &str) -> Redacted {
    let safe = match url::Url::parse(address) {
        Ok(mut url) if url.password().is_some() => {
            let _ = url.set_password(Some("***"));
            url.to_string()
        }
        _ => address.to_owned(),
    };
    Redacted { original: address.to_owned(), safe }
}

/// The parts of a network database's address.
#[cfg_attr(not(any(feature = "postgres", feature = "mysql", feature = "sqlserver")), allow(dead_code))]
pub(crate) struct Address {
    pub(crate) host: String,
    pub(crate) port: Option<u16>,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) database: String,
    options: Vec<(String, String)>,
}

#[cfg_attr(not(any(feature = "postgres", feature = "mysql", feature = "sqlserver")), allow(dead_code))]
impl Address {
    pub(crate) fn parse(address: &str) -> anyhow::Result<Self> {
        // Never echo the address in an error: it holds the password.
        let url = url::Url::parse(address).ok().context("the address is not a valid URL")?;
        let decode = |text: &str| url::form_urlencoded::parse(text.replace('+', "%2B").as_bytes()).map(|(key, _)| key.into_owned()).collect::<String>();
        Ok(Self {
            host: url.host_str().context("the address names no host")?.to_owned(),
            port: url.port(),
            user: decode(url.username()),
            password: decode(url.password().unwrap_or_default()),
            database: decode(url.path().trim_start_matches('/')),
            options: url.query_pairs().map(|(key, value)| (key.to_ascii_lowercase(), value.into_owned())).collect(),
        })
    }

    pub(crate) fn option(&self, name: &str) -> Option<&str> {
        self.options.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        matches!(self.option(name), Some("true" | "1" | "yes" | "require" | "required"))
    }
}

/// Reads a number the database sent as text, keeping it as text if a float
/// could not hold it exactly.
pub fn number(text: &str) -> Value {
    if let Ok(whole) = text.parse::<i64>() {
        return Value::Int(whole);
    }
    match text.parse::<f64>() {
        // More digits than a float carries would be silently changed.
        Ok(float) if float.is_finite() && text.trim_start_matches('-').replace('.', "").len() <= 15 => Value::Float(float),
        _ => Value::Text(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_taken_apart_and_passwords_kept_out_of_messages() {
        let address = Address::parse("postgres://app%40corp:p%40ss%3Aw+rd@db.example.com:6543/shop%20db?sslmode=require&Trust_Cert=true").unwrap();
        assert_eq!((address.host.as_str(), address.port), ("db.example.com", Some(6543)));
        assert_eq!((address.user.as_str(), address.password.as_str(), address.database.as_str()), ("app@corp", "p@ss:w+rd", "shop db"));
        assert!(address.flag("sslmode") && address.flag("trust_cert") && !address.flag("missing"));

        assert_eq!(redact("mysql://root:hunter2@localhost/app").safe, "mysql://root:***@localhost/app");
        assert_eq!(redact("sqlite::memory:").safe, "sqlite::memory:");
        let error = Address::parse("not a url").err().unwrap().to_string();
        assert!(!error.contains("not a url"));
    }

    #[test]
    fn numbers_stay_exact() {
        assert_eq!(number("42"), Value::Int(42));
        assert_eq!(number("-7"), Value::Int(-7));
        assert_eq!(number("19.99"), Value::Float(19.99));
        // Beyond what a float holds exactly: shown as written.
        assert_eq!(number("123456789012345678901234567890"), Value::Text("123456789012345678901234567890".into()));
        assert_eq!(number("0.1234567890123456789"), Value::Text("0.1234567890123456789".into()));
        assert_eq!(number("NaN"), Value::Text("NaN".into()));
    }

    #[test]
    fn placeholders_are_rewritten_only_where_they_are_placeholders() {
        let dollar = |index: usize| format!("${index}");
        assert_eq!(placeholders("SELECT * FROM t WHERE a = ? AND b = ?", 2, dollar).unwrap(), "SELECT * FROM t WHERE a = $1 AND b = $2");
        // Inside text, a quoted name or a comment, a question mark is just that.
        let sql = "SELECT 'why? it''s ?', \"odd?\", `m?`, [s?] -- really?\n, ? /* or ? */ FROM t WHERE x = ?";
        assert_eq!(placeholders(sql, 2, dollar).unwrap(), "SELECT 'why? it''s ?', \"odd?\", `m?`, [s?] -- really?\n, $1 /* or ? */ FROM t WHERE x = $2");
        assert_eq!(placeholders("a = ?", 1, |index| format!("@P{index}")).unwrap(), "a = @P1");
        // Too few or too many values is a mistake caught before anything is sent.
        let error = placeholders("a = ? AND b = ?", 1, dollar).unwrap_err().to_string();
        assert!(error.contains("2 placeholders but 1 values"), "{error}");
        assert!(placeholders("a = 1", 1, dollar).is_err());
    }

    #[test]
    fn a_column_s_kind_follows_from_what_its_database_calls_it() {
        use ColumnKind::*;
        for (name, kind) in [
            ("integer", Integer), ("bigint", Integer), ("tinyint", Integer), ("bigserial", Integer),
            ("numeric", Decimal), ("decimal(10,2)", Decimal), ("double precision", Decimal), ("money", Decimal), ("REAL", Decimal),
            ("boolean", Bool), ("bit", Bool),
            ("date", Date), ("time without time zone", Time), ("timestamp with time zone", DateTime), ("datetime2", DateTime), ("smalldatetime", DateTime),
            ("bytea", Binary), ("varbinary", Binary), ("longblob", Binary),
            ("text", Text), ("character varying", Text), ("nvarchar", Text), ("uuid", Text), ("uniqueidentifier", Text), ("jsonb", Text),
            // Names that contain another type's name without being one.
            ("interval", Text), ("point", Text), ("int4range", Text), ("daterange", Text), ("", Text),
        ] {
            assert_eq!(kind_of(name), kind, "{name}");
        }
    }

    #[test]
    fn statements_for_rows_keep_values_out_of_the_sql() {
        let db = EchoConnection(String::new());
        let table = TableInfo { schema: Some("main".into()), name: "t".into(), is_view: false };
        let nasty = Value::Text("'; DROP TABLE t; --".into());
        let key = [("id".to_owned(), Value::Int(7))];

        let insert = db.insert_row(&table, &[("name".into(), nasty.clone()), ("n".into(), Value::Null)]).unwrap();
        assert_eq!(insert.sql, "INSERT INTO <main>.<t> (<name>, <n>) VALUES (?, ?)");
        assert_eq!(insert.params, [nasty.clone(), Value::Null]);

        let update = db.update_row(&table, &[("name".into(), nasty.clone()), ("n".into(), Value::Int(2))], &key).unwrap();
        assert_eq!(update.sql, "UPDATE <main>.<t> SET <name> = ?, <n> = ? WHERE <id> = ?");
        assert_eq!(update.params, [nasty, Value::Int(2), Value::Int(7)]);

        let delete = db.delete_row(&table, &key).unwrap();
        assert_eq!((delete.sql.as_str(), delete.params.as_slice()), ("DELETE FROM <main>.<t> WHERE <id> = ?", &[Value::Int(7)][..]));

        // With no way to say which row, nothing is built.
        assert!(db.delete_row(&table, &[]).unwrap_err().to_string().contains("no primary key"));
        assert!(db.update_row(&table, &[("n".into(), Value::Int(1))], &[("id".into(), Value::Null)]).is_err());
        assert!(db.update_row(&table, &[], &key).is_err());
        assert!(db.insert_row(&table, &[]).is_err());
    }

    #[test]
    fn an_unknown_kind_of_database_is_named_with_the_ones_that_are_known() {
        let error = futures::executor::block_on(Drivers::built_in().connect("oracle://scott:tiger@host/db")).err().unwrap().to_string();
        assert!(error.contains("no database driver answers to `oracle:`"), "{error}");
        assert!(error.contains("postgres") && error.contains("sqlserver") && !error.contains("tiger"), "{error}");
    }

    /// A made-up database, to show that an app can add its own.
    struct Echo;

    struct EchoConnection(String);

    impl Driver for Echo {
        fn name(&self) -> &'static str {
            "Echo"
        }

        fn schemes(&self) -> &'static [&'static str] {
            &["echo", "sqlite"]
        }

        fn connect(&self, address: &str) -> BoxFuture<'static, anyhow::Result<Arc<dyn Connection>>> {
            let address = address.to_owned();
            Box::pin(async move { Ok(Arc::new(EchoConnection(address)) as Arc<dyn Connection>) })
        }
    }

    impl Connection for EchoConnection {
        fn dialect(&self) -> &'static str {
            "echo"
        }

        fn execute(&self, statement: Statement) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
            let row = vec![Value::Text(self.0.clone()), Value::Text(statement.sql)];
            Box::pin(async move { Ok(QueryResult { columns: vec!["address".into(), "sql".into()], rows: vec![row], affected: None }) })
        }

        fn transaction(&self, statements: Vec<Statement>) -> BoxFuture<'static, anyhow::Result<Vec<QueryResult>>> {
            let all: Vec<_> = statements.into_iter().map(|statement| self.execute(statement)).collect();
            Box::pin(futures::future::try_join_all(all))
        }

        fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>> {
            Box::pin(async { Ok(vec![TableInfo { schema: Some("main".into()), name: "only".into(), is_view: false }]) })
        }

        fn quote(&self, name: &str) -> String {
            format!("<{name}>")
        }
    }

    #[test]
    fn an_app_can_add_a_database_of_its_own_or_replace_a_built_in_one() {
        let drivers = Drivers::built_in().register(Echo);
        assert_eq!(drivers.list()[0].0, "Echo");
        assert_eq!(drivers.list().len(), 5);

        let db = futures::executor::block_on(drivers.connect("echo://anywhere")).unwrap();
        assert_eq!(db.dialect(), "echo");
        let result = futures::executor::block_on(db.query("PING")).unwrap();
        assert_eq!(result.rows[0], vec![Value::Text("echo://anywhere".into()), Value::Text("PING".into())]);
        // The defaults for paging and naming use the driver's own quoting.
        let table = futures::executor::block_on(db.tables()).unwrap().remove(0);
        assert_eq!(db.select_page(&table, 50, 100), "SELECT * FROM <main>.<only> LIMIT 50 OFFSET 100");

        // Registered later, it is asked first, so it takes over `sqlite:` too.
        let replaced = futures::executor::block_on(drivers.connect("sqlite::memory:")).unwrap();
        assert_eq!(replaced.dialect(), "echo");
        // Without it, nothing answers to its prefix.
        assert!(futures::executor::block_on(Drivers::built_in().connect("echo://anywhere")).is_err());
    }
}
