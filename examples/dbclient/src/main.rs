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
//! as quick as opening a small one. Double-click a cell to change it: the
//! change is saved to that one row, found by the table's primary key.
//! Tables without a primary key, and views, are read-only.

use std::sync::Arc;

use forge::data::Database;
use forge::db::{Connection, Drivers, SqliteConnection, TableInfo, Value};
use forge::grid::{self, Cell, CellEdit, DataGrid, GridEvent};
use forge::icons::{Icon, Lucide};
use forge::kit::component::button::{Button, ButtonVariants as _};
use forge::kit::component::description_list::DescriptionList;
use forge::kit::component::input::{Input, InputEvent, InputState};
use forge::kit::component::tab::{Tab, TabBar};
use forge::kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_resizable, resizable_panel, v_resizable};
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
            if let GridEvent::CellEdited(edit) = event {
                // Only the table's own grid is editable; a query's result is not.
                this.save_edit(edit.clone(), cx);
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
        let this = Self { db, tables: Vec::new(), table: None, loaded: 0, more: false, key: Vec::new(), tab: 0, data, results, search, sql, inspected: Vec::new(), error: None, _subscriptions: subscriptions };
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
        self.load_page(cx);
        // Rows can be edited once it is known how to tell them apart.
        let info = self.tables[table].clone();
        if !info.is_view {
            let finding = self.db.primary_key(&info);
            cx.spawn(async move |this, cx| {
                let key = finding.await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    if this.table == Some(table) {
                        this.data.update(cx, |grid, cx| grid.set_editable(!key.is_empty(), cx));
                        this.key = key;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Writes one changed cell to the database, and shows it in the grid
    /// only once the database has accepted it.
    fn save_edit(&mut self, edit: CellEdit, cx: &mut Context<Self>) {
        let Some(table) = self.table else { return };
        let grid = self.data.read(cx);
        let (columns, Some(row)) = (grid.columns(cx), grid.row(edit.row, cx)) else { return };
        let before = row[edit.column].clone();
        let after = edit.value(&before);
        // The row is found by its key as it is now, before the change.
        let key: Option<Vec<(String, Value)>> = self
            .key
            .iter()
            .map(|name| columns.iter().position(|column| column.title.as_ref() == name).map(|at| (name.clone(), Value::from(&row[at]))))
            .collect();
        let statement = match key {
            // Binary data is shown as its size, which is not something to write back.
            _ if before.text().starts_with('<') && before.text().ends_with(" bytes>") => Err(anyhow::anyhow!("binary values cannot be edited here")),
            Some(key) => self.db.update_row(&self.tables[table], &[(columns[edit.column].title.to_string(), Value::from(&after))], &key),
            None => Err(anyhow::anyhow!("the row's key is not among the columns shown")),
        };
        let statement = match statement {
            Ok(statement) => statement,
            Err(error) => {
                self.error = Some(format!("Not saved: {error:#}").into());
                cx.notify();
                return;
            }
        };
        let saving = self.db.execute(statement);
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let _ = this.update(cx, |this, cx| {
                match saved {
                    // No rows changed means the row was altered or removed by
                    // someone else since it was read.
                    Ok(result) if result.affected == Some(0) => this.error = Some("Not saved: that row is no longer there.".into()),
                    Ok(_) => {
                        this.error = None;
                        // The user may have opened another table meanwhile.
                        if this.table == Some(table) {
                            this.data.update(cx, |grid, cx| grid.set_cell(edit.row, edit.column, after, cx));
                        }
                    }
                    Err(error) => this.error = Some(format!("Not saved: {error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the next thousand rows of the open table.
    fn load_page(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table else { return };
        let offset = self.loaded;
        // The table's name comes from the database's own list and is
        // quoted by the driver, so an odd name cannot be read as SQL.
        let page = self.db.query(&self.db.select_page(&self.tables[table], PAGE, offset));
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
                        if offset == 0 {
                            let (columns, rows) = grid::from_result(result);
                            this.data.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
                        } else {
                            this.data.update(cx, |grid, cx| grid.append_rows(grid::rows_from(result.rows), cx));
                        }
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
                (0, false) => format!("{} \u{b7} double-click a cell to edit", self.db.dialect()),
                (0, true) => format!("{} \u{b7} read-only", self.db.dialect()),
                _ => self.db.dialect().to_owned(),
            }));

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

/// A database to look at when none is given.
fn sample() -> anyhow::Result<Arc<dyn Connection>> {
    let db = Database::open_in_memory()?;
    db.with(|c| {
        c.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, country TEXT, joined TEXT);
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER, total REAL, status TEXT, note TEXT);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)
             INSERT INTO customers SELECT i, 'Customer ' || i,
                 CASE i % 5 WHEN 0 THEN 'Portugal' WHEN 1 THEN 'Japan' WHEN 2 THEN 'Brazil' WHEN 3 THEN 'Kenya' ELSE 'Canada' END,
                 date('2024-01-01', '+' || i || ' days') FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
             INSERT INTO orders SELECT i, 1 + i % 400, round(5 + (i * 37 % 9000) / 10.0, 2),
                 CASE i % 7 WHEN 0 THEN 'refunded' WHEN 1 THEN 'pending' ELSE 'paid' END,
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
