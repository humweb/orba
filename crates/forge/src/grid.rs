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

use gpui_kit::component::input::{Input, InputEvent, InputState};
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
    /// Whether its cells can be edited when the grid is editable. True
    /// unless turned off.
    pub editable: bool,
}

impl GridColumn {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), width: None, fixed: false, sortable: true, editable: true }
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

    /// Keeps the column's cells from being edited, as for an id or a
    /// value worked out from others.
    pub fn read_only(mut self) -> Self {
        self.editable = false;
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
    /// The user changed a cell and confirmed it. The grid has not changed
    /// its data: save the change, then call [`DataGrid::set_cell`], or do
    /// nothing to leave the cell as it was.
    CellEdited(CellEdit),
}

/// A change the user made to one cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellEdit {
    /// The row, numbered as it was given.
    pub row: usize,
    /// The column's position now, after any reordering by the user.
    pub column: usize,
    /// The column's [`GridColumn::key`], which does not move.
    pub column_key: SharedString,
    /// What the user typed, exactly.
    pub text: String,
}

impl CellEdit {
    /// What was typed, as the kind of value the cell held before: a number
    /// where there was a number, true or false where there was one of
    /// those. Nothing typed into a cell that did not hold text is no value.
    pub fn value(&self, before: &Cell) -> Cell {
        let text = self.text.trim();
        match before {
            Cell::Text(_) => Cell::Text(self.text.clone().into()),
            _ if text.is_empty() || text.eq_ignore_ascii_case("null") => Cell::Null,
            Cell::Bool(_) if text.eq_ignore_ascii_case("true") || text == "1" => Cell::Bool(true),
            Cell::Bool(_) if text.eq_ignore_ascii_case("false") || text == "0" => Cell::Bool(false),
            Cell::Int(_) | Cell::Float(_) | Cell::Null => match (text.parse::<i64>(), text.parse::<f64>()) {
                (Ok(whole), _) => Cell::Int(whole),
                (_, Ok(float)) if float.is_finite() => Cell::Float(float),
                _ => Cell::Text(self.text.clone().into()),
            },
            _ => Cell::Text(self.text.clone().into()),
        }
    }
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
    /// Each row's cells as one lower-case string, made the first time a
    /// search needs it. Searching then reads text instead of building it.
    haystacks: Vec<String>,
    loading: bool,
    /// Whether cells can be edited by double-clicking them.
    editable: bool,
    /// The cell being edited, if one is.
    editing: Option<Editing>,
    /// Edits the user has confirmed, waiting for the grid to announce them.
    confirmed: Vec<CellEdit>,
}

struct Editing {
    /// The row, numbered as it was given.
    row: usize,
    column: usize,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// Keeps one cell's text from running into the next in a row's search text.
const CELL_BREAK: char = '\u{1f}';

/// A cell reduced to what sorting compares, worked out once per row
/// rather than on every comparison. The order is: nothing first, then
/// false and true, then numbers by size, then text without regard to case.
#[derive(PartialEq, PartialOrd)]
enum SortKey {
    Null,
    Bool(bool),
    Number(f64),
    Text(String, SharedString),
}

impl Eq for SortKey {}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            _ => self.partial_cmp(other).unwrap_or(Ordering::Equal),
        }
    }
}

impl SortKey {
    fn of(cell: Option<&Cell>) -> Self {
        match cell {
            None | Some(Cell::Null) => SortKey::Null,
            Some(Cell::Bool(value)) => SortKey::Bool(*value),
            Some(Cell::Int(value)) => SortKey::Number(*value as f64),
            Some(Cell::Float(value)) => SortKey::Number(*value),
            Some(Cell::Text(text)) => SortKey::Text(text.to_lowercase(), text.clone()),
        }
    }
}

