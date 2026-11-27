//! A small database client: browse a database's tables, search and sort
//! their rows, inspect one row, and run your own SQL. It works the same
//! against SQLite, PostgreSQL, MySQL and SQL Server.
//!
//! ```sh
//! cargo run -p dbclient                                            # a sample database
//! cargo run -p dbclient -- sqlite:///path/to/file.db
//! cargo run -p dbclient -- postgres://user:password@localhost:5432/shop
//! cargo run -p dbclient -- mysql://user:password@localhost:3306/shop
//! cargo run -p dbclient -- 'sqlserver://sa:password@localhost:1433/shop?trust_cert=true'
//! ```
//!
//! Tables are read a thousand rows at a time, so opening a large one is
//! as quick as opening a small one.
//!
//! Double-click a cell to change it. The editor fits what the column
//! holds: a calendar for a date, a list for a choice, a checkbox for
//! true or false. Rows can be added, duplicated and removed from the bar
//! above the table or by right-clicking a row. Nothing reaches the
//! database until Apply, which saves every pending change together or,
//! if any one of them fails, none; until then anything can be undone.
//! All of it works from the keyboard: arrows and Tab move between cells,
//! Enter or simply typing edits one, and the usual keys copy, paste,
//! undo and save (see `forge::grid::init` for the full list).
//! Rows are found by the table's primary key, so tables without one, and
//! views, are read-only. Every value is sent apart from its statement,
//! never pasted into it.

use std::sync::Arc;

use forge::data::Database;
use anyhow::Context as _;
use forge::db::{Connection, Drivers, SqliteConnection, Statement, TableInfo, Value};
use forge::grid::{self, Cell, DataGrid, GridEvent, RowChange};
use forge::icons::{Icon, Lucide};
use forge::kit::component::button::{Button, ButtonVariants as _};
use forge::kit::component::description_list::DescriptionList;
use forge::kit::component::input::{Input, InputEvent, InputState};
use forge::kit::component::tab::{Tab, TabBar};
use forge::kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_resizable, resizable_panel, v_resizable};
use forge::kit::prelude::FluentBuilder as _;
use forge::kit::*;
use forge::{Forge, notify};

/// How many rows of a table are read at a time.
const PAGE: u64 = 1000;

