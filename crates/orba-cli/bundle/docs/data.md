# Data

## The app's own database

`Orba::local_data("my-app")` keeps settings and chat history in the user's app-data folder: as JSON files (`settings.json`, `chats/`), or, with Orba's `sqlite` feature, in one SQLite file (`app.db`). A mode of the app that runs without a window (a command-line tool, a server over stdin) reads the same values with `orba::LocalStores::open("my-app")?` and `MY_SETTING.read(&stores.settings)`; `stores.secrets` is the keychain.

The app's own tables need the `sqlite` feature:

```rust
use orba::data::{Database, Migration, app_data_dir};

fn open() -> anyhow::Result<Database> {
    let db = Database::open(app_data_dir("my-app")?.join("orders.db"))?;
    // Each set of migrations has a name and runs in order, once.
    // Never edit one that has shipped: add another.
    db.migrate("orders", &[
        Migration { version: 1, sql: "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer TEXT NOT NULL, total REAL)" },
        Migration { version: 2, sql: "ALTER TABLE orders ADD COLUMN status TEXT NOT NULL DEFAULT 'new'" },
    ])?;
    Ok(db)
}

fn add(db: &Database, customer: &str, total: f64) -> anyhow::Result<i64> {
    db.with(|connection| {
        // Values are bound with `?`, never pasted into the SQL.
        connection.execute("INSERT INTO orders (customer, total) VALUES (?1, ?2)", orba::data::rusqlite::params![customer, total])?;
        Ok(connection.last_insert_rowid())
    })
}
```

`Database` is cheap to clone and safe to use from any thread.

`db.with` blocks while it runs. A quick read or write of a small local table is fine in an event handler. Anything that could take a noticeable time (a large table, a search, a save of many rows) goes in background work: `cx.background_executor().spawn(async move { db.with(...) }).await` inside `cx.spawn`. Never query in `render`.

Several writes that must all happen go in one transaction:

```rust
use orba::data::Database;

fn move_stock(db: &Database, from: i64, to: i64, quantity: i64) -> anyhow::Result<()> {
    db.with(|connection| {
        let transaction = connection.transaction()?;
        transaction.execute("UPDATE items SET qty = qty - ?1 WHERE id = ?2", [quantity, from])?;
        transaction.execute("UPDATE items SET qty = qty + ?1 WHERE id = ?2", [quantity, to])?;
        // Dropped without this, nothing is changed.
        transaction.commit()?;
        Ok(())
    })
}
```

To put starting rows in a new database, do it in the migration that creates the table (`CREATE TABLE ...; INSERT INTO ...;` in one `sql`), so it happens once. Tests that want an empty table then delete the rows, or use a store opened without that migration.

## Settings and credentials

```rust
use orba::kit::*;
use orba::models::{AppSecrets, AppSettings};

fn remember(cx: &mut App) -> anyhow::Result<()> {
    // Anything that serializes; kept in the app's database.
    let settings = &cx.global::<AppSettings>().0;
    settings.set("orders.page_size", &50u32)?;
    let page_size: u32 = settings.get_or("orders.page_size", 25);
    let _ = page_size;

    // Secrets go to the system keychain, never to the database or a file.
    let secrets = cx.global::<AppSecrets>().0.clone();
    secrets.set("orders-api-token", "s3cret")?;
    let token = secrets.get("orders-api-token")?;
    let _ = token;
    Ok(())
}
```

Both exist once the app has called `Orba::local_data(...)`.

### A secret that belongs to a record

A saved connection has a password; an account has a token. The record is a row in the app's database and its secret is in the keychain, and the two must not drift apart. `RecordSecrets` files each secret under the kind of record and its id, and saves the two as one step:

```rust
use std::sync::Arc;
use orba::data::{MemorySecrets, RecordSecrets, SecretStore};

# fn main() -> anyhow::Result<()> {
// In an app: `cx.global::<orba::models::AppSecrets>().0.clone()`.
let store: Arc<dyn SecretStore> = Arc::new(MemorySecrets::default());
let passwords = RecordSecrets::new(store, "connection");

// `save` writes the row and returns its id. If the keychain then
// refuses the secret, `undo` takes the row back out and the error is
// returned: there is never a connection whose password was lost.
let id = passwords.save(Some("hunter2"), || Ok(7_i64), |_id| Ok(()))?;
assert_eq!(passwords.get(&id)?.as_deref(), Some("hunter2"));

// Saving again without retyping the password leaves it as it is.
passwords.save(None, || Ok(id), |_| Ok(()))?;
// To change an existing record, store the secret first, then the row.
passwords.set(&id, Some("correct horse"))?;
// Deleting the record deletes its secret.
passwords.delete(&id)?;
# Ok(())
# }
```

## Documents that sync

For data that should be usable offline and reconciled with a server later, keep it as documents in a `SyncStore` (the `sqlite` feature; `orba::sync` needs `sync`):

```rust
use orba::data::{Database, SyncStore};

#[derive(serde::Serialize, serde::Deserialize)]
struct Note {
    title: String,
    body: String,
}

fn notes(db: Database) -> anyhow::Result<()> {
    let store = SyncStore::new(db)?;
    store.put("notes", "n1", &Note { title: "Hello".into(), body: "First note".into() })?;
    let all: Vec<(String, Note)> = store.list("notes")?;
    let _ = all;
    store.delete("notes", "n1")?;
    Ok(())
}
```

Reads and writes are local and immediate. `orba::sync::Syncer::new(store, client).sync().await` sends what changed and takes in what others changed; the later edit to a document wins. The Orba repository (not this project) has a complete example in `examples/studio`, with `examples/server` as the other end.

## Other people's databases

`orba::db` reaches SQLite, PostgreSQL, MySQL and SQL Server through one interface. Each is a feature of its own (`sqlite`, `postgres`, `mysql`, `sqlserver`); connecting to one the app was built without is an error that names the feature.

```rust
use orba::db::{Drivers, Statement};

async fn recent(address: &str, customer: &str) -> anyhow::Result<()> {
    // postgres://user:password@host:5432/db, mysql://..., sqlserver://..., sqlite:///path/to/file.db
    let db = Drivers::built_in().connect(address).await?;

    // A `?` wherever a value goes; the values are sent apart from the SQL.
    let found = db.execute(Statement::new("SELECT id, total FROM orders WHERE customer = ?").bind(customer)).await?;
    for row in &found.rows {
        println!("{row:?}");
    }

    // Several statements that must all happen, or none.
    db.transaction(vec![
        Statement::new("UPDATE accounts SET balance = balance - ? WHERE id = ?").bind(50).bind(1),
        Statement::new("UPDATE accounts SET balance = balance + ? WHERE id = ?").bind(50).bind(2),
    ])
    .await?;
    Ok(())
}
```

Never build SQL by pasting a value into it. `db.tables()`, `db.columns(&table)` and `db.primary_key(&table)` describe a database; `db.insert_row`, `update_row` and `delete_row` build statements for one row. These calls are async and use Tokio: from a view, call them inside `cx.spawn` (the futures they return can be awaited there directly).

An address holds a password. Keep it in the keychain (`AppSecrets`), not in settings.