impl Rows {
    /// Puts a text field in a cell, holding what the cell holds now.
    fn begin_edit(table: &mut TableState<Self>, row: usize, column: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let current = match table.delegate().rows.get(row).and_then(|cells| cells.get(column)) {
            // Nothing is edited as nothing, not as the word shown for it.
            Some(Cell::Null) | None => String::new(),
            Some(cell) => cell.text().to_string(),
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(current, window, cx);
            input.focus(window, cx);
        });
        let subscription = cx.subscribe(&input, |table, _, event: &InputEvent, cx| {
            // Enter confirms, and so does clicking or tabbing away.
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                Rows::confirm(table, cx);
            }
        });
        table.delegate_mut().editing = Some(Editing { row, column, input, _subscription: subscription });
        cx.notify();
    }

    /// Ends the edit under way, if there is one, keeping what was typed
    /// for the grid to announce. Safe to call when nothing is being edited,
    /// which matters because Enter also takes the focus away.
    fn confirm(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        let data = table.delegate_mut();
        let Some(editing) = data.editing.take() else { return };
        let text = editing.input.read(cx).value().to_string();
        let column_key = data.columns.get(editing.column).map(|column| column.key.clone()).unwrap_or_default();
        data.confirmed.push(CellEdit { row: editing.row, column: editing.column, column_key, text });
        cx.notify();
    }

    /// Forgets everything worked out from the rows, because they changed.
    fn rows_changed(&mut self) {
        // A cell being edited may no longer be where it was.
        self.editing = None;
        self.haystacks.clear();
        self.arrange();
    }

    fn matches(&self, row: usize, words: &[&str]) -> bool {
        words.iter().all(|word| self.haystacks[row].contains(word))
    }

    fn prepare_search(&mut self) {
        if self.haystacks.len() == self.rows.len() {
            return;
        }
        use std::fmt::Write as _;
        self.haystacks = self
            .rows
            .iter()
            .map(|row| {
                // Written straight into one string per row, with no
                // intermediate text for each cell.
                let mut text = String::with_capacity(row.len() * 12);
                for cell in row {
                    match cell {
                        Cell::Null => text.push_str("null"),
                        Cell::Bool(value) => text.push_str(if *value { "true" } else { "false" }),
                        Cell::Int(value) => drop(write!(text, "{value}")),
                        Cell::Float(value) => drop(write!(text, "{value}")),
                        Cell::Text(value) if value.is_ascii() => {
                            let start = text.len();
                            text.push_str(value);
                            text[start..].make_ascii_lowercase();
                        }
                        Cell::Text(value) => text.extend(value.chars().flat_map(char::to_lowercase)),
                    }
                    text.push(CELL_BREAK);
                }
                text
            })
            .collect();
    }

    /// Works out which rows show and in what order, from scratch.
    fn arrange(&mut self) {
        let filter = self.filter.clone();
        let words: Vec<&str> = filter.split_whitespace().collect();
        self.order = if words.is_empty() {
            (0..self.rows.len()).collect()
        } else {
            self.prepare_search();
            // Every word must appear somewhere in the row.
            (0..self.rows.len()).filter(|&row| self.matches(row, &words)).collect()
        };
        self.sort_shown();
    }

    /// Sorts the rows that are showing. Rows that tie keep the order they
    /// were given in.
    fn sort_shown(&mut self) {
        let Some((column, direction)) = self.sort else { return };
        let rows = &self.rows;
        // Both sorts are stable, and each key is worked out once.
        match direction {
            SortOrder::Ascending => self.order.sort_by_cached_key(|&row| SortKey::of(rows[row].get(column))),
            SortOrder::Descending => self.order.sort_by_cached_key(|&row| std::cmp::Reverse(SortKey::of(rows[row].get(column)))),
        }
    }

    /// Changes the search. Typing more of a word can only hide rows, so
    /// that case looks at the rows already showing and leaves their order.
    fn set_filter(&mut self, filter: String) {
        let narrows = !self.filter.is_empty() && filter.starts_with(self.filter.as_str());
        self.filter = filter;
        if !narrows {
            self.arrange();
            return;
        }
        self.prepare_search();
        let filter = self.filter.clone();
        let words: Vec<&str> = filter.split_whitespace().collect();
        let mut order = std::mem::take(&mut self.order);
        order.retain(|&row| self.matches(row, &words));
        self.order = order;
    }

    /// Applies a changed sort. Sorting needs the rows in the order given
    /// to break ties, which the search preserved, so only a sort that was
    /// already applied has to start over.
    fn resort(&mut self) {
        self.order.sort_unstable();
        self.sort_shown();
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
        self.resort();
        cx.notify();
    }

    fn move_column(&mut self, from: usize, to: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if from >= self.columns.len() || to >= self.columns.len() {
            return;
        }
        self.editing = None;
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
        // The search text was built in the old column order. It finds the
        // same rows either way, so it is left alone.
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
        let original = self.order.get(row).copied();
        if let (Some(editing), Some(original)) = (&self.editing, original)
            && editing.row == original
            && editing.column == column
        {
            return div()
                .id("forge-grid-editor")
                .w_full()
                // Escape gives up the edit. The text field turns the key into
                // its own action, which is caught here before it or the table
                // can act on it.
                .capture_action(cx.listener(|table, _: &gpui_kit::base::input::Escape, _, cx| {
                    table.delegate_mut().editing = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(Input::new(&editing.input).id("forge-grid-edit").xsmall())
                .into_any_element();
        }
        let cell = self.cell(row, column).cloned().unwrap_or(Cell::Null);
        let text = div().truncate().when(cell == Cell::Null, |this| this.text_color(cx.theme().muted_foreground.opacity(0.6))).child(cell.text());
        let can_edit = self.editable && self.columns.get(column).is_some_and(|column| column.editable);
        let Some(original) = original.filter(|_| can_edit) else { return text.into_any_element() };
        div()
            .id(("forge-grid-cell", original * 4096 + column))
            .test_support()
            .aria_label(cell.text())
            .w_full()
            // The first click chooses the row as usual; the second starts
            // the edit. Either one confirms an edit under way elsewhere.
            .on_click(cx.listener(move |table, event: &ClickEvent, window, cx| {
                Rows::confirm(table, cx);
                if event.click_count() == 2 {
                    Rows::begin_edit(table, original, column, window, cx);
                }
            }))
            .child(text)
            .into_any_element()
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

impl From<forge_db::Value> for Cell {
    fn from(value: forge_db::Value) -> Self {
        match value {
            forge_db::Value::Null => Cell::Null,
            forge_db::Value::Bool(value) => Cell::Bool(value),
            forge_db::Value::Int(value) => Cell::Int(value),
            forge_db::Value::Float(value) => Cell::Float(value),
            forge_db::Value::Text(text) => Cell::Text(text.into()),
            forge_db::Value::Bytes(length) => Cell::Text(format!("<{length} bytes>").into()),
        }
    }
}

impl From<&Cell> for forge_db::Value {
    fn from(cell: &Cell) -> Self {
        match cell {
            Cell::Null => forge_db::Value::Null,
            Cell::Bool(value) => forge_db::Value::Bool(*value),
            Cell::Int(value) => forge_db::Value::Int(*value),
            Cell::Float(value) => forge_db::Value::Float(*value),
            Cell::Text(text) => forge_db::Value::Text(text.to_string()),
        }
    }
}

/// Turns what a database returned into rows for a grid.
pub fn rows_from(rows: Vec<Vec<forge_db::Value>>) -> Vec<Vec<Cell>> {
    rows.into_iter().map(|row| row.into_iter().map(Cell::from).collect()).collect()
}

/// Turns a query's result, from any database, into columns and rows for
/// [`DataGrid::set_data`].
pub fn from_result(result: forge_db::QueryResult) -> (Vec<GridColumn>, Vec<Vec<Cell>>) {
    // Two result columns can share a name, so each key carries its position.
    let columns = result.columns.iter().enumerate().map(|(index, name)| GridColumn::new(format!("{index}:{name}"), name.clone())).collect();
    (columns, rows_from(result.rows))
}

/// A sortable, searchable table of data. See the [module docs](self).
pub struct DataGrid {
    table: Entity<TableState<Rows>>,
    _subscription: Subscription,
}

impl EventEmitter<GridEvent> for DataGrid {}

impl DataGrid {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rows { columns: Vec::new(), numeric: Vec::new(), rows: Vec::new(), order: Vec::new(), sort: None, filter: String::new(), haystacks: Vec::new(), loading: false, editable: false, editing: None, confirmed: Vec::new() };
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        // Confirmed edits are left by the table for the grid to announce.
        cx.observe(&table, |_, table, cx| {
            let confirmed = table.update(cx, |table, _| std::mem::take(&mut table.delegate_mut().confirmed));
            for edit in confirmed {
                // Typing nothing new is not an edit.
                let unchanged = table.read(cx).delegate().rows.get(edit.row).and_then(|cells| cells.get(edit.column)).is_some_and(|cell| match cell {
                    Cell::Null => edit.text.is_empty(),
                    cell => cell.text().as_ref() == edit.text,
                });
                if !unchanged {
                    cx.emit(GridEvent::CellEdited(edit));
                }
            }
        })
        .detach();
        let subscription = cx.subscribe(&table, |_, table, event: &TableEvent, cx| {
            let original = |view_row: usize, cx: &App| table.read(cx).delegate().order.get(view_row).copied();
            // Choosing another row, even by a read-only cell, also confirms
            // an edit under way.
            // The row being edited is excluded: the double-click that starts
            // an edit chooses that row too.
            if let TableEvent::SelectRow(row) = event {
                let chosen = original(*row, cx);
                let editing = table.read(cx).delegate().editing.as_ref().map(|editing| editing.row);
                if editing.is_some() && editing != chosen {
                    table.update(cx, |table, cx| Rows::confirm(table, cx));
                }
            }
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
            data.rows_changed();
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
            data.rows_changed();
            table.clear_selection(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Lets cells be edited: a double-click puts a text field in the cell,
    /// Enter or clicking away confirms, Escape gives up. Each confirmed
    /// change arrives as [`GridEvent::CellEdited`]. Columns marked
    /// [`read_only`](GridColumn::read_only) stay as they are.
    pub fn set_editable(&mut self, editable: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.editable = editable;
            data.editing = None;
            cx.notify();
        });
    }

    /// Starts editing a cell, as a double-click on it does. The row is
    /// numbered as it was given. Does nothing if the cell cannot be edited
    /// or is hidden by the search.
    pub fn edit_cell(&mut self, row: usize, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate();
            let allowed = data.editable && data.columns.get(column).is_some_and(|column| column.editable) && data.order.contains(&row);
            if allowed {
                Rows::begin_edit(table, row, column, window, cx);
            }
        });
    }

    /// Whether a cell is being edited.
    pub fn is_editing(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().editing.is_some()
    }

    /// Changes one cell, typically after saving a [`CellEdit`]. The row is
    /// numbered as it was given. The sort, the search and the selection
    /// are kept; the row moves if its new value sorts elsewhere.
    pub fn set_cell(&mut self, row: usize, column: usize, value: Cell, cx: &mut Context<Self>) {
        let selected = self.selected(cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            let Some(cell) = data.rows.get_mut(row).and_then(|cells| cells.get_mut(column)) else { return };
            *cell = value;
            data.rows_changed();
            match selected.and_then(|row| table.delegate().order.iter().position(|&shown| shown == row)) {
                Some(view_row) => table.set_selected_row(view_row, cx),
                None => table.clear_selection(cx),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Adds rows after those already there, keeping the sort, the search
    /// and the selection: for loading a large table a page at a time.
    pub fn append_rows(&mut self, mut rows: Vec<Vec<Cell>>, cx: &mut Context<Self>) {
        let selected = self.selected(cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            for row in &mut rows {
                row.resize(data.columns.len(), Cell::Null);
            }
            data.rows.extend(rows);
            data.rows_changed();
            // The chosen row may have moved under the sort.
            match selected.and_then(|row| table.delegate().order.iter().position(|&shown| shown == row)) {
                Some(view_row) => table.set_selected_row(view_row, cx),
                None => table.clear_selection(cx),
            }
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
            data.set_filter(text.trim().to_lowercase());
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
            data.resort();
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
