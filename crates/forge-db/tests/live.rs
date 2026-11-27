//! The same checks against each real database. They need servers to talk
//! to, so they only run when asked for:
//!
//! ```sh
//! docker run -d --name forge-test-pg -e POSTGRES_PASSWORD=forge -p 55432:5432 postgres:17-alpine
//! docker run -d --name forge-test-mysql -e MYSQL_ROOT_PASSWORD=forge -e MYSQL_DATABASE=forge -p 53306:3306 mysql:8
//! docker run -d --name forge-test-mssql -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Forge!Passw0rd' -p 51433:1433 mcr.microsoft.com/mssql/server:2022-latest
//! cargo test -p forge-db --test live -- --ignored
//! ```

use std::sync::Arc;

use forge_db::{Connection, Drivers, QueryResult, TableInfo, Value};
use futures::executor::block_on;

const POSTGRES: &str = "postgres://postgres:forge@127.0.0.1:55432/postgres";
const MYSQL: &str = "mysql://root:forge@127.0.0.1:53306/forge";
const SQLSERVER: &str = "sqlserver://sa:Forge!Passw0rd@127.0.0.1:51433/master?trust_cert=true";

fn connect(address: &str) -> Arc<dyn Connection> {
    block_on(Drivers::built_in().connect(address)).unwrap_or_else(|error| panic!("{error:#}"))
}

