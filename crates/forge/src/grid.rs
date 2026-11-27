//! A data grid for apps that are mostly tables: database clients, admin
//! consoles, cluster dashboards.
//!
//! Give it columns and rows and it does the rest: it draws only the rows on
//! screen, so a hundred thousand are as quick as ten; sorts when a header
//! is clicked; narrows to the rows matching a search; lets the user resize
//! and reorder columns; and reports which row was chosen.
//!
//! ```no_run
//! use forge::grid::{Cell, DataGrid, GridColumn, GridEvent};
//! use forge::kit::{AppContext as _, Context, Window};
//!
//! # struct Page;
//! # fn build(window: &mut Window, cx: &mut Context<Page>) {
//! let grid = cx.new(|cx| DataGrid::new(window, cx));
//! grid.update(cx, |grid, cx| {
//!     grid.set_data(
//!         vec![GridColumn::new("name", "Name"), GridColumn::new("restarts", "Restarts")],
//!         vec![vec!["api-7d9f".into(), 0.into()], vec!["worker-5c2a".into(), 3.into()]],
//!         cx,
//!     );
//! });
//! cx.subscribe(&grid, |_, grid, event: &GridEvent, cx| {
//!     if let GridEvent::RowSelected(row) = event {
//!         let cells = grid.read(cx).row(*row, cx);
//!     }
//! })
//! .detach();
//! # }
//! ```

use std::cmp::Ordering;

use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// One value in the grid.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// No value. Shown as a faint `NULL`.
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(SharedString),
}

impl Cell {
    /// The cell as the user sees it.
    pub fn text(&self) -> SharedString {
        match self {
            Cell::Null => "NULL".into(),
            Cell::Bool(value) => if *value { "true" } else { "false" }.into(),
            Cell::Int(value) => value.to_string().into(),
            Cell::Float(value) => value.to_string().into(),
            Cell::Text(value) => value.clone(),
        }
    }

    fn is_number(&self) -> bool {
        matches!(self, Cell::Int(_) | Cell::Float(_))
    }

    /// Orders cells for sorting: nothing first, then false and true, then
    /// numbers by size, then text without regard to case.
    fn order(&self, other: &Cell) -> Ordering {
        fn rank(cell: &Cell) -> u8 {
            match cell {
                Cell::Null => 0,
                Cell::Bool(_) => 1,
                Cell::Int(_) | Cell::Float(_) => 2,
                Cell::Text(_) => 3,
            }
        }
        fn number(cell: &Cell) -> f64 {
            match cell {
                Cell::Int(value) => *value as f64,
                Cell::Float(value) => *value,
                _ => 0.0,
            }
        }
        match (self, other) {
            (Cell::Bool(a), Cell::Bool(b)) => a.cmp(b),
            (Cell::Int(a), Cell::Int(b)) => a.cmp(b),
            (a, b) if a.is_number() && b.is_number() => number(a).total_cmp(&number(b)),
            (Cell::Text(a), Cell::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)),
            (a, b) => rank(a).cmp(&rank(b)),
        }
    }
}

impl From<&str> for Cell {
    fn from(value: &str) -> Self {
        Cell::Text(value.to_owned().into())
    }
}

impl From<String> for Cell {
    fn from(value: String) -> Self {
        Cell::Text(value.into())
    }
}

impl From<SharedString> for Cell {
    fn from(value: SharedString) -> Self {
        Cell::Text(value)
    }
}

impl From<i64> for Cell {
    fn from(value: i64) -> Self {
        Cell::Int(value)
    }
}

impl From<i32> for Cell {
    fn from(value: i32) -> Self {
        Cell::Int(value.into())
    }
}

impl From<f64> for Cell {
    fn from(value: f64) -> Self {
        Cell::Float(value)
    }
}

impl From<bool> for Cell {
    fn from(value: bool) -> Self {
        Cell::Bool(value)
    }
}

impl<T: Into<Cell>> From<Option<T>> for Cell {
    fn from(value: Option<T>) -> Self {
        value.map_or(Cell::Null, Into::into)
    }
}

