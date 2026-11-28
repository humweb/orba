---
name: orba-data
description: Store or load data in an Orba app: a local SQLite database with migrations, settings, credentials in the system keychain, documents that sync with a server, and connections to PostgreSQL, MySQL, SQL Server or SQLite with bound parameters and transactions. Use for anything that persists or queries data.
---

# Data in an Orba app

Read `docs/data.md`. Choose the store by what the data is, and turn on the Orba feature it needs in `Cargo.toml`:

| Data | Store |
|---|---|
| The app's own records | `orba::data::Database` (SQLite) with migrations: feature `sqlite` |
| Preferences | `AppSettings` |
| Keys, tokens, passwords, database addresses | `AppSecrets` (the system keychain) |
| Records to use offline and reconcile with a server | `orba::data::SyncStore`: features `sqlite`, `sync` |
| Someone else's database | `orba::db`: a feature per database (`sqlite`, `postgres`, `mysql`, `sqlserver`) |

## The app's own tables

```rust
use orba::data::{Database, Migration, app_data_dir};

pub struct Orders {
    db: Database,
}

impl Orders {
    pub fn open(app_id: &str) -> anyhow::Result<Self> {
        let db = Database::open(app_data_dir(app_id)?.join("orders.db"))?;
        db.migrate("orders", &[Migration { version: 1, sql: "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer TEXT NOT NULL, total REAL NOT NULL)" }])?;
        Ok(Self { db })
    }

    pub fn add(&self, customer: &str, total: f64) -> anyhow::Result<i64> {
        self.db.with(|connection| {
            connection.execute("INSERT INTO orders (customer, total) VALUES (?1, ?2)", orba::data::rusqlite::params![customer, total])?;
            Ok(connection.last_insert_rowid())
        })
    }

    pub fn all(&self) -> anyhow::Result<Vec<(i64, String, f64)>> {
        self.db.with(|connection| {
            let mut statement = connection.prepare("SELECT id, customer, total FROM orders ORDER BY id")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }
}
```

## What to remember

- Use the same `app_id` everywhere, and never change it once the app has users.
- Migrations are numbered from 1 with no gaps. Never edit one that has shipped; add the next.
- Bind every value (`?1` with rusqlite, `?` with `orba::db::Statement::bind`). Never format a value into SQL.
- `db.with` blocks. A quick read or write of a small local table is fine in an event handler; anything that may take noticeable time goes in `cx.background_executor().spawn(...)`, then update the view. Never in `render`.
- Writes to the app's own database that must all happen: `let transaction = connection.transaction()?; ...; transaction.commit()?;` inside `db.with`.
- `orba::db` (other people's databases) is a different API: its calls are async and need Tokio, so await them inside `cx.spawn`; group writes with `db.transaction(vec![...])` and add `.expecting(1)` to a statement that must change exactly one row.
- Starting rows go in the migration that creates the table.
- Open the store once (in `main`, or a plugin's `activate`) and share it: `Database` is cheap to clone. To reach it from views, put it in a global: `cx.set_global(...)` with a type that implements `orba::kit::Global`.
- Tests use `Database::open_in_memory()` and `orba::data::MemorySecrets`.
