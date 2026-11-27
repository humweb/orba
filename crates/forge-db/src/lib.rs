//! Forge DB: one way to talk to many databases.
//!
//! A [`Connection`] runs SQL and lists tables, whatever is on the other
//! end. Forge comes with drivers for SQLite, PostgreSQL, MySQL (and
//! MariaDB) and SQL Server, chosen by the address:
//!
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use forge_db::Drivers;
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
//! An address holds a password. Keep it in a
//! [`SecretStore`](forge_data::SecretStore), not in settings or source.
//!
//! Any other database is added by implementing [`Driver`] and
//! [`Connection`] and calling [`Drivers::register`].

mod mysql;
mod postgres;
mod sqlite;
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
/// thread: the work happens on Forge's shared runtime.
pub trait Connection: Send + Sync + 'static {
    /// The kind of database, such as `postgres`.
    fn dialect(&self) -> &'static str;

    /// Runs one SQL statement as written. Only pass SQL written by this
    /// app or by the person using it: nothing here guards against input
    /// from anyone else being pasted into a statement.
    fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>>;

    /// The tables and views a person would want to browse, leaving out the
    /// database's own.
    fn tables(&self) -> BoxFuture<'static, anyhow::Result<Vec<TableInfo>>>;

    /// A name written so the database reads it as a name, whatever
    /// characters it contains.
    fn quote(&self, name: &str) -> String;

    /// A statement that reads `limit` rows of a table starting `offset`
    /// rows in. Databases differ in how this is said.
    fn select_page(&self, table: &TableInfo, limit: u64, offset: u64) -> String {
        format!("SELECT * FROM {} LIMIT {limit} OFFSET {offset}", self.table_name(table))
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
        let text = |value: &str| self.literal(&Value::Text(value.to_owned())).unwrap_or_else(|_| "''".to_owned());
        let schema = match &table.schema {
            Some(schema) => format!("AND tc.table_schema = {}", text(schema)),
            None => String::new(),
        };
        let query = self.query(&format!(
            "SELECT kcu.column_name FROM information_schema.table_constraints tc
             JOIN information_schema.key_column_usage kcu
               ON kcu.constraint_name = tc.constraint_name AND kcu.table_schema = tc.table_schema AND kcu.table_name = tc.table_name
             WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_name = {} {schema}
             ORDER BY kcu.ordinal_position",
            text(&table.name)
        ));
        Box::pin(async move {
            Ok(query
                .await?
                .rows
                .into_iter()
                .filter_map(|row| match row.into_iter().next() {
                    Some(Value::Text(column)) => Some(column),
                    _ => None,
                })
                .collect())
        })
    }

    /// A statement that changes one column of the one row identified by
    /// `key`, which is that row's primary key: each column and its value.
    /// Refuses when there is no key, since the change could then land on
    /// any number of rows.
    fn update_statement(&self, table: &TableInfo, column: &str, value: &Value, key: &[(String, Value)]) -> anyhow::Result<String> {
        if key.is_empty() {
            bail!("`{}` has no primary key, so there is no safe way to say which row to change", table.name);
        }
        let mut conditions = Vec::with_capacity(key.len());
        for (name, value) in key {
            if *value == Value::Null {
                bail!("the row's key column `{name}` has no value, so the row cannot be identified");
            }
            conditions.push(format!("{} = {}", self.quote(name), self.literal(value)?));
        }
        Ok(format!("UPDATE {} SET {} = {} WHERE {}", self.table_name(table), self.quote(column), self.literal(value)?, conditions.join(" AND ")))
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
        Self::none().register(sqlite::Sqlite).register(postgres::Postgres).register(mysql::MySql).register(sqlserver::SqlServer)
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
                bail!("no database driver answers to `{scheme}:`; the address should start with one of: {}", known.join(", "));
            };
            driver.connect(&shown.original).await.with_context(|| format!("could not connect to {}", shown.safe))
        })
    }
}

pub use sqlite::SqliteConnection;

/// Reads a row of `information_schema.tables`: schema, name, kind.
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
pub(crate) struct Address {
    pub(crate) host: String,
    pub(crate) port: Option<u16>,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) database: String,
    options: Vec<(String, String)>,
}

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
pub(crate) fn number(text: &str) -> Value {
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

        fn query(&self, sql: &str) -> BoxFuture<'static, anyhow::Result<QueryResult>> {
            let row = vec![Value::Text(self.0.clone()), Value::Text(sql.to_owned())];
            Box::pin(async move { Ok(QueryResult { columns: vec!["address".into(), "sql".into()], rows: vec![row], affected: None }) })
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