/// A column of the grid.
#[derive(Clone, Debug)]
pub struct GridColumn {
    /// A name for the column that does not change, used to tell columns apart.
    pub key: SharedString,
    /// The heading.
    pub title: SharedString,
    /// The starting width in pixels. Worked out from the data if not given.
    pub width: Option<f32>,
    /// Stays in view at the left while the others scroll sideways.
    pub fixed: bool,
    /// Whether clicking the heading sorts by this column. True unless turned off.
    pub sortable: bool,
}

impl GridColumn {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), width: None, fixed: false, sortable: true }
    }

    pub fn width(mut self, pixels: f32) -> Self {
        self.width = Some(pixels);
        self
    }

    /// Keeps the column in view at the left. Fixed columns must come first.
    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }

    pub fn unsortable(mut self) -> Self {
        self.sortable = false;
        self
    }
}

/// What the user did in a grid. Rows are numbered as they were given to
/// [`DataGrid::set_data`], whatever order or filter is on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GridEvent {
    /// A row was chosen with a click or the arrow keys.
    RowSelected(usize),
    /// A row was double-clicked.
    RowActivated(usize),
}

/// How a grid is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

/// The data behind the grid, and which of it is showing.
pub struct Rows {
    columns: Vec<GridColumn>,
    /// Whether each column holds only numbers, and so lines up on the right.
    numeric: Vec<bool>,
    rows: Vec<Vec<Cell>>,
    /// The rows on screen, top to bottom, as positions in `rows`.
    order: Vec<usize>,
    sort: Option<(usize, SortOrder)>,
    /// What to search for, in lower case. Empty shows everything.
    filter: String,
    loading: bool,
}

impl Rows {
    fn arrange(&mut self) {
        let words: Vec<&str> = self.filter.split_whitespace().collect();
        let mut order: Vec<usize> = (0..self.rows.len())
            .filter(|&row| {
                // Every word must appear somewhere in the row.
                words.iter().all(|word| self.rows[row].iter().any(|cell| cell.text().to_lowercase().contains(word)))
            })
            .collect();
        if let Some((column, direction)) = self.sort {
            // Rows that tie keep the order they were given in.
            order.sort_by(|&a, &b| {
                let (a, b) = (self.rows[a].get(column), self.rows[b].get(column));
                let ordering = match (a, b) {
                    (Some(a), Some(b)) => a.order(b),
                    _ => Ordering::Equal,
                };
                if direction == SortOrder::Descending { ordering.reverse() } else { ordering }
            });
        }
        self.order = order;
    }

    fn cell(&self, view_row: usize, column: usize) -> Option<&Cell> {
        self.rows.get(*self.order.get(view_row)?)?.get(column)
    }

    /// A starting width that fits the heading and the first rows.
    fn natural_width(&self, column: usize) -> f32 {
        let heading = self.columns[column].title.chars().count();
        let widest = self.rows.iter().take(50).filter_map(|row| row.get(column)).map(|cell| cell.text().chars().count()).max();
        (heading.max(widest.unwrap_or(0)) as f32 * 8.0 + 36.0).clamp(72.0, 420.0)
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.order.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        let spec = &self.columns[index];
        let mut column = Column::new(spec.key.clone(), spec.title.clone()).width(px(spec.width.unwrap_or_else(|| self.natural_width(index))));
        if spec.sortable {
            column = match self.sort {
                Some((sorted, SortOrder::Ascending)) if sorted == index => column.ascending(),
                Some((sorted, SortOrder::Descending)) if sorted == index => column.descending(),
                _ => column.sortable(),
            };
        }
        if spec.fixed {
            column = column.fixed_left();
        }
        if self.numeric.get(index).copied().unwrap_or(false) {
            column = column.text_right();
        }
        column
    }

    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.sort = match sort {
            ColumnSort::Ascending => Some((column, SortOrder::Ascending)),
            ColumnSort::Descending => Some((column, SortOrder::Descending)),
            ColumnSort::Default => None,
        };
        self.arrange();
        cx.notify();
    }

    fn move_column(&mut self, from: usize, to: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if from >= self.columns.len() || to >= self.columns.len() {
            return;
        }
        let column = self.columns.remove(from);
        self.columns.insert(to, column);
        let numeric = self.numeric.remove(from);
        self.numeric.insert(to, numeric);
        for row in &mut self.rows {
            if from < row.len() && to < row.len() {
                let cell = row.remove(from);
                row.insert(to, cell);
            }
        }
        // The sorted column moved with the rest.
        if let Some((sorted, direction)) = self.sort {
            let moved = if sorted == from {
                to
            } else if from < sorted && sorted <= to {
                sorted - 1
            } else if to <= sorted && sorted < from {
                sorted + 1
            } else {
                sorted
            };
            self.sort = Some((moved, direction));
        }
        cx.notify();
    }

    fn render_td(&mut self, row: usize, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let cell = self.cell(row, column).cloned().unwrap_or(Cell::Null);
        div().truncate().when(cell == Cell::Null, |this| this.text_color(cx.theme().muted_foreground.opacity(0.6))).child(cell.text())
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        self.cell(row, column).map(Cell::text)
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        match self.cell(row, column) {
            Some(Cell::Null) | None => String::new(),
            Some(cell) => cell.text().to_string(),
        }
    }

    fn loading(&self, _: &App) -> bool {
        self.loading
    }
}