struct Client {
    db: Arc<dyn Connection>,
    tables: Vec<TableInfo>,
    /// The open table, as a position in `tables`.
    table: Option<usize>,
    /// How many of the open table's rows have been read, and whether the
    /// last read came back full, which means there are probably more.
    loaded: u64,
    more: bool,
    /// The columns that identify a row of the open table. Empty means
    /// its rows cannot be told apart, so they cannot be edited.
    key: Vec<String>,
    /// How many rows have changes waiting to be applied, and whether
    /// they are being saved right now.
    pending: usize,
    saving: bool,
    /// 0 is the open table's rows, 1 is the result of the user's SQL.
    tab: usize,
    data: Entity<DataGrid>,
    results: Entity<DataGrid>,
    search: Entity<InputState>,
    sql: Entity<InputState>,
    /// The row being inspected: its column names and values.
    inspected: Vec<(SharedString, Cell)>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl Client {
    fn new(db: Arc<dyn Connection>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data = cx.new(|cx| DataGrid::new(window, cx));
        let results = cx.new(|cx| DataGrid::new(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search these rows\u{2026}"));
        let sql = cx.new(|cx| InputState::new(window, cx).placeholder("SELECT \u{2026} then press Enter"));
        let inspect = |this: &mut Self, grid: Entity<DataGrid>, event: &GridEvent, cx: &mut Context<Self>| {
            if let GridEvent::Changed = event {
                // Only the table's own grid is editable; a query's result is not.
                this.pending = this.data.read(cx).changes(cx).len();
                cx.notify();
            }
            if let GridEvent::RowSelected(row) = event {
                let grid = grid.read(cx);
                let names = grid.columns(cx).into_iter().map(|column| column.title);
                this.inspected = names.zip(grid.row(*row, cx).unwrap_or_default()).collect();
                cx.notify();
            }
        };
        let subscriptions = vec![
            cx.subscribe(&data, inspect),
            // Cmd-S in the table applies, as the button does.
            cx.subscribe_in(&data, window, |this, _, event: &GridEvent, window, cx| {
                if *event == GridEvent::SaveRequested && !this.saving {
                    this.apply(window, cx);
                }
            }),
            cx.subscribe(&results, inspect),
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = search.read(cx).value().to_string();
                    this.data.update(cx, |grid, cx| grid.set_filter(&text, cx));
                    this.results.update(cx, |grid, cx| grid.set_filter(&text, cx));
                }
            }),
            cx.subscribe_in(&sql, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_sql(window, cx);
                }
            }),
        ];
        let this = Self { db, tables: Vec::new(), table: None, loaded: 0, more: false, key: Vec::new(), pending: 0, saving: false, tab: 0, data, results, search, sql, inspected: Vec::new(), error: None, _subscriptions: subscriptions };
        // Everything that talks to the database is asked for here and
        // answered later, so the window never waits on the network.
        let listing = this.db.tables();
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                match listed {
                    Ok(tables) => this.tables = tables,
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                if !this.tables.is_empty() {
                    this.open_table(0, cx);
                }
                cx.notify();
            });
        })
        .detach();
        this
    }

    fn open_table(&mut self, table: usize, cx: &mut Context<Self>) {
        if self.pending > 0 {
            self.error = Some(format!("Apply or discard the {} first.", pending(self.pending)).into());
            cx.notify();
            return;
        }
        self.table = Some(table);
        self.tab = 0;
        self.loaded = 0;
        self.more = false;
        self.key.clear();
        self.inspected.clear();
        self.data.update(cx, |grid, cx| {
            grid.set_editable(false, cx);
            grid.set_loading(true, cx);
        });
        // Two questions at once: how rows are told apart, and what each
        // column holds. Then the first rows.
        let info = self.tables[table].clone();
        let key = if info.is_view { Box::pin(async { Ok(Vec::new()) }) } else { self.db.primary_key(&info) };
        let details = self.db.columns(&info);
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let (key, details) = futures::join!(key, details);
            let key = key.unwrap_or_default();
            // Rows are read in the order of their key, so that a page read
            // later neither repeats nor skips any. The names come from the
            // database's own lists and are quoted by the driver, so an odd
            // one cannot be read as SQL.
            let page = db.query(&db.select_ordered(&info, &key, PAGE, 0)).await;
            let _ = this.update(cx, |this, cx| {
                // An answer for a table the user has since left is dropped.
                if this.table != Some(table) {
                    return;
                }
                match page {
                    Ok(result) => {
                        this.more = result.rows.len() as u64 == PAGE;
                        this.loaded = result.rows.len() as u64;
                        this.error = None;
                        this.key = key;
                        let (mut columns, rows) = grid::from_result(result);
                        grid::describe(&mut columns, &details.unwrap_or_default());
                        // Rows can be edited when there is a way to tell them apart.
                        let editable = !this.key.is_empty();
                        this.data.update(cx, |grid, cx| {
                            grid.set_data(columns, rows, cx);
                            grid.set_editable(editable, cx);
                            grid.track_changes(editable, cx);
                        });
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}").into());
                        this.data.update(cx, |grid, cx| grid.set_loading(false, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The pending changes as statements, each with its values apart
    /// from its SQL, and each required to change exactly one row.
    fn statements(&self, cx: &App) -> anyhow::Result<Vec<Statement>> {
        let table = &self.tables[self.table.context("no table is open")?];
        let grid = self.data.read(cx);
        let columns = grid.columns(cx);
        // A row is found by its key as it was before any change to it.
        let key_of = |cells: &[Cell]| -> anyhow::Result<Vec<(String, Value)>> {
            self.key
                .iter()
                .map(|name| {
                    let at = columns.iter().position(|column| column.title.as_ref() == name).context("the row's key is not among the columns shown")?;
                    Ok((name.clone(), Value::from(&cells[at])))
                })
                .collect()
        };
        grid.changes(cx)
            .iter()
            .map(|change| {
                let statement = match change {
                    RowChange::Delete { before, .. } => self.db.delete_row(table, &key_of(before)?)?,
                    RowChange::Update { before, cells, .. } => {
                        let values: Vec<(String, Value)> = cells.iter().map(|(column, cell)| (columns[*column].title.to_string(), Value::from(cell))).collect();
                        self.db.update_row(table, &values, &key_of(before)?)?
                    }
                    RowChange::Insert { cells, .. } => {
                        // What was left empty is left to the database, which
                        // may have a default or a next number for it.
                        let values: Vec<(String, Value)> =
                            cells.iter().zip(&columns).filter(|(cell, column)| **cell != Cell::Null && column.editable).map(|(cell, column)| (column.title.to_string(), Value::from(cell))).collect();
                        self.db.insert_row(table, &values)?
                    }
                };
                Ok(statement.expecting(1))
            })
            .collect()
    }

    /// Saves every pending change, or none of them.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table else { return };
        let statements = match self.statements(cx) {
            Ok(statements) if statements.is_empty() => return,
            Ok(statements) => statements,
            Err(error) => {
                self.error = Some(format!("Nothing was saved: {error:#}").into());
                cx.notify();
                return;
            }
        };
        self.saving = true;
        let saving = self.db.transaction(statements);
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match saved {
                    Ok(results) => {
                        notify::success(format!("Saved {}", pending(results.len())), window, cx);
                        this.error = None;
                        // Read the table again: the database may have filled
                        // in ids and defaults for the rows that were added.
                        if this.table == Some(table) {
                            this.pending = 0;
                            this.open_table(table, cx);
                        }
                    }
                    // The changes stay pending, to be corrected or discarded.
                    Err(error) => this.error = Some(format!("Nothing was saved: {error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads the next thousand rows of the open table.
    fn load_page(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table else { return };
        let offset = self.loaded;
        let page = self.db.query(&self.db.select_ordered(&self.tables[table], &self.key, PAGE, offset));
        cx.spawn(async move |this, cx| {
            let page = page.await;
            let _ = this.update(cx, |this, cx| {
                // An answer for a table the user has since left is dropped.
                if this.table != Some(table) || this.loaded != offset {
                    return;
                }
                match page {
                    Ok(result) => {
                        this.more = result.rows.len() as u64 == PAGE;
                        this.loaded += result.rows.len() as u64;
                        this.error = None;
                        this.data.update(cx, |grid, cx| grid.append_rows(grid::rows_from(result.rows), cx));
                    }
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.sql.read(cx).value().trim().to_string();
        if sql.is_empty() {
            return;
        }
        self.tab = 1;
        self.inspected.clear();
        self.results.update(cx, |grid, cx| grid.set_loading(true, cx));
        let running = self.db.query(&sql);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = running.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match outcome {
                    Ok(result) => {
                        let summary = match result.affected {
                            Some(changed) if result.columns.is_empty() => format!("{changed} rows changed"),
                            _ => format!("{} rows", result.rows.len()),
                        };
                        notify::success(summary, window, cx);
                        let (columns, rows) = grid::from_result(result);
                        this.results.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
                        this.error = None;
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}").into());
                        this.results.update(cx, |grid, cx| grid.set_loading(false, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Client {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let tables = div()
            .id("tables")
            .v_flex()
            .size_full()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .bg(cx.theme().sidebar)
            .child(div().px_2().py_1().text_xs().font_semibold().text_color(muted).child("TABLES"))
            .children(self.tables.iter().enumerate().map(|(index, table)| {
                let open = self.table == Some(index);
                div()
                    .id(("table", index as u64))
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(cx.theme().radius)
                    .text_sm()
                    .cursor_pointer()
                    .when(open, |this| this.bg(cx.theme().sidebar_accent).font_medium())
                    .hover(|this| this.bg(cx.theme().sidebar_accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_table(index, cx)))
                    .child(Icon::new(if table.is_view { Lucide::Eye } else { Lucide::Table }).small())
                    .child(div().truncate().child(SharedString::from(table.name.clone())))
            }));

        let toolbar = div()
            .h_flex()
            .items_center()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w(px(260.)).child(Input::new(&self.search).small()))
            .child(div().flex_1().child(Input::new(&self.sql).small()))
            .child(Button::new("run").small().primary().icon(Lucide::Play).label("Run").on_click(cx.listener(|this, _, window, cx| this.run_sql(window, cx))))
            .when(self.more && self.tab == 0, |this| {
                this.child(Button::new("more").small().label(format!("Load {PAGE} more")).on_click(cx.listener(|this, _, _, cx| this.load_page(cx))))
            })
            .child(div().text_xs().text_color(muted).child(match (self.tab, self.key.is_empty()) {
                (0, true) => format!("{} \u{b7} read-only", self.db.dialect()),
                _ => self.db.dialect().to_owned(),
            }));

        // The bar for changing rows, shown for a table whose rows can be told apart.
        let chosen = self.data.read(cx).selected(cx);
        let (can_undo, can_redo) = (self.data.read(cx).can_undo(cx), self.data.read(cx).can_redo(cx));
        let busy = self.saving;
        let edit_bar = div()
            .h_flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Button::new("add-row").small().ghost().icon(Lucide::Plus).label("Add row").disabled(busy).on_click(cx.listener(|this, _, _, cx| {
                this.data.update(cx, |grid, cx| {
                    grid.add_row(Vec::new(), cx);
                });
            })))
            .child(Button::new("duplicate-row").small().ghost().icon(Lucide::Copy).label("Duplicate").disabled(busy || chosen.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(row) = chosen {
                    this.data.update(cx, |grid, cx| {
                    grid.duplicate_row(row, cx);
                });
                }
            })))
            .child(Button::new("delete-row").small().ghost().icon(Lucide::Trash).label("Delete").disabled(busy || chosen.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(row) = chosen {
                    this.data.update(cx, |grid, cx| grid.delete_row(row, cx));
                }
            })))
            .child(Button::new("undo").small().ghost().icon(Lucide::Undo2).label("Undo").disabled(busy || !can_undo).on_click(cx.listener(|this, _, _, cx| {
                this.data.update(cx, |grid, cx| {
                    grid.undo(cx);
                });
            })))
            .child(Button::new("redo").small().ghost().icon(Lucide::Redo2).label("Redo").disabled(busy || !can_redo).on_click(cx.listener(|this, _, _, cx| {
                this.data.update(cx, |grid, cx| {
                    grid.redo(cx);
                });
            })))
            .child(div().flex_1())
            .child(div().px_2().text_xs().text_color(muted).child(if self.pending == 0 {
                "Enter or double-click to edit \u{b7} Tab to move \u{b7} right-click a row for more".to_owned()
            } else {
                format!("{} not yet saved \u{b7} {} to apply", pending(self.pending), if cfg!(target_os = "macos") { "\u{2318}S" } else { "Ctrl+S" })
            }))
            .child(Button::new("discard").small().label("Discard").disabled(busy || self.pending == 0).on_click(cx.listener(|this, _, _, cx| {
                this.data.update(cx, |grid, cx| grid.discard_changes(cx));
                this.error = None;
            })))
            .child(Button::new("apply").small().primary().icon(Lucide::Check).label("Apply").loading(busy).disabled(busy || self.pending == 0).on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))));

        let tabs = TabBar::new("views")
            .selected_index(self.tab)
            .children([
                Tab::new().label(self.table.map_or(SharedString::from("Table"), |table| self.tables[table].name.clone().into())),
                Tab::new().label("Query result"),
            ])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.tab = *index;
                this.inspected.clear();
                cx.notify();
            }));

        let grid = if self.tab == 0 { self.data.clone() } else { self.results.clone() };
        let inspector = div().id("inspector").size_full().overflow_y_scroll().p_3().child(if self.inspected.is_empty() {
            div().text_sm().text_color(muted).child("Choose a row to see all of it here.").into_any_element()
        } else {
            self.inspected
                .iter()
                .fold(DescriptionList::vertical().bordered(false), |list, (name, cell)| list.item(name.clone(), cell.text(), 1))
                .into_any_element()
        });

        let main = div()
            .v_flex()
            .size_full()
            .child(toolbar)
            .child(tabs)
            .when(self.tab == 0 && !self.key.is_empty(), |this| this.child(edit_bar))
            .when_some(self.error.clone(), |this, error| this.child(div().px_3().py_2().text_sm().text_color(cx.theme().danger).child(error)))
            .child(
                div().flex_1().min_h_0().child(
                    v_resizable("rows-and-detail").child(resizable_panel().child(grid)).child(resizable_panel().size(px(190.)).child(inspector)),
                ),
            );

        div().size_full().bg(cx.theme().background).text_color(cx.theme().foreground).child(
            h_resizable("layout").child(resizable_panel().size(px(210.)).child(tables)).child(resizable_panel().child(main)),
        )
    }
}

/// "1 change" or "3 changes".
fn pending(count: usize) -> String {
    if count == 1 { "1 change".to_owned() } else { format!("{count} changes") }
}

/// A database to look at when none is given.
fn sample() -> anyhow::Result<Arc<dyn Connection>> {
    let db = Database::open_in_memory()?;
    db.with(|c| {
        c.execute_batch(
            // SQLite keeps the type names it is given, which is what tells
            // the client a column is a date or a true-or-false; a rule
            // listing the values a column may take makes it a choice.
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, country TEXT, joined DATE, vip BOOLEAN NOT NULL DEFAULT 0);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL, total DECIMAL(10,2),
                 status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'paid', 'refunded')),
                 placed_at DATETIME, pickup TIME, note TEXT);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)
             INSERT INTO customers SELECT i, 'Customer ' || i,
                 CASE i % 5 WHEN 0 THEN 'Portugal' WHEN 1 THEN 'Japan' WHEN 2 THEN 'Brazil' WHEN 3 THEN 'Kenya' ELSE 'Canada' END,
                 date('2024-01-01', '+' || i || ' days'), i % 9 = 0 FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
             INSERT INTO orders SELECT i, 1 + i % 400, round(5 + (i * 37 % 9000) / 10.0, 2),
                 CASE i % 7 WHEN 0 THEN 'refunded' WHEN 1 THEN 'pending' ELSE 'paid' END,
                 datetime('2026-01-01 08:00:00', '+' || (i * 7) || ' minutes'),
                 CASE WHEN i % 3 = 0 THEN time('09:00:00', '+' || (i % 480) || ' minutes') END,
                 CASE WHEN i % 11 = 0 THEN 'gift' END FROM n;
             CREATE VIEW revenue_by_country AS
                 SELECT country, COUNT(*) AS orders, round(SUM(total), 2) AS revenue
                 FROM orders JOIN customers ON customers.id = customer_id WHERE status = 'paid' GROUP BY country;",
        )?;
        Ok(())
    })?;
    Ok(Arc::new(SqliteConnection::new(db)))
}

fn main() -> anyhow::Result<()> {
    let db = match std::env::args().nth(1) {
        // Connecting waits on the network, which is fine before there is a window.
        Some(address) => futures::executor::block_on(Drivers::built_in().connect(&address))?,
        None => sample()?,
    };
    Forge::new("Forge Database Client").run(move |window, cx| Client::new(db, window, cx));
    Ok(())
}