fn run(db: &Arc<dyn Connection>, sql: &str) -> QueryResult {
    block_on(db.query(sql)).unwrap_or_else(|error| panic!("{sql}\n{error:#}"))
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// What every database must do the same way. `create` makes the table
/// `forge_things`, which differs only in how each spells its types.
fn check(address: &str, create: &str, table_schema: Option<&str>) {
    let db = connect(address);
    let things = TableInfo { schema: table_schema.map(str::to_owned), name: "forge_things".into(), is_view: false };
    let name = db.table_name(&things);
    let _ = block_on(db.query(&format!("DROP TABLE {name}")));
    run(&db, create);

    let inserted = run(
        &db,
        &format!(
            "INSERT INTO {name} (id, label, price, big, ratio, active, born, note) VALUES
             (1, {n}'Caf\u{e9} \u{1F980}', 19.99, 9007199254740993, 0.5, {t}, '2024-02-29', NULL),
             (2, 'it''s', -3.50, 2, 1.25, {f}, '1999-12-31', 'has a note'),
             (3, 'third', 0.00, 3, 2.5, {t}, '2026-11-27', NULL)",
            t = if db.dialect() == "postgres" { "TRUE" } else { "1" },
            f = if db.dialect() == "postgres" { "FALSE" } else { "0" },
            // SQL Server keeps text outside its code page only in an `N'...'` literal.
            n = if db.dialect() == "sqlserver" { "N" } else { "" },
        ),
    );
    assert!(inserted.columns.is_empty() && inserted.rows.is_empty(), "{inserted:?}");
    if let Some(affected) = inserted.affected {
        assert_eq!(affected, 3);
    }

    let all = run(&db, &format!("SELECT id, label, price, big, ratio, active, born, note FROM {name} ORDER BY id"));
    assert_eq!(all.columns, ["id", "label", "price", "big", "ratio", "active", "born", "note"]);
    assert_eq!(all.rows.len(), 3);
    let first = &all.rows[0];
    assert_eq!(first[0], Value::Int(1));
    // Accents and emoji come back as they went in.
    assert_eq!(first[1], text("Caf\u{e9} \u{1F980}"));
    // Money is exact, not a float that prints as 19.990000000000002.
    assert_eq!(first[2], Value::Float(19.99));
    // A whole number too big for a float keeps every digit.
    assert_eq!(first[3], Value::Int(9_007_199_254_740_993));
    assert_eq!(first[4], Value::Float(0.5));
    assert!(matches!(first[5], Value::Bool(true) | Value::Int(1)), "{:?}", first[5]);
    assert_eq!(first[6], text("2024-02-29"));
    assert_eq!(first[7], Value::Null);
    assert_eq!(all.rows[1][1], text("it's"));
    assert_eq!(all.rows[1][2], Value::Float(-3.5));
    assert_eq!(all.rows[1][7], text("has a note"));

    // Computed columns, and a result with no rows, still name their columns.
    let computed = run(&db, &format!("SELECT COUNT(*) AS n, MAX(price) AS highest FROM {name}"));
    assert_eq!(computed.columns, ["n", "highest"]);
    assert_eq!(computed.rows, [vec![Value::Int(3), Value::Float(19.99)]]);
    let none = run(&db, &format!("SELECT id, label FROM {name} WHERE id > 100"));
    assert_eq!(none.columns, ["id", "label"]);
    assert!(none.rows.is_empty());

    // Paging is said differently by each database but means the same.
    let page = run(&db, &db.select_page(&things, 2, 1));
    assert_eq!(page.rows.len(), 2);
    assert_eq!(run(&db, &db.select_page(&things, 10, 3)).rows.len(), 0);

    // The table is listed, the database's own are not.
    let tables = block_on(db.tables()).unwrap();
    assert!(tables.iter().any(|table| table.name == "forge_things" && !table.is_view), "{tables:?}");
    assert!(!tables.iter().any(|table| table.name == "pg_class" || table.name == "user" && table.schema.as_deref() == Some("mysql")), "{tables:?}");

    // A name with awkward characters is still just a name.
    let odd = db.quote("odd \"name` ]x");
    run(&db, &format!("CREATE TABLE {odd} (id INT)"));
    run(&db, &format!("DROP TABLE {odd}"));

    // A mistake in the SQL is an error that says what is wrong.
    let error = block_on(db.query("SELEC nonsense FROM nowhere")).unwrap_err().to_string().to_lowercase();
    assert!(error.contains("syntax") || error.contains("selec") || error.contains("incorrect"), "{error}");
    // It says so once, not twice over.
    let whole = format!("{:#}", block_on(db.query("SELEC nonsense FROM nowhere")).unwrap_err());
    let opening: String = whole.chars().take(12).collect();
    assert_eq!(whole.matches(opening.as_str()).count(), 1, "{whole}");
    // And the connection is still good afterwards.
    assert_eq!(run(&db, &format!("SELECT COUNT(*) AS n FROM {name}")).rows[0][0], Value::Int(3));

    // The table says which column identifies a row.
    assert_eq!(block_on(db.primary_key(&things)).unwrap(), ["id"]);

    // Changing one cell of one row, with text chosen to break out of a
    // statement if it were pasted in carelessly.
    let nasty = "it's \"quoted\" \\ back\\slash'; DROP TABLE forge_things; -- \u{e9}\u{1F980}\nsecond line %s ${x}";
    let key = [("id".to_owned(), Value::Int(2))];
    let change = db.update_statement(&things, "note", &text(nasty), &key).unwrap();
    run(&db, &change);
    let after = run(&db, &format!("SELECT id, note FROM {name} ORDER BY id"));
    assert_eq!(after.rows.len(), 3, "the table must still be there, with every row");
    assert_eq!(after.rows[1][1], text(nasty));
    // Only that row changed.
    assert_eq!(after.rows[0][1], Value::Null);
    assert_eq!(after.rows[2][1], Value::Null);
    // Numbers, true and false, and no value go in as themselves.
    run(&db, &db.update_statement(&things, "price", &Value::Float(7.25), &key).unwrap());
    run(&db, &db.update_statement(&things, "big", &Value::Int(-9_007_199_254_740_993), &key).unwrap());
    run(&db, &db.update_statement(&things, "active", &Value::Bool(true), &key).unwrap());
    run(&db, &db.update_statement(&things, "note", &Value::Null, &key).unwrap());
    // A date typed as text is read as a date.
    run(&db, &db.update_statement(&things, "born", &text("2001-09-09"), &key).unwrap());
    let row = &run(&db, &format!("SELECT price, big, active, note, born FROM {name} WHERE id = 2")).rows[0];
    assert_eq!(row[0], Value::Float(7.25));
    assert_eq!(row[1], Value::Int(-9_007_199_254_740_993));
    assert!(matches!(row[2], Value::Bool(true) | Value::Int(1)));
    assert_eq!(row[3], Value::Null);
    assert_eq!(row[4], text("2001-09-09"));

    // What cannot be said safely is refused before anything is sent.
    assert!(db.update_statement(&things, "note", &text("x"), &[]).unwrap_err().to_string().contains("no primary key"));
    assert!(db.update_statement(&things, "note", &text("a\0b"), &key).is_err());
    assert!(db.update_statement(&things, "note", &Value::Bytes(3), &key).is_err());
    assert!(db.update_statement(&things, "note", &text("x"), &[("id".to_owned(), Value::Null)]).is_err());

    // A key of two columns, and a table with none.
    let pairs = TableInfo { name: "forge_pairs".into(), ..things.clone() };
    let pairs_name = db.table_name(&pairs);
    let _ = block_on(db.query(&format!("DROP TABLE {pairs_name}")));
    run(&db, &format!("CREATE TABLE {pairs_name} (b INT NOT NULL, a INT NOT NULL, v INT, PRIMARY KEY (b, a))"));
    assert_eq!(block_on(db.primary_key(&pairs)).unwrap(), ["b", "a"]);
    run(&db, &format!("INSERT INTO {pairs_name} (b, a, v) VALUES (1, 1, 0), (1, 2, 0), (2, 1, 0)"));
    run(&db, &db.update_statement(&pairs, "v", &Value::Int(9), &[("b".to_owned(), Value::Int(1)), ("a".to_owned(), Value::Int(2))]).unwrap());
    let changed = run(&db, &format!("SELECT COUNT(*) AS n FROM {pairs_name} WHERE v = 9"));
    assert_eq!(changed.rows[0][0], Value::Int(1));
    run(&db, &format!("DROP TABLE {pairs_name}"));
    let loose = TableInfo { name: "forge_loose".into(), ..things.clone() };
    let loose_name = db.table_name(&loose);
    let _ = block_on(db.query(&format!("DROP TABLE {loose_name}")));
    run(&db, &format!("CREATE TABLE {loose_name} (v INT)"));
    assert!(block_on(db.primary_key(&loose)).unwrap().is_empty());
    run(&db, &format!("DROP TABLE {loose_name}"));

    let updated = run(&db, &format!("UPDATE {name} SET note = 'x' WHERE id < 3"));
    if let Some(affected) = updated.affected {
        assert_eq!(affected, 2);
    }
    run(&db, &format!("DROP TABLE {name}"));
}

/// A wrong password is refused, and the message does not repeat it.
fn check_refusal(address: &str, password: &str) {
    let wrong = address.replace(&format!(":{password}@"), ":definitely-wrong-pw@");
    assert_ne!(wrong, address);
    let error = block_on(Drivers::built_in().connect(&wrong)).err().expect("a wrong password must be refused");
    let message = format!("{error:#}");
    assert!(!message.contains("definitely-wrong-pw"), "{message}");
    assert!(message.contains("***"), "{message}");
}

#[test]
#[ignore = "needs a PostgreSQL server"]
fn postgres() {
    check(
        POSTGRES,
        "CREATE TABLE forge_things (id INT PRIMARY KEY, label TEXT, price NUMERIC(10,2), big BIGINT, ratio DOUBLE PRECISION, active BOOLEAN, born DATE, note TEXT)",
        Some("public"),
    );
    check_refusal(POSTGRES, "forge");
    // Types only this database has come back readable.
    let db = connect(POSTGRES);
    let result = run(&db, "SELECT '{\"a\": 1}'::jsonb AS doc, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid AS id, ARRAY[1,2,3] AS list, '\\xdeadbeef'::bytea AS raw, TIMESTAMP '2026-11-27 10:30:00' AS at");
    assert_eq!(result.rows[0], vec![text("{\"a\": 1}"), text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"), text("{1,2,3}"), Value::Bytes(4), text("2026-11-27 10:30:00")]);
}

#[test]
#[ignore = "needs a MySQL server"]
fn mysql() {
    check(
        MYSQL,
        "CREATE TABLE forge_things (id INT PRIMARY KEY, label TEXT CHARACTER SET utf8mb4, price DECIMAL(10,2), big BIGINT, ratio DOUBLE, active BOOLEAN, born DATE, note TEXT)",
        Some("forge"),
    );
    check_refusal(MYSQL, "forge");
    let db = connect(MYSQL);
    let result = run(&db, "SELECT CAST('2026-11-27 10:30:00' AS DATETIME) AS at, CAST(18446744073709551615 AS UNSIGNED) AS huge, JSON_OBJECT('a', 1) AS doc");
    assert_eq!(result.rows[0][0], text("2026-11-27 10:30:00"));
    // Larger than a signed 64-bit number: kept as written.
    assert_eq!(result.rows[0][1], text("18446744073709551615"));
    assert_eq!(result.rows[0][2], text("{\"a\": 1}"));
}

#[test]
#[ignore = "needs a SQL Server"]
fn sqlserver() {
    check(
        SQLSERVER,
        "CREATE TABLE forge_things (id INT PRIMARY KEY, label NVARCHAR(200), price DECIMAL(10,2), big BIGINT, ratio FLOAT, active BIT, born DATE, note NVARCHAR(200))",
        Some("dbo"),
    );
    check_refusal(SQLSERVER, "Forge!Passw0rd");
    let db = connect(SQLSERVER);
    let result = run(&db, "SELECT CAST('2026-11-27T10:30:00' AS DATETIME2) AS at, NEWID() AS id, CAST(0x0102 AS VARBINARY(8)) AS raw, CAST(N'x' AS NVARCHAR(MAX)) AS long_text");
    assert_eq!(result.rows[0][0], text("2026-11-27 10:30:00"));
    assert!(matches!(&result.rows[0][1], Value::Text(id) if id.len() == 36));
    assert_eq!(result.rows[0][2], Value::Bytes(2));
    assert_eq!(result.rows[0][3], text("x"));
}

#[test]
fn sqlite_needs_no_server_and_passes_the_same_checks() {
    let dir = std::env::temp_dir().join(format!("forge-db-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&dir);
    check(
        &format!("sqlite://{}", dir.display()),
        "CREATE TABLE forge_things (id INTEGER PRIMARY KEY, label TEXT, price REAL, big INTEGER, ratio REAL, active INTEGER, born TEXT, note TEXT)",
        None,
    );
    let _ = std::fs::remove_file(&dir);
    // In memory too.
    let db = connect("sqlite::memory:");
    assert_eq!(run(&db, "SELECT 1 + 1 AS two, x'0102' AS raw").rows[0], vec![Value::Int(2), Value::Bytes(2)]);
}