/// Runs a SQL query against a local database and returns its result ready
/// for [`DataGrid::set_data`]: a column per result column and a row per
/// result row. Binary values are shown as their size.
///
/// The SQL is run as given, so only pass text the user of this machine
/// wrote, or your own.
pub fn query(db: &forge_data::Database, sql: &str) -> anyhow::Result<(Vec<GridColumn>, Vec<Vec<Cell>>)> {
    use forge_data::rusqlite::types::ValueRef;
    db.with(|connection| {
        let mut statement = connection.prepare(sql)?;
        let columns: Vec<GridColumn> =
            statement.column_names().into_iter().enumerate().map(|(index, name)| GridColumn::new(format!("{index}:{name}"), name.to_owned())).collect();
        let mut rows = Vec::new();
        let mut results = statement.query([])?;
        while let Some(row) = results.next()? {
            let cells = (0..columns.len()).map(|column| {
                Ok(match row.get_ref(column)? {
                    ValueRef::Null => Cell::Null,
                    ValueRef::Integer(value) => Cell::Int(value),
                    ValueRef::Real(value) => Cell::Float(value),
                    ValueRef::Text(text) => Cell::Text(String::from_utf8_lossy(text).into_owned().into()),
                    ValueRef::Blob(bytes) => Cell::Text(format!("<{} bytes>", bytes.len()).into()),
                })
            });
            rows.push(cells.collect::<anyhow::Result<Vec<Cell>>>()?);
        }
        Ok((columns, rows))
    })
}

/// A sortable, searchable table of data. See the [module docs](self).
pub struct DataGrid {
    table: Entity<TableState<Rows>>,
    _subscription: Subscription,
}

impl EventEmitter<GridEvent> for DataGrid {}

