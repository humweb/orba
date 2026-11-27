//! A small database client: browse the tables of a SQLite file, search and
//! sort their rows, inspect one row, and run your own SQL.
//!
//! ```sh
//! cargo run -p dbclient                 # a sample database
//! cargo run -p dbclient -- path/to.db   # one of your own
//! ```

use forge::data::Database;
use forge::grid::{self, Cell, DataGrid, GridEvent};
use forge::icons::{Icon, Lucide};
use forge::kit::component::button::{Button, ButtonVariants as _};
use forge::kit::component::description_list::DescriptionList;
use forge::kit::component::input::{Input, InputEvent, InputState};
use forge::kit::component::tab::{Tab, TabBar};
use forge::kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_resizable, resizable_panel, v_resizable};
use forge::kit::prelude::FluentBuilder as _;
use forge::kit::*;
use forge::{Forge, notify};

struct Client {
    db: Database,
    tables: Vec<SharedString>,
    table: Option<SharedString>,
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
    fn new(db: Database, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data = cx.new(|cx| DataGrid::new(window, cx));
        let results = cx.new(|cx| DataGrid::new(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search these rows\u{2026}"));
        let sql = cx.new(|cx| InputState::new(window, cx).placeholder("SELECT \u{2026} then press Enter"));
        let inspect = |this: &mut Self, grid: Entity<DataGrid>, event: &GridEvent, cx: &mut Context<Self>| {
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
        let tables = grid::query(&db, "SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .map(|(_, rows)| rows.into_iter().filter_map(|row| row.into_iter().next()).map(|cell| cell.text()).collect())
            .unwrap_or_default();
        let mut this = Self { db, tables, table: None, tab: 0, data, results, search, sql, inspected: Vec::new(), error: None, _subscriptions: subscriptions };
        if let Some(first) = this.tables.first().cloned() {
            this.open_table(first, cx);
        }
        this
    }

    fn open_table(&mut self, table: SharedString, cx: &mut Context<Self>) {
        // The name comes from the database's own list of tables. Quoting it
        // keeps a table with an odd name from being read as SQL.
        let quoted = table.replace('"', "\"\"");
        match grid::query(&self.db, &format!("SELECT * FROM \"{quoted}\" LIMIT 100000")) {
            Ok((columns, rows)) => {
                self.data.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}").into()),
        }
        self.table = Some(table);
        self.tab = 0;
        self.inspected.clear();
        cx.notify();
    }

    fn run_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.sql.read(cx).value().trim().to_string();
        if sql.is_empty() {
            return;
        }
        match grid::query(&self.db, &sql) {
            Ok((columns, rows)) => {
                notify::success(format!("{} rows", rows.len()), window, cx);
                self.results.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}").into()),
        }
        self.tab = 1;
        self.inspected.clear();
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
                let name = table.clone();
                let open = self.table.as_ref() == Some(table);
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
                    .on_click(cx.listener(move |this, _, _, cx| this.open_table(name.clone(), cx)))
                    .child(Icon::new(Lucide::Table).small())
                    .child(table.clone())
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
            .child(Button::new("run").small().primary().icon(Lucide::Play).label("Run").on_click(cx.listener(|this, _, window, cx| this.run_sql(window, cx))));

        let tabs = TabBar::new("views")
            .selected_index(self.tab)
            .children([Tab::new().label(self.table.clone().unwrap_or_else(|| "Table".into())), Tab::new().label("Query result")])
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
fn sample() -> anyhow::Result<Database> {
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
    Ok(db)
}

fn main() -> anyhow::Result<()> {
    let db = match std::env::args().nth(1) {
        Some(path) => Database::open(path)?,
        None => sample()?,
    };
    Forge::new("Forge Database Client").run(move |window, cx| Client::new(db, window, cx));
    Ok(())
}
