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

use forge_db::{ColumnKind, Connection, Drivers, QueryResult, Statement, TableInfo, Value};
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

fn exec(db: &Arc<dyn Connection>, statement: Statement) -> QueryResult {
    let shown = format!("{statement:?}");
    block_on(db.execute(statement)).unwrap_or_else(|error| panic!("{shown}\n{error:#}"))
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// What every database must do the same way. `create` makes the table
/// `forge_things`, which differs only in how each spells its types.
fn check(address: &str, create: &str, table_schema: Option<&str>, kinds: [ColumnKind; 8]) {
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
    assert_eq!(inserted.affected, Some(3));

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
    // In a stated order, the pages are the rows in that order.
    let by = ["price".to_owned(), "id".to_owned()];
    let ids = |limit, offset| run(&db, &db.select_ordered(&things, &by, limit, offset)).rows.iter().map(|row| row[0].clone()).collect::<Vec<_>>();
    assert_eq!(ids(2, 0), [Value::Int(2), Value::Int(3)]);
    assert_eq!(ids(2, 2), [Value::Int(1)]);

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
    let changed = exec(&db, db.update_row(&things, &[("note".to_owned(), text(nasty))], &key).unwrap());
    assert_eq!(changed.affected, Some(1));
    let after = run(&db, &format!("SELECT id, note FROM {name} ORDER BY id"));
    assert_eq!(after.rows.len(), 3, "the table must still be there, with every row");
    assert_eq!(after.rows[1][1], text(nasty));
    // Only that row changed.
    assert_eq!(after.rows[0][1], Value::Null);
    assert_eq!(after.rows[2][1], Value::Null);

    // The same text finds its row when searched for, and finds nothing
    // more: it is compared, never read as SQL.
    let found = exec(&db, Statement::new(format!("SELECT id FROM {name} WHERE note = ?")).bind(nasty));
    assert_eq!(found.rows, [vec![Value::Int(2)]]);
    let none = exec(&db, Statement::new(format!("SELECT id FROM {name} WHERE label = ?")).bind("x' OR '1'='1"));
    assert!(none.rows.is_empty(), "{none:?}");
    assert_eq!(none.columns, ["id"]);
    // A question mark inside quoted text is not a place for a value.
    let marks = exec(&db, Statement::new(format!("SELECT id, 'really?' AS q FROM {name} WHERE id = ? AND label <> '?'")).bind(1));
    assert_eq!(marks.rows, [vec![Value::Int(1), text("really?")]]);

    // Several columns at once: numbers, true and false, no value, and a
    // date typed as text.
    let several = [
        ("price".to_owned(), Value::Float(7.25)),
        ("big".to_owned(), Value::Int(-9_007_199_254_740_993)),
        ("active".to_owned(), Value::Bool(true)),
        ("note".to_owned(), Value::Null),
        ("born".to_owned(), text("2001-09-09")),
    ];
    assert_eq!(exec(&db, db.update_row(&things, &several, &key).unwrap()).affected, Some(1));
    // Values read back by a statement that binds are the same kinds as
    // those read by one that does not.
    let bound = exec(&db, Statement::new(format!("SELECT price, big, active, note, born, id, label, ratio FROM {name} WHERE id = ?")).bind(2));
    let plain = run(&db, &format!("SELECT price, big, active, note, born, id, label, ratio FROM {name} WHERE id = 2"));
    let row = &bound.rows[0];
    assert_eq!(row[0], Value::Float(7.25));
    assert_eq!(row[1], Value::Int(-9_007_199_254_740_993));
    assert!(matches!(row[2], Value::Bool(true) | Value::Int(1)));
    assert_eq!(row[3], Value::Null);
    assert_eq!(row[4], text("2001-09-09"));
    assert_eq!(bound, plain);
    let first_bound = exec(&db, Statement::new(format!("SELECT id, label, price, big, ratio, active, born, note FROM {name} WHERE label = ?")).bind("Caf\u{e9} \u{1F980}"));
    assert_eq!(first_bound.rows, [all.rows[0].clone()]);

    // The wrong number of values is caught, and binary cannot be sent.
    let error = block_on(db.execute(Statement::new(format!("SELECT id FROM {name} WHERE id = ? AND big = ?")).bind(1))).unwrap_err().to_string();
    assert!(error.contains("placeholder") || error.contains("parameter") || error.contains("arguments"), "{error}");
    assert!(block_on(db.execute(Statement::new(format!("UPDATE {name} SET note = ? WHERE id = 1")).bind(Value::Bytes(3)))).is_err());

    // What cannot be said safely is refused before anything is sent.
    assert!(db.update_row(&things, &[("note".to_owned(), text("x"))], &[]).unwrap_err().to_string().contains("no primary key"));
    assert!(db.delete_row(&things, &[]).is_err());
    assert!(db.update_row(&things, &[("note".to_owned(), text("x"))], &[("id".to_owned(), Value::Null)]).is_err());

    // Adding a row and removing it again.
    let added = exec(&db, db.insert_row(&things, &[("id".to_owned(), Value::Int(4)), ("label".to_owned(), text(nasty)), ("active".to_owned(), Value::Bool(false))]).unwrap());
    assert_eq!(added.affected, Some(1));
    let fourth = exec(&db, Statement::new(format!("SELECT label, price, active FROM {name} WHERE id = ?")).bind(4));
    assert_eq!(fourth.rows[0][0], text(nasty));
    assert_eq!(fourth.rows[0][1], Value::Null);
    assert!(matches!(fourth.rows[0][2], Value::Bool(false) | Value::Int(0)));
    assert_eq!(exec(&db, db.delete_row(&things, &[("id".to_owned(), Value::Int(4))]).unwrap()).affected, Some(1));
    assert_eq!(exec(&db, db.delete_row(&things, &[("id".to_owned(), Value::Int(4))]).unwrap()).affected, Some(0));
    assert_eq!(run(&db, &format!("SELECT COUNT(*) AS n FROM {name}")).rows[0][0], Value::Int(3));

    // Statements grouped together all happen...
    let together = block_on(db.transaction(vec![
        db.insert_row(&things, &[("id".to_owned(), Value::Int(10)), ("label".to_owned(), text("ten"))]).unwrap(),
        db.update_row(&things, &[("label".to_owned(), text("renamed"))], &[("id".to_owned(), Value::Int(3))]).unwrap(),
        Statement::new(format!("SELECT COUNT(*) AS n FROM {name}")),
    ]))
    .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(together.len(), 3);
    assert_eq!((together[0].affected, together[1].affected), (Some(1), Some(1)));
    // ...and a later one sees what an earlier one did.
    assert_eq!(together[2].rows[0][0], Value::Int(4));
    // ...or, when one of them fails, none do.
    let failed = block_on(db.transaction(vec![
        db.update_row(&things, &[("label".to_owned(), text("should not stay"))], &[("id".to_owned(), Value::Int(1))]).unwrap(),
        db.delete_row(&things, &[("id".to_owned(), Value::Int(3))]).unwrap(),
        // A second row with a key that is taken.
        db.insert_row(&things, &[("id".to_owned(), Value::Int(10)), ("label".to_owned(), text("clash"))]).unwrap(),
        db.delete_row(&things, &[("id".to_owned(), Value::Int(2))]).unwrap(),
    ]));
    let error = format!("{:#}", failed.unwrap_err()).to_lowercase();
    assert!(error.contains("duplicate") || error.contains("unique"), "{error}");
    let kept = run(&db, &format!("SELECT id, label FROM {name} ORDER BY id"));
    assert_eq!(kept.rows.iter().map(|row| row[0].clone()).collect::<Vec<_>>(), [Value::Int(1), Value::Int(2), Value::Int(3), Value::Int(10)]);
    assert_eq!(kept.rows[0][1], text("Caf\u{e9} \u{1F980}"));
    assert_eq!(kept.rows[2][1], text("renamed"));
    // A statement can insist on how many rows it changes. When a row it
    // meant to change is not there, everything grouped with it is undone.
    let vanished = block_on(db.transaction(vec![
        db.update_row(&things, &[("label".to_owned(), text("should not stay either"))], &[("id".to_owned(), Value::Int(1))]).unwrap().expecting(1),
        db.update_row(&things, &[("label".to_owned(), text("nobody"))], &[("id".to_owned(), Value::Int(999))]).unwrap().expecting(1),
    ]));
    let error = format!("{:#}", vanished.unwrap_err());
    assert!(error.contains("changed 0 rows where 1 was expected"), "{error}");
    assert_eq!(run(&db, &format!("SELECT label FROM {name} WHERE id = 1")).rows[0][0], text("Caf\u{e9} \u{1F980}"));
    // Writing a row the value it already has still counts as finding it.
    let same = block_on(db.transaction(vec![db.update_row(&things, &[("label".to_owned(), text("renamed"))], &[("id".to_owned(), Value::Int(3))]).unwrap().expecting(1)]));
    assert_eq!(same.unwrap_or_else(|error| panic!("{error:#}"))[0].affected, Some(1));

    // The connection is not left inside the failed transaction: a change
    // made now stays made.
    exec(&db, db.delete_row(&things, &[("id".to_owned(), Value::Int(10))]).unwrap());
    let again = connect(address);
    assert_eq!(run(&again, &format!("SELECT COUNT(*) AS n FROM {name}")).rows[0][0], Value::Int(3));

    // The table describes its columns.
    let columns = block_on(db.columns(&things)).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(columns.iter().map(|column| column.name.as_str()).collect::<Vec<_>>(), ["id", "label", "price", "big", "ratio", "active", "born", "note"]);
    assert_eq!(columns.iter().map(|column| column.kind).collect::<Vec<_>>(), kinds, "{columns:?}");
    assert!(!columns[0].nullable && columns[1].nullable, "{columns:?}");
    assert!(columns.iter().all(|column| column.choices.is_empty() && !column.type_name.is_empty()));
    assert!(!columns[1].generated);

    // A key of two columns, and a table with none.
    let pairs = TableInfo { name: "forge_pairs".into(), ..things.clone() };
    let pairs_name = db.table_name(&pairs);
    let _ = block_on(db.query(&format!("DROP TABLE {pairs_name}")));
    run(&db, &format!("CREATE TABLE {pairs_name} (b INT NOT NULL, a INT NOT NULL, v INT, PRIMARY KEY (b, a))"));
    assert_eq!(block_on(db.primary_key(&pairs)).unwrap(), ["b", "a"]);
    run(&db, &format!("INSERT INTO {pairs_name} (b, a, v) VALUES (1, 1, 0), (1, 2, 0), (2, 1, 0)"));
    exec(&db, db.update_row(&pairs, &[("v".to_owned(), Value::Int(9))], &[("b".to_owned(), Value::Int(1)), ("a".to_owned(), Value::Int(2))]).unwrap());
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
    assert_eq!(updated.affected, Some(2));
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
        [ColumnKind::Integer, ColumnKind::Text, ColumnKind::Decimal, ColumnKind::Integer, ColumnKind::Decimal, ColumnKind::Bool, ColumnKind::Date, ColumnKind::Text],
    );
    check_refusal(POSTGRES, "forge");
    // Types only this database has come back readable.
    let db = connect(POSTGRES);
    let result = run(&db, "SELECT '{\"a\": 1}'::jsonb AS doc, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid AS id, ARRAY[1,2,3] AS list, '\\xdeadbeef'::bytea AS raw, TIMESTAMP '2026-11-27 10:30:00' AS at");
    let expected = vec![text("{\"a\": 1}"), text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"), text("{1,2,3}"), Value::Bytes(4), text("2026-11-27 10:30:00")];
    assert_eq!(result.rows[0], expected);
    // And the same when the statement binds a value, which makes the
    // server answer in a different form.
    let bound = exec(
        &db,
        Statement::new(
            "SELECT '{\"a\": 1}'::jsonb AS doc, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid AS id, ARRAY[1,2,3] AS list, '\\xdeadbeef'::bytea AS raw,
                    TIMESTAMP '2026-11-27 10:30:00' AS at WHERE ? = 1",
        )
        .bind(1),
    );
    assert_eq!(bound.rows[0], expected);
    let more = exec(
        &db,
        Statement::new(
            "SELECT 12345678.900::numeric(12,3), 0.000120::numeric(10,6), -42::numeric, 1e20::numeric, TIME '08:05:09', TIMESTAMPTZ '2026-11-27 10:30:00.25+00',
                    ARRAY['a b', 'c', NULL]::text[], 1.5::real, 'x'::varchar(5), ?::int",
        )
        .bind(7),
    );
    assert_eq!(
        more.rows[0],
        vec![
            Value::Float(12345678.9),
            Value::Float(0.00012),
            Value::Int(-42),
            text("100000000000000000000"),
            text("08:05:09"),
            text("2026-11-27 10:30:00.250+00"),
            text("{\"a b\",c,NULL}"),
            Value::Float(1.5),
            text("x"),
            Value::Int(7),
        ]
    );

    // A column limited to a list of choices names them, in order, and a
    // column the database numbers itself says so.
    let _ = block_on(db.query("DROP TABLE forge_tasks"));
    let _ = block_on(db.query("DROP TYPE forge_mood"));
    run(&db, "CREATE TYPE forge_mood AS ENUM ('sad', 'so-so', 'it''s great')");
    run(&db, "CREATE TABLE forge_tasks (id SERIAL PRIMARY KEY, mood forge_mood NOT NULL DEFAULT 'sad', due TIMESTAMP, at TIME, tags TEXT[], title TEXT NOT NULL)");
    let tasks = TableInfo { schema: Some("public".into()), name: "forge_tasks".into(), is_view: false };
    let columns = block_on(db.columns(&tasks)).unwrap();
    assert_eq!(columns[1].choices, ["sad", "so-so", "it's great"]);
    assert_eq!(columns.iter().map(|column| column.kind).collect::<Vec<_>>(), [ColumnKind::Integer, ColumnKind::Text, ColumnKind::DateTime, ColumnKind::Time, ColumnKind::Text, ColumnKind::Text]);
    assert_eq!(columns.iter().map(|column| column.generated).collect::<Vec<_>>(), [true, true, false, false, false, false]);
    assert_eq!(columns.iter().map(|column| column.nullable).collect::<Vec<_>>(), [false, false, true, true, true, false]);
    assert_eq!(columns[1].type_name, "forge_mood");
    // A choice and a time go in as text and are read as what the column holds.
    exec(&db, db.insert_row(&tasks, &[("mood".into(), text("it's great")), ("due".into(), text("2026-12-01 09:30:00")), ("at".into(), text("09:30:00")), ("title".into(), text("t"))]).unwrap());
    let row = exec(&db, Statement::new("SELECT id, mood, due, at FROM forge_tasks WHERE mood = ?").bind("it's great"));
    assert_eq!(row.rows, [vec![Value::Int(1), text("it's great"), text("2026-12-01 09:30:00"), text("09:30:00")]]);
    // One that is not among the choices is refused.
    assert!(block_on(db.execute(db.update_row(&tasks, &[("mood".into(), text("furious"))], &[("id".into(), Value::Int(1))]).unwrap())).is_err());
    run(&db, "DROP TABLE forge_tasks");
    run(&db, "DROP TYPE forge_mood");
}

#[test]
#[ignore = "needs a MySQL server"]
fn mysql() {
    check(
        MYSQL,
        "CREATE TABLE forge_things (id INT PRIMARY KEY, label TEXT CHARACTER SET utf8mb4, price DECIMAL(10,2), big BIGINT, ratio DOUBLE, active BOOLEAN, born DATE, note TEXT)",
        Some("forge"),
        [ColumnKind::Integer, ColumnKind::Text, ColumnKind::Decimal, ColumnKind::Integer, ColumnKind::Decimal, ColumnKind::Bool, ColumnKind::Date, ColumnKind::Text],
    );
    check_refusal(MYSQL, "forge");
    let db = connect(MYSQL);
    let result = run(&db, "SELECT CAST('2026-11-27 10:30:00' AS DATETIME) AS at, CAST(18446744073709551615 AS UNSIGNED) AS huge, JSON_OBJECT('a', 1) AS doc");
    assert_eq!(result.rows[0][0], text("2026-11-27 10:30:00"));
    // Larger than a signed 64-bit number: kept as written.
    assert_eq!(result.rows[0][1], text("18446744073709551615"));
    assert_eq!(result.rows[0][2], text("{\"a\": 1}"));

    let _ = block_on(db.query("DROP TABLE forge_tasks"));
    run(&db, "CREATE TABLE forge_tasks (id INT AUTO_INCREMENT PRIMARY KEY, mood ENUM('sad', 'so-so', 'it''s great') NOT NULL DEFAULT 'sad', due DATETIME, at TIME, done TINYINT(1), title VARCHAR(50) NOT NULL)");
    let tasks = TableInfo { schema: None, name: "forge_tasks".into(), is_view: false };
    let columns = block_on(db.columns(&tasks)).unwrap();
    assert_eq!(columns[1].choices, ["sad", "so-so", "it's great"]);
    assert_eq!(columns.iter().map(|column| column.kind).collect::<Vec<_>>(), [ColumnKind::Integer, ColumnKind::Text, ColumnKind::DateTime, ColumnKind::Time, ColumnKind::Bool, ColumnKind::Text]);
    assert_eq!(columns.iter().map(|column| column.generated).collect::<Vec<_>>(), [true, true, false, false, false, false]);
    assert_eq!(columns.iter().map(|column| column.nullable).collect::<Vec<_>>(), [false, false, true, true, true, false]);
    exec(&db, db.insert_row(&tasks, &[("mood".into(), text("it's great")), ("due".into(), text("2026-12-01 09:30:00")), ("at".into(), text("09:30:00")), ("done".into(), Value::Bool(true)), ("title".into(), text("back\\slash"))]).unwrap());
    let row = exec(&db, Statement::new("SELECT id, mood, due, at, done, title FROM forge_tasks WHERE mood = ?").bind("it's great"));
    assert_eq!(row.rows, [vec![Value::Int(1), text("it's great"), text("2026-12-01 09:30:00"), text("09:30:00"), Value::Int(1), text("back\\slash")]]);
    assert!(block_on(db.execute(db.update_row(&tasks, &[("mood".into(), text("furious"))], &[("id".into(), Value::Int(1))]).unwrap())).is_err());
    run(&db, "DROP TABLE forge_tasks");
}

#[test]
#[ignore = "needs a SQL Server"]
fn sqlserver() {
    check(
        SQLSERVER,
        "CREATE TABLE forge_things (id INT PRIMARY KEY, label NVARCHAR(200), price DECIMAL(10,2), big BIGINT, ratio FLOAT, active BIT, born DATE, note NVARCHAR(200))",
        Some("dbo"),
        [ColumnKind::Integer, ColumnKind::Text, ColumnKind::Decimal, ColumnKind::Integer, ColumnKind::Decimal, ColumnKind::Bool, ColumnKind::Date, ColumnKind::Text],
    );
    check_refusal(SQLSERVER, "Forge!Passw0rd");
    let db = connect(SQLSERVER);
    let result = run(&db, "SELECT CAST('2026-11-27T10:30:00' AS DATETIME2) AS at, NEWID() AS id, CAST(0x0102 AS VARBINARY(8)) AS raw, CAST(N'x' AS NVARCHAR(MAX)) AS long_text");
    assert_eq!(result.rows[0][0], text("2026-11-27 10:30:00"));
    assert!(matches!(&result.rows[0][1], Value::Text(id) if id.len() == 36));
    assert_eq!(result.rows[0][2], Value::Bytes(2));
    assert_eq!(result.rows[0][3], text("x"));

    let _ = block_on(db.query("DROP TABLE forge_tasks"));
    run(&db, "CREATE TABLE forge_tasks (id INT IDENTITY PRIMARY KEY, due DATETIME2, at TIME, done BIT NOT NULL DEFAULT 0, title NVARCHAR(50) NOT NULL, version ROWVERSION)");
    let tasks = TableInfo { schema: Some("dbo".into()), name: "forge_tasks".into(), is_view: false };
    let columns = block_on(db.columns(&tasks)).unwrap();
    assert_eq!(columns.iter().map(|column| column.kind).collect::<Vec<_>>(), [ColumnKind::Integer, ColumnKind::DateTime, ColumnKind::Time, ColumnKind::Bool, ColumnKind::Text, ColumnKind::Binary]);
    assert_eq!(columns.iter().map(|column| column.generated).collect::<Vec<_>>(), [true, false, false, true, false, true]);
    exec(&db, db.insert_row(&tasks, &[("due".into(), text("2026-12-01 09:30:00")), ("at".into(), text("09:30:00")), ("title".into(), text("caf\u{e9} \u{1F980}"))]).unwrap());
    let row = exec(&db, Statement::new("SELECT id, due, at, done, title FROM forge_tasks WHERE title = ?").bind("caf\u{e9} \u{1F980}"));
    assert_eq!(row.rows, [vec![Value::Int(1), text("2026-12-01 09:30:00"), text("09:30:00"), Value::Bool(false), text("caf\u{e9} \u{1F980}")]]);
    // A statement that changes rows and hands some back still hands them back.
    let output = exec(&db, Statement::new("UPDATE forge_tasks SET done = ? OUTPUT inserted.id, inserted.done WHERE id = ?").bind(true).bind(1));
    assert_eq!(output.rows, [vec![Value::Int(1), Value::Bool(true)]]);
    run(&db, "DROP TABLE forge_tasks");
}

#[test]
fn sqlite_needs_no_server_and_passes_the_same_checks() {
    let dir = std::env::temp_dir().join(format!("forge-db-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&dir);
    check(
        &format!("sqlite://{}", dir.display()),
        "CREATE TABLE forge_things (id INTEGER PRIMARY KEY, label TEXT, price REAL, big INTEGER, ratio REAL, active INTEGER, born TEXT, note TEXT)",
        None,
        [ColumnKind::Integer, ColumnKind::Text, ColumnKind::Decimal, ColumnKind::Integer, ColumnKind::Decimal, ColumnKind::Integer, ColumnKind::Text, ColumnKind::Text],
    );
    let _ = std::fs::remove_file(&dir);
    // In memory too.
    let db = connect("sqlite::memory:");
    assert_eq!(run(&db, "SELECT 1 + 1 AS two, x'0102' AS raw").rows[0], vec![Value::Int(2), Value::Bytes(2)]);
    run(&db, "CREATE TABLE tasks (id INTEGER PRIMARY KEY, done BOOLEAN NOT NULL DEFAULT 0, due DATETIME, title TEXT NOT NULL)");
    let tasks = TableInfo { schema: None, name: "tasks".into(), is_view: false };
    let columns = block_on(db.columns(&tasks)).unwrap();
    assert_eq!(columns.iter().map(|column| column.kind).collect::<Vec<_>>(), [ColumnKind::Integer, ColumnKind::Bool, ColumnKind::DateTime, ColumnKind::Text]);
    assert_eq!(columns.iter().map(|column| column.generated).collect::<Vec<_>>(), [true, true, false, false]);
    assert_eq!(columns.iter().map(|column| column.nullable).collect::<Vec<_>>(), [false, false, true, false]);
    // The row's number is handed out when it is left out.
    exec(&db, db.insert_row(&tasks, &[("title".into(), text("first"))]).unwrap());
    assert_eq!(run(&db, "SELECT id, done, title FROM tasks").rows, [vec![Value::Int(1), Value::Int(0), text("first")]]);
    // A rule that lists values is SQLite's way of saying a column is a choice.
    run(&db, "CREATE TABLE picks (id INTEGER PRIMARY KEY, mood TEXT CHECK (mood IN ('sad', 'so-so', 'it''s great')))");
    let picks = block_on(db.columns(&TableInfo { schema: None, name: "picks".into(), is_view: false })).unwrap();
    assert_eq!(picks[1].choices, ["sad", "so-so", "it's great"]);
    assert!(picks[0].choices.is_empty());
}