impl DataGrid {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rows { columns: Vec::new(), numeric: Vec::new(), rows: Vec::new(), order: Vec::new(), sort: None, filter: String::new(), loading: false };
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        let subscription = cx.subscribe(&table, |_, table, event: &TableEvent, cx| {
            let original = |view_row: usize, cx: &App| table.read(cx).delegate().order.get(view_row).copied();
            match event {
                TableEvent::SelectRow(row) => {
                    if let Some(row) = original(*row, cx) {
                        cx.emit(GridEvent::RowSelected(row));
                    }
                }
                TableEvent::DoubleClickedRow(row) => {
                    if let Some(row) = original(*row, cx) {
                        cx.emit(GridEvent::RowActivated(row));
                    }
                }
                _ => {}
            }
        });
        Self { table, _subscription: subscription }
    }

    /// Replaces everything in the grid. Any sort and selection are dropped;
    /// the search is kept. Rows shorter than the columns are padded with
    /// empty cells.
    pub fn set_data(&mut self, columns: Vec<GridColumn>, mut rows: Vec<Vec<Cell>>, cx: &mut Context<Self>) {
        for row in &mut rows {
            row.resize(columns.len(), Cell::Null);
        }
        let numeric = (0..columns.len())
            .map(|column| {
                let mut values = rows.iter().map(|row| &row[column]).filter(|cell| **cell != Cell::Null).peekable();
                values.peek().is_some() && values.all(Cell::is_number)
            })
            .collect();
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.columns = columns;
            data.numeric = numeric;
            data.rows = rows;
            data.sort = None;
            data.loading = false;
            data.arrange();
            table.clear_selection(cx);
            // Columns are remembered by the table until told they changed.
            table.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Replaces the rows and keeps the columns, the sort and the search:
    /// what a view that refreshes on a timer wants. The selection is
    /// dropped, since the rows are new.
    pub fn set_rows(&mut self, mut rows: Vec<Vec<Cell>>, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            for row in &mut rows {
                row.resize(data.columns.len(), Cell::Null);
            }
            data.rows = rows;
            data.loading = false;
            data.arrange();
            table.clear_selection(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Shows only the rows that contain every word of `text`, in any
    /// column and any case. An empty search shows all rows.
    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let selected = self.selected(cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.filter = text.trim().to_lowercase();
            data.arrange();
            // Keep the chosen row chosen if it is still showing.
            let still_shown = selected.and_then(|row| table.delegate().order.iter().position(|&shown| shown == row));
            match still_shown {
                Some(view_row) => table.set_selected_row(view_row, cx),
                None => table.clear_selection(cx),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Sorts by a column, or returns to the order the rows were given in.
    pub fn sort_by(&mut self, sort: Option<(usize, SortOrder)>, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.sort = sort.filter(|(column, _)| *column < data.columns.len());
            data.arrange();
            // The headings show which column is sorted.
            table.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Shows a placeholder while data is on its way. Setting data clears it.
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().loading = loading;
            cx.notify();
        });
        cx.notify();
    }

    /// Chooses a row, numbered as it was given, and brings it into view.
    /// Does nothing if the row is hidden by the search.
    pub fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let shown = self.table.read(cx).delegate().order.iter().position(|&shown| shown == row);
        if let Some(view_row) = shown {
            self.table.update(cx, |table, cx| {
                table.set_selected_row(view_row, cx);
                table.scroll_to_row(view_row, cx);
            });
            // The table reports the selection, which becomes a `GridEvent`.
            cx.notify();
        }
    }

    /// The chosen row, numbered as it was given.
    pub fn selected(&self, cx: &App) -> Option<usize> {
        let table = self.table.read(cx);
        table.selected_row().and_then(|view_row| table.delegate().order.get(view_row).copied())
    }

    /// The cells of a row, numbered as it was given.
    pub fn row(&self, row: usize, cx: &App) -> Option<Vec<Cell>> {
        self.table.read(cx).delegate().rows.get(row).cloned()
    }

    /// The columns as they now stand, after any reordering by the user.
    pub fn columns(&self, cx: &App) -> Vec<GridColumn> {
        self.table.read(cx).delegate().columns.clone()
    }

    /// How many rows the grid holds.
    pub fn row_count(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().rows.len()
    }

    /// How many rows the search leaves showing.
    pub fn shown_count(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().order.len()
    }

    /// The rows on screen, top to bottom, each numbered as it was given.
    pub fn shown_rows(&self, cx: &App) -> Vec<usize> {
        self.table.read(cx).delegate().order.clone()
    }

    /// The rows on screen as CSV with a heading line, in the order shown.
    pub fn to_csv(&self, cx: &App) -> String {
        fn field(text: &str) -> String {
            if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_owned() }
        }
        let data = self.table.read(cx).delegate();
        let mut csv = data.columns.iter().map(|column| field(&column.title)).collect::<Vec<_>>().join(",");
        csv.push('\n');
        for &row in &data.order {
            let cells = data.rows[row].iter().map(|cell| match cell {
                Cell::Null => String::new(),
                cell => field(&cell.text()),
            });
            csv.push_str(&cells.collect::<Vec<_>>().join(","));
            csv.push('\n');
        }
        csv
    }
}

impl Render for DataGrid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (total, shown) = (self.row_count(cx), self.shown_count(cx));
        let count = if shown == total { format!("{total} rows") } else { format!("{shown} of {total} rows") };
        div()
            .v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(DataTable::new(&self.table).stripe(true).small()))
            .child(
                div()
                    .id("forge-grid-count")
                    .test_support()
                    .aria_label(count.clone())
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(count),
            )
    }
}
