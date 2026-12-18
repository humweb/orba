//! A data grid for apps that are mostly tables: database clients, admin
//! consoles, cluster dashboards.
//!
//! Give it columns and rows and it does the rest: it draws only the rows on
//! screen, so a hundred thousand are as quick as ten; sorts when a header
//! is clicked; narrows to the rows matching a search; lets the user resize
//! and reorder columns; and reports which row was chosen.
//!
//! ```no_run
//! use orba::grid::{Cell, DataGrid, GridColumn, GridEvent};
//! use orba::kit::{AppContext as _, Context, Window};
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
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::calendar::{Calendar, CalendarEvent, CalendarState};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::time_field::{TimeField, TimeFieldEvent, TimeFieldState, TimePrecision};
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::base::ElementExt as _;
use gpui_kit::*;

actions!(
    orba_grid,
    [
        /// Start editing the current cell, or confirm the edit under way.
        EditCell,
        /// Move to the next cell, confirming any edit.
        NextCell,
        /// Move to the previous cell, confirming any edit.
        PrevCell,
        /// Empty the current cell.
        ClearCell,
        /// Add a row.
        AddRow,
        /// Duplicate the chosen row.
        DuplicateRow,
        /// Mark the chosen row to be removed.
        DeleteRow,
        /// Ask the app to save the pending changes.
        Save,
    ]
);

/// The key context a grid's shortcuts are bound in.
const KEYS: &str = "OrbaGrid";

/// Binds the grid's keys. [`Orba::run`](crate::Orba::run) calls this;
/// tests that press them call it themselves.
///
/// | Key | Does |
/// |---|---|
/// | Arrows | Move between cells |
/// | Enter, F2 | Edit the cell; Enter again confirms |
/// | Any character | Edit the cell, starting with that character |
/// | Space | Tick or clear a checkbox |
/// | Tab, Shift-Tab | Next and previous cell, confirming an edit |
/// | Escape | Give up an edit |
/// | Backspace, Delete | Empty the cell |
/// | Cmd-C, Cmd-X, Cmd-V | Copy, cut and paste the cell; copy the row if no cell is current |
/// | Cmd-Z, Cmd-Shift-Z | Undo and redo |
/// | Cmd-I, Cmd-D, Cmd-Backspace | Add, duplicate and remove a row |
/// | Cmd-S | Ask the app to save ([`GridEvent::SaveRequested`]) |
///
/// Cmd is Ctrl off macOS. Undo, redo and the row keys need the grid to be
/// [keeping changes](DataGrid::track_changes).
pub fn init(cx: &mut App) {
    use gpui_kit::base::input::{Cut, Paste, Redo, Undo};
    // Cmd on macOS, Ctrl elsewhere.
    #[cfg(target_os = "macos")]
    let [add, duplicate, remove, save, undo, redo, cut, paste] = ["cmd-i", "cmd-d", "cmd-backspace", "cmd-s", "cmd-z", "cmd-shift-z", "cmd-x", "cmd-v"];
    #[cfg(not(target_os = "macos"))]
    let [add, duplicate, remove, save, undo, redo, cut, paste] = ["ctrl-i", "ctrl-d", "ctrl-backspace", "ctrl-s", "ctrl-z", "ctrl-shift-z", "ctrl-x", "ctrl-v"];
    cx.bind_keys([
        KeyBinding::new("enter", EditCell, Some(KEYS)),
        KeyBinding::new("f2", EditCell, Some(KEYS)),
        KeyBinding::new("tab", NextCell, Some(KEYS)),
        KeyBinding::new("shift-tab", PrevCell, Some(KEYS)),
        KeyBinding::new("backspace", ClearCell, Some(KEYS)),
        KeyBinding::new("delete", ClearCell, Some(KEYS)),
        KeyBinding::new(add, AddRow, Some(KEYS)),
        KeyBinding::new(duplicate, DuplicateRow, Some(KEYS)),
        KeyBinding::new(remove, DeleteRow, Some(KEYS)),
        KeyBinding::new(save, Save, Some(KEYS)),
        // The same actions a text field and the Edit menu use, so the
        // menu's Undo and Paste reach a grid too. Copy is bound by the kit.
        KeyBinding::new(undo, Undo, Some(KEYS)),
        KeyBinding::new(redo, Redo, Some(KEYS)),
        KeyBinding::new(cut, Cut, Some(KEYS)),
        KeyBinding::new(paste, Paste, Some(KEYS)),
    ]);
}

/// One value in the grid.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// No value. Shown as a faint `NULL`.
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(SharedString),
    /// A short status ("Running", "Failed"), drawn as a pill in its tone.
    /// Sorted, searched and exported by its text; not edited in place.
    Status(SharedString, crate::ui::Tone),
    /// How full something is: a fraction from 0 to 1 drawn as a small bar,
    /// with text beside it ("35%", "1.2 / 4"). Sorted by the fraction,
    /// searched and exported by the text; not edited in place.
    Meter(f64, SharedString),
}

impl Cell {
    /// The cell as the user sees it.
    pub fn text(&self) -> SharedString {
        match self {
            Cell::Null => "NULL".into(),
            Cell::Bool(value) => if *value { "true" } else { "false" }.into(),
            Cell::Int(value) => value.to_string().into(),
            Cell::Float(value) => value.to_string().into(),
            Cell::Text(value) | Cell::Status(value, _) | Cell::Meter(_, value) => value.clone(),
        }
    }

    /// A fraction (0 to 1, clamped) shown as a bar with `text` beside it.
    pub fn meter(fraction: f64, text: impl Into<SharedString>) -> Self {
        Cell::Meter(if fraction.is_nan() { 0.0 } else { fraction.clamp(0.0, 1.0) }, text.into())
    }

    /// A status shown as a pill in `tone`.
    pub fn status(text: impl Into<SharedString>, tone: crate::ui::Tone) -> Self {
        Cell::Status(text.into(), tone)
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

/// What a column holds, which decides how its cells are edited.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CellKind {
    /// Not said. Edited as text, and what is typed becomes the kind of
    /// value the cell held before.
    #[default]
    Auto,
    /// Text, kept exactly as typed.
    Text,
    /// A whole number. Only digits and a sign can be typed.
    Integer,
    /// A number that may have a fractional part.
    Decimal,
    /// True or false, shown and changed as a checkbox.
    Bool,
    /// A date, written `2026-11-27`, typed or picked from a calendar.
    Date,
    /// A time of day, written `14:30:00`.
    Time,
    /// A date and a time, written `2026-11-27 14:30:00`.
    DateTime,
    /// One of a fixed list, picked from it.
    Choice(Vec<SharedString>),
    /// A moment, held as a whole number of seconds since 1970, shown as how
    /// old it is (`45s`, `5m12s`, `2d4h`, as [`format::age`](crate::format::age)
    /// writes it) and kept current while the grid is on screen. Sorting
    /// ascending puts the youngest first; the order never changes as time
    /// passes. Not edited.
    Age,
}

impl CellKind {
    /// Reads what was typed as a value of this kind, or `None` if it is
    /// not one. `before` is what the cell held, which [`Auto`](Self::Auto)
    /// goes by. Typing nothing means no value, except in text.
    pub fn read(&self, text: &str, before: &Cell) -> Option<Cell> {
        let trimmed = text.trim();
        Some(match self {
            CellKind::Auto => return Some(like_before(text, before)),
            CellKind::Text | CellKind::Choice(_) => Cell::Text(text.to_owned().into()),
            _ if trimmed.is_empty() => Cell::Null,
            CellKind::Integer | CellKind::Age => match trimmed.parse::<i64>() {
                Ok(whole) => Cell::Int(whole),
                // Too long for the machine's whole numbers, but a database may hold it.
                Err(_) if trimmed.trim_start_matches(['-', '+']).chars().all(|c| c.is_ascii_digit()) && trimmed.len() > 1 => Cell::Text(trimmed.to_owned().into()),
                Err(_) => return None,
            },
            CellKind::Decimal => {
                if !trimmed.parse::<f64>().is_ok_and(f64::is_finite) {
                    return None;
                }
                // Kept as written when a float would lose digits.
                orba_db::number(trimmed).into()
            }
            CellKind::Bool => match trimmed.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Cell::Bool(true),
                "false" | "0" | "no" => Cell::Bool(false),
                _ => return None,
            },
            CellKind::Date => Cell::Text(trimmed.parse::<jiff::civil::Date>().ok()?.to_string().into()),
            CellKind::Time => {
                trimmed.parse::<jiff::civil::Time>().ok()?;
                Cell::Text(trimmed.to_owned().into())
            }
            CellKind::DateTime => {
                // The date must be one; what follows it is left for whatever
                // stores it to read, since they differ on zones and fractions.
                trimmed.get(..10)?.parse::<jiff::civil::Date>().ok()?;
                Cell::Text(trimmed.to_owned().into())
            }
        })
    }

    /// Whether `text` could be the start of a value of this kind, used
    /// to refuse keys that could not belong.
    fn allows(&self, text: &str) -> bool {
        let digits_after_sign = |text: &str| text.strip_prefix(['-', '+']).unwrap_or(text).chars().all(|c| c.is_ascii_digit() || c == '.');
        match self {
            CellKind::Integer => digits_after_sign(text) && !text.contains('.'),
            CellKind::Decimal => digits_after_sign(text) && text.matches('.').count() <= 1,
            CellKind::Date => text.chars().all(|c| c.is_ascii_digit() || c == '-'),
            CellKind::DateTime => text.chars().all(|c| c.is_ascii_digit() || "-: .T+Z".contains(c)),
            _ => true,
        }
    }
}

/// What was typed, as the kind of value the cell held before: a number
/// where there was a number, true or false where there was one of those.
/// Nothing typed into a cell that did not hold text is no value.
fn like_before(typed: &str, before: &Cell) -> Cell {
    let text = typed.trim();
    match before {
        Cell::Text(_) => Cell::Text(typed.to_owned().into()),
        _ if text.is_empty() || text.eq_ignore_ascii_case("null") => Cell::Null,
        Cell::Bool(_) if text.eq_ignore_ascii_case("true") || text == "1" => Cell::Bool(true),
        Cell::Bool(_) if text.eq_ignore_ascii_case("false") || text == "0" => Cell::Bool(false),
        Cell::Int(_) | Cell::Float(_) | Cell::Null => match (text.parse::<i64>(), text.parse::<f64>()) {
            (Ok(whole), _) => Cell::Int(whole),
            (_, Ok(float)) if float.is_finite() => Cell::Float(float),
            _ => Cell::Text(typed.to_owned().into()),
        },
        _ => Cell::Text(typed.to_owned().into()),
    }
}

/// A column of the grid.
#[derive(Clone, Debug)]
#[non_exhaustive]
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
    /// Whether the user can drag (or double-click) its edge to change its width.
    pub resizable: bool,
    /// Whether its cells can be edited when the grid is editable. True
    /// unless turned off.
    pub editable: bool,
    /// What the column holds, which decides how its cells are edited.
    pub kind: CellKind,
    /// Whether a cell may hold no value. When it may, the editor offers
    /// a way to say so.
    pub nullable: bool,
    /// Whether whatever stores the rows fills this column in itself, as
    /// with an id it numbers. A duplicated row leaves such a column empty.
    pub generated: bool,
    /// How a cell with no value reads. `NULL` unless given, as a database
    /// would say it.
    pub empty_text: Option<SharedString>,
    /// The column is left out while the grid is narrower than this many
    /// pixels: a list beside a side pane drops what matters least rather
    /// than squeezing everything.
    pub hide_below: Option<f32>,
}

impl GridColumn {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), width: None, fixed: false, sortable: true, resizable: true, editable: true, kind: CellKind::Auto, nullable: false, generated: false, empty_text: None, hide_below: None }
    }

    /// Says what the column holds, and so how its cells are edited.
    pub fn kind(mut self, kind: CellKind) -> Self {
        self.kind = kind;
        self
    }

    /// Lets the column's cells be set to no value.
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// Marks the column as filled in by whatever stores the rows.
    pub fn generated(mut self) -> Self {
        self.generated = true;
        self
    }

    /// How a cell with no value reads in this column: `""` for nothing at
    /// all, `"—"`, `"None"`. Searching and copying still see no value.
    /// Leaves the column out while the grid is narrower than `pixels`.
    pub fn hide_below(mut self, pixels: f32) -> Self {
        self.hide_below = Some(pixels);
        self
    }

    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = Some(text.into());
        self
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

    /// Keeps the column at its width: an icon column, say, that dragging
    /// or fitting to its heading would only widen.
    pub fn not_resizable(mut self) -> Self {
        self.resizable = false;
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
#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent {
    /// A row was chosen with a click or the arrow keys.
    RowSelected(usize),
    /// A row was double-clicked.
    RowActivated(usize),
    /// The user changed a cell and confirmed it. The grid has not changed
    /// its data: save the change, then call [`DataGrid::set_cell`], or do
    /// nothing to leave the cell as it was. Not sent while the grid is
    /// [keeping changes itself](DataGrid::track_changes).
    CellEdited(CellEdit),
    /// The changes the grid is keeping are no longer what they were:
    /// something was edited, added, removed, undone or redone. Ask for
    /// them with [`DataGrid::changes`].
    Changed,
    /// The user pressed the key for saving while the grid is keeping changes.
    SaveRequested,
}

/// The row a menu was opened on, as given to [`DataGrid::set_row_menu`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MenuRow {
    /// The row, numbered as it was given (whatever the sort or search).
    pub row: usize,
    /// Its key, if the rows were given with keys.
    pub key: Option<SharedString>,
    /// Its cells.
    pub cells: Vec<Cell>,
}

/// Columns this wide or narrower keep their width when a grid narrows its
/// columns to fit.
const NARROW_COLUMN: f32 = 80.0;

/// Builds the items an app adds to a row's right-click menu.
type RowMenu = Rc<dyn Fn(&MenuRow, PopupMenu, &mut Window, &mut App) -> PopupMenu>;

/// A change the user made to one cell.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CellEdit {
    /// The row, numbered as it was given.
    pub row: usize,
    /// The column's position now, after any reordering by the user.
    pub column: usize,
    /// The column's [`GridColumn::key`], which does not move.
    pub column_key: SharedString,
    /// The new value, of the kind the column holds.
    pub value: Cell,
}

impl CellEdit {
    /// An edit of one cell, as the grid reports it; for tests that check
    /// what was reported.
    pub fn new(row: usize, column: usize, column_key: impl Into<SharedString>, value: Cell) -> Self {
        Self { row, column, column_key: column_key.into(), value }
    }
}

/// One row's worth of the changes a grid is keeping. See
/// [`DataGrid::track_changes`].
#[derive(Clone, Debug, PartialEq)]
pub enum RowChange {
    /// A row was added. `cells` is all of it.
    Insert { row: usize, cells: Vec<Cell> },
    /// Cells of a row were changed. `before` is the whole row as it was,
    /// which is how to find it wherever it is stored; `cells` is each
    /// changed column's position and new value.
    Update { row: usize, before: Vec<Cell>, cells: Vec<(usize, Cell)> },
    /// A row was removed. `before` is the row as it was.
    Delete { row: usize, before: Vec<Cell> },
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
    /// Each row's key, when the rows were given with keys (see
    /// [`DataGrid::upsert_rows`]); empty otherwise.
    keys: Vec<SharedString>,
    /// Where each key's row is in `rows`.
    by_key: HashMap<SharedString, usize>,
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
    /// What has happened that the grid has yet to announce.
    outbox: Vec<Outgoing>,
    /// Whether changes are applied here and kept, rather than announced
    /// one at a time for the app to apply.
    tracking: bool,
    /// What has been done to each row that was touched while tracking.
    /// Rows that were not touched are not in it, so it stays small.
    states: HashMap<usize, RowState>,
    /// What to do to take back each thing done, latest last; and what to
    /// do to bring back each thing taken back.
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The cell the keyboard acts on: a row, numbered as it was given,
    /// and a column. Its row is the chosen row.
    cursor: Option<(usize, usize)>,
    /// Set when an edit ends by the keyboard or a pick, so that the
    /// grid takes the keyboard back and the next key works.
    refocus: bool,
    /// What the app adds to a row's right-click menu.
    row_menu: Option<RowMenu>,
    /// The columns on screen, left to right, as places in `columns`: all
    /// of them, but those the grid is too narrow for.
    shown: Vec<usize>,
    /// How wide the grid was when last drawn.
    width: f32,
    /// Whether the columns are narrowed together to fit the grid's width.
    fit_width: bool,
    /// How much they are narrowed by: 1 for not at all.
    scale: f32,
    /// Set while keyed rows put the chosen row back where it moved to:
    /// the same row stays chosen, so nothing is announced.
    reselecting: bool,
}

enum Outgoing {
    Edit(CellEdit),
    Changed,
}

#[derive(Default)]
struct RowState {
    /// Added here, and not among the rows that were given.
    inserted: bool,
    /// Marked to be removed. Still shown, struck out.
    deleted: bool,
    /// An added row whose adding was undone. Kept so that its number and
    /// everyone else's stay put, but never shown.
    gone: bool,
    /// The row as it was given, kept from the first time it is edited.
    original: Option<Vec<Cell>>,
}

/// One change to the rows, small enough to apply and to reverse.
enum Step {
    Edit { row: usize, column: usize, value: Cell },
    Deleted { row: usize, deleted: bool },
    Gone { row: usize, gone: bool },
}

struct Editing {
    /// The row, numbered as it was given.
    row: usize,
    column: usize,
    editor: Editor,
    /// Where the cell is in the window, so a click can be told as being
    /// on it or elsewhere.
    bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

enum Editor {
    /// A field to type in: text and numbers.
    Text(Entity<InputState>),
    /// A field to type in with a calendar under it.
    Date { input: Entity<InputState>, calendar: Entity<CalendarState> },
    /// Hours, minutes and seconds, each stepped or typed. The field
    /// always shows some time, so whether the user set one is told by
    /// its having been `touched` or no longer showing what it `began` with.
    Time { field: Entity<TimeFieldState>, touched: bool, began: jiff::civil::Time },
    /// A list to pick from, with the entry the arrow keys are on.
    Choice { options: Vec<Cell>, focus: FocusHandle, highlighted: usize },
}

/// Keeps one cell's text from running into the next in a row's search text.
const CELL_BREAK: char = '\u{1f}';

/// A row's cells as one lower-case string for searching, written straight
/// into one string with no intermediate text for each cell.
fn haystack(row: &[Cell]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(row.len() * 12);
    for cell in row {
        match cell {
            Cell::Null => text.push_str("null"),
            Cell::Bool(value) => text.push_str(if *value { "true" } else { "false" }),
            Cell::Int(value) => drop(write!(text, "{value}")),
            Cell::Float(value) => drop(write!(text, "{value}")),
            Cell::Text(value) | Cell::Status(value, _) | Cell::Meter(_, value) if value.is_ascii() => {
                let start = text.len();
                text.push_str(value);
                text[start..].make_ascii_lowercase();
            }
            Cell::Text(value) | Cell::Status(value, _) | Cell::Meter(_, value) => text.extend(value.chars().flat_map(char::to_lowercase)),
        }
        text.push(CELL_BREAK);
    }
    text
}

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
            Some(Cell::Text(text) | Cell::Status(text, _)) => SortKey::Text(text.to_lowercase(), text.clone()),
            Some(Cell::Meter(fraction, _)) => SortKey::Number(*fraction),
        }
    }
}

impl Rows {
    fn can_edit(&self, row: usize, column: usize) -> bool {
        self.editable
            && self.columns.get(column).is_some_and(|column| column.editable && column.kind != CellKind::Age)
            && !self.states.get(&row).is_some_and(|state| state.deleted || state.gone)
            // A status is the app's to set, not the user's.
            && !matches!(self.rows.get(row).and_then(|cells| cells.get(column)), Some(Cell::Status(..) | Cell::Meter(..)))
    }

    /// Puts an editor in a cell, of the sort its column calls for,
    /// holding what the cell holds now.
    fn begin_edit(table: &mut TableState<Self>, row: usize, column: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        Rows::confirm(table, cx);
        let data = table.delegate();
        let Some(spec) = data.columns.get(column) else { return };
        let (kind, nullable) = (spec.kind.clone(), spec.nullable);
        let cell = data.rows.get(row).and_then(|cells| cells.get(column)).cloned().unwrap_or(Cell::Null);
        // Nothing is edited as nothing, not as the word shown for it.
        let current = if cell == Cell::Null { String::new() } else { cell.text().to_string() };
        let mut subscriptions = Vec::new();
        let editor = match kind {
            CellKind::Bool => {
                // There is nothing to open: the cell is its own switch.
                let next = next_bool(&cell, nullable);
                table.delegate_mut().record_edit(row, column, next);
                cx.notify();
                return;
            }
            CellKind::Choice(choices) => {
                let mut options: Vec<Cell> = choices.into_iter().map(Cell::Text).collect();
                if nullable {
                    options.push(Cell::Null);
                }
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let highlighted = options.iter().position(|option| *option == cell).unwrap_or(0);
                Editor::Choice { options, focus, highlighted }
            }
            CellKind::Time => {
                let field = cx.new(|cx| TimeFieldState::new(window, cx).precision(TimePrecision::Second));
                field.update(cx, |field, cx| {
                    if let Ok(time) = current.trim().parse::<jiff::civil::Time>() {
                        field.set_time(time, window, cx);
                    }
                    field.focus(window, cx);
                });
                subscriptions.push(cx.subscribe(&field, |table, _, _: &TimeFieldEvent, _| {
                    if let Some(Editing { editor: Editor::Time { touched, .. }, .. }) = &mut table.delegate_mut().editing {
                        *touched = true;
                    }
                }));
                let began = field.read(cx).time();
                Editor::Time { field, touched: false, began }
            }
            kind => {
                let typing = kind.clone();
                let input = cx.new(|cx| InputState::new(window, cx).validate(move |text, _| typing.allows(text)));
                input.update(cx, |input, cx| {
                    input.set_value(current.clone(), window, cx);
                    input.focus(window, cx);
                });
                let with_calendar = matches!(kind, CellKind::Date | CellKind::DateTime);
                subscriptions.push(cx.subscribe(&input, move |table, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => Rows::accept(table, cx),
                    // Clicking or tabbing away confirms too. Under a calendar
                    // the field loses the focus to it, which is not leaving.
                    InputEvent::Blur if !with_calendar => Rows::confirm(table, cx),
                    _ => {}
                }));
                if with_calendar {
                    let with_time = kind == CellKind::DateTime;
                    let calendar = cx.new(|cx| CalendarState::new(window, cx));
                    if let Some(date) = current.get(..10).and_then(|date| date.parse::<jiff::civil::Date>().ok()) {
                        calendar.update(cx, |calendar, cx| calendar.set_date(date, window, cx));
                    }
                    subscriptions.push(cx.subscribe_in(&calendar, window, move |table, _, event: &CalendarEvent, window, cx| {
                        let CalendarEvent::Selected(date) = event;
                        let Some(date) = date.start() else { return };
                        if !with_time {
                            // Picking the day is the whole answer.
                            Rows::finish_here(table, Some(Cell::Text(date.to_string().into())), cx);
                            return;
                        }
                        // The day changes and the time stays; Enter confirms.
                        if let Some(Editing { editor: Editor::Date { input, .. }, .. }) = &table.delegate().editing {
                            let input = input.clone();
                            input.update(cx, |input, cx| {
                                let typed = input.value();
                                let time = typed.get(10..).map(str::trim).filter(|time| !time.is_empty()).unwrap_or("00:00:00");
                                input.set_value(format!("{date} {time}"), window, cx);
                                input.focus(window, cx);
                            });
                        }
                    }));
                    Editor::Date { input, calendar }
                } else {
                    Editor::Text(input)
                }
            }
        };
        table.delegate_mut().editing = Some(Editing { row, column, editor, bounds: Rc::default(), _subscriptions: subscriptions });
        cx.notify();
    }

    /// Ends the edit under way, if there is one, keeping what was entered.
    /// Safe to call when nothing is being edited, which matters because
    /// Enter also takes the focus away. What was entered is dropped if it
    /// is not a value of the column's kind.
    fn confirm(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        let data = table.delegate();
        let Some(editing) = &data.editing else { return };
        let before = data.rows.get(editing.row).and_then(|cells| cells.get(editing.column)).cloned().unwrap_or(Cell::Null);
        let kind = data.columns.get(editing.column).map(|column| column.kind.clone()).unwrap_or_default();
        let value = match &editing.editor {
            Editor::Text(input) | Editor::Date { input, .. } => kind.read(&input.read(cx).value(), &before),
            Editor::Time { field, touched, began } => {
                let time = field.read(cx).time();
                (*touched || time != *began).then(|| Cell::Text(time.strftime("%H:%M:%S").to_string().into()))
            }
            // Leaving a list without picking from it changes nothing.
            Editor::Choice { .. } => None,
        };
        Rows::finish(table, value, cx);
    }

    /// Ends the edit under way as [`finish`](Self::finish) does, and has
    /// the grid take the keyboard back. For edits ended by a key or a pick,
    /// not by clicking somewhere else, which has its own claim on the focus.
    fn finish_here(table: &mut TableState<Self>, value: Option<Cell>, cx: &mut Context<TableState<Self>>) {
        if table.delegate().editing.is_some() {
            table.delegate_mut().refocus = true;
        }
        Rows::finish(table, value, cx);
    }

    /// What emptying a cell leaves in it: no value where that is allowed
    /// or the column is not text, and empty text otherwise.
    fn cleared(&self, column: usize) -> Cell {
        match self.columns.get(column) {
            Some(spec) if !spec.nullable && matches!(spec.kind, CellKind::Text | CellKind::Auto) => Cell::Text("".into()),
            _ => Cell::Null,
        }
    }

    /// Reads pasted text as a value for a column, if it is one.
    fn pasted(&self, row: usize, column: usize, text: &str) -> Option<Cell> {
        let spec = self.columns.get(column)?;
        let before = self.rows.get(row)?.get(column)?;
        match &spec.kind {
            CellKind::Choice(_) if text.is_empty() => spec.nullable.then_some(Cell::Null),
            CellKind::Choice(choices) => choices.iter().find(|choice| choice.as_ref() == text).map(|choice| Cell::Text(choice.clone())),
            kind => kind.read(text, before),
        }
    }

    /// Ends the edit under way with a value, or with `None` to give it up.
    fn finish(table: &mut TableState<Self>, value: Option<Cell>, cx: &mut Context<TableState<Self>>) {
        let data = table.delegate_mut();
        let Some(editing) = data.editing.take() else { return };
        if let Some(value) = value {
            data.record_edit(editing.row, editing.column, value);
        }
        cx.notify();
    }

    /// Takes a confirmed change to a cell: applied here and remembered if
    /// changes are being kept, announced for the app to apply if not.
    fn record_edit(&mut self, row: usize, column: usize, value: Cell) {
        // Entering what was already there is not a change.
        if self.rows.get(row).and_then(|cells| cells.get(column)).is_none_or(|cell| *cell == value) {
            return;
        }
        if self.tracking {
            self.perform(Step::Edit { row, column, value });
        } else {
            let column_key = self.columns[column].key.clone();
            self.outbox.push(Outgoing::Edit(CellEdit { row, column, column_key, value }));
        }
    }

    /// Does something new: it can be undone, and what was undone before
    /// it can no longer be redone.
    fn perform(&mut self, step: Step) {
        let reverse = self.apply(step);
        self.undo.push(reverse);
        self.redo.clear();
        self.outbox.push(Outgoing::Changed);
    }

    /// Applies a step and returns the step that reverses it.
    fn apply(&mut self, step: Step) -> Step {
        match step {
            Step::Edit { row, column, value } => {
                let state = self.states.entry(row).or_default();
                if !state.inserted && state.original.is_none() {
                    state.original = Some(self.rows[row].clone());
                }
                let before = std::mem::replace(&mut self.rows[row][column], value);
                // The row reads differently now. It stays where it is on
                // screen until the next sort or search.
                self.haystacks.clear();
                Step::Edit { row, column, value: before }
            }
            Step::Deleted { row, deleted } => {
                let state = self.states.entry(row).or_default();
                Step::Deleted { row, deleted: std::mem::replace(&mut state.deleted, deleted) }
            }
            Step::Gone { row, gone } => {
                let state = self.states.entry(row).or_default();
                let was = std::mem::replace(&mut state.gone, gone);
                self.order.retain(|&shown| shown != row);
                if !gone {
                    self.order.push(row);
                }
                Step::Gone { row, gone: was }
            }
        }
    }

    /// Adds a row at the bottom, where it stays whatever the sort or search.
    fn add_row(&mut self, mut cells: Vec<Cell>) -> usize {
        cells.resize(self.columns.len(), Cell::Null);
        let row = self.rows.len();
        self.rows.push(cells);
        self.states.insert(row, RowState { inserted: true, gone: true, ..RowState::default() });
        self.perform(Step::Gone { row, gone: false });
        row
    }

    fn duplicate_row(&mut self, row: usize) -> Option<usize> {
        let mut cells = self.rows.get(row)?.clone();
        for (cell, column) in cells.iter_mut().zip(&self.columns) {
            if column.generated {
                *cell = Cell::Null;
            }
        }
        Some(self.add_row(cells))
    }

    /// Marks a row to be removed, or takes the mark off. A row that was
    /// added here simply goes.
    fn mark_deleted(&mut self, row: usize, deleted: bool) {
        if row >= self.rows.len() {
            return;
        }
        match self.states.get(&row) {
            Some(state) if state.gone || state.deleted == deleted => {}
            Some(state) if state.inserted => self.perform(Step::Gone { row, gone: true }),
            _ => self.perform(Step::Deleted { row, deleted }),
        }
    }

    fn step_back(&mut self) -> bool {
        self.editing = None;
        let Some(step) = self.undo.pop() else { return false };
        let reverse = self.apply(step);
        self.redo.push(reverse);
        self.outbox.push(Outgoing::Changed);
        true
    }

    fn step_forward(&mut self) -> bool {
        self.editing = None;
        let Some(step) = self.redo.pop() else { return false };
        let reverse = self.apply(step);
        self.undo.push(reverse);
        self.outbox.push(Outgoing::Changed);
        true
    }

    /// The changes being kept, as what they come to for each row: a row
    /// edited back to what it was is not among them.
    fn changes(&self) -> Vec<RowChange> {
        let mut touched: Vec<(&usize, &RowState)> = self.states.iter().filter(|(_, state)| !state.gone).collect();
        touched.sort_by_key(|(row, _)| **row);
        let (mut deletes, mut updates, mut inserts) = (Vec::new(), Vec::new(), Vec::new());
        for (&row, state) in touched {
            let cells = &self.rows[row];
            if state.inserted {
                inserts.push(RowChange::Insert { row, cells: cells.clone() });
            } else if state.deleted {
                deletes.push(RowChange::Delete { row, before: state.original.clone().unwrap_or_else(|| cells.clone()) });
            } else if let Some(before) = &state.original {
                let changed: Vec<(usize, Cell)> = cells.iter().enumerate().filter(|(column, cell)| before.get(*column) != Some(cell)).map(|(column, cell)| (column, cell.clone())).collect();
                if !changed.is_empty() {
                    updates.push(RowChange::Update { row, before: before.clone(), cells: changed });
                }
            }
        }
        // Removals go first so that a row added in place of one removed
        // does not collide with it.
        deletes.into_iter().chain(updates).chain(inserts).collect()
    }

    /// Ends the keeping of changes, either making them the rows' new
    /// state or putting the rows back as they were given.
    fn settle(&mut self, keep: bool) {
        let states = std::mem::take(&mut self.states);
        let mut index = 0;
        self.rows.retain_mut(|cells| {
            let row = index;
            index += 1;
            let Some(state) = states.get(&row) else { return true };
            if keep {
                !state.deleted && !state.gone
            } else {
                if let Some(original) = &state.original {
                    *cells = original.clone();
                }
                !state.inserted
            }
        });
        self.undo.clear();
        self.redo.clear();
        self.cursor = None;
        self.outbox.push(Outgoing::Changed);
        self.rows_changed();
    }

    /// Drops the changes being kept without putting anything back, for
    /// when the rows themselves are replaced.
    fn forget_changes(&mut self) {
        self.cursor = None;
        if !self.states.is_empty() || !self.undo.is_empty() || !self.redo.is_empty() {
            self.states.clear();
            self.undo.clear();
            self.redo.clear();
            self.outbox.push(Outgoing::Changed);
        }
    }

    /// Forgets the rows' keys: rows given without keys replaced them.
    fn forget_keys(&mut self) {
        self.keys.clear();
        self.by_key.clear();
    }

    /// Adds or replaces rows by key. Search text already worked out is
    /// kept up to date rather than worked out again for every row.
    fn upsert(&mut self, rows: Vec<(SharedString, Vec<Cell>)>) {
        if self.keys.len() != self.rows.len() {
            // Rows given without keys are replaced by keyed ones.
            self.rows.clear();
            self.haystacks.clear();
            self.forget_keys();
        }
        let searchable = self.haystacks.len() == self.rows.len();
        for (key, mut cells) in rows {
            cells.resize(self.columns.len(), Cell::Null);
            match self.by_key.get(&key) {
                Some(&row) => {
                    if searchable {
                        self.haystacks[row] = haystack(&cells);
                    }
                    self.rows[row] = cells;
                }
                None => {
                    if searchable {
                        self.haystacks.push(haystack(&cells));
                    }
                    self.by_key.insert(key.clone(), self.rows.len());
                    self.keys.push(key);
                    self.rows.push(cells);
                }
            }
        }
        self.editing = None;
        self.arrange();
    }

    /// Removes rows by key; keys not in the grid are passed over. The rows
    /// after a removed one move up a number, keeping their order.
    fn remove(&mut self, keys: &[SharedString]) {
        let gone: HashSet<usize> = keys.iter().filter_map(|key| self.by_key.get(key).copied()).collect();
        if gone.is_empty() {
            return;
        }
        let searchable = self.haystacks.len() == self.rows.len();
        let mut row = 0;
        self.rows.retain(|_| (!gone.contains(&row), row += 1).0);
        row = 0;
        self.keys.retain(|_| (!gone.contains(&row), row += 1).0);
        if searchable {
            row = 0;
            self.haystacks.retain(|_| (!gone.contains(&row), row += 1).0);
        }
        self.by_key = self.keys.iter().enumerate().map(|(row, key)| (key.clone(), row)).collect();
        self.editing = None;
        self.arrange();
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
        self.haystacks = self.rows.iter().map(|row| haystack(row)).collect();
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
        if self.states.is_empty() {
            self.sort_shown();
            return;
        }
        // Rows added here stay at the bottom, in view whatever the search,
        // so that what is about to be saved can always be seen.
        let states = &self.states;
        self.order.retain(|row| !states.get(row).is_some_and(|state| state.inserted));
        self.sort_shown();
        let mut added: Vec<usize> = self.states.iter().filter(|(_, state)| state.inserted && !state.gone).map(|(&row, _)| row).collect();
        added.sort_unstable();
        self.order.extend(added);
    }

    /// Sorts the rows that are showing. Rows that tie keep the order they
    /// were given in.
    fn sort_shown(&mut self) {
        let Some((column, mut direction)) = self.sort else { return };
        // An age column holds moments: the youngest is the latest moment.
        if self.columns.get(column).is_some_and(|spec| spec.kind == CellKind::Age) {
            direction = match direction {
                SortOrder::Ascending => SortOrder::Descending,
                SortOrder::Descending => SortOrder::Ascending,
            };
        }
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
        let narrows = !self.filter.is_empty() && filter.starts_with(self.filter.as_str()) && self.states.is_empty();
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
        if !self.states.is_empty() {
            return self.arrange();
        }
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

/// Whether a cell counts as true: databases without a true-or-false
/// type keep it as 1 and 0.
fn is_true(cell: &Cell) -> bool {
    match cell {
        Cell::Bool(value) => *value,
        Cell::Int(value) => *value != 0,
        Cell::Text(text) => matches!(text.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "t"),
        _ => false,
    }
}

/// What a click on a true-or-false cell changes it to: no value becomes
/// true, true becomes false, and false becomes true again, or no value
/// where that is allowed. The answer is the same kind the cell held.
fn next_bool(cell: &Cell, nullable: bool) -> Cell {
    let next = match cell {
        Cell::Null => Some(true),
        cell if is_true(cell) => Some(false),
        _ if nullable => None,
        _ => Some(true),
    };
    match (next, cell) {
        (None, _) => Cell::Null,
        (Some(value), Cell::Int(_)) => Cell::Int(value.into()),
        (Some(value), _) => Cell::Bool(value),
    }
}

impl Rows {
    /// Moves the highlight in a list of choices.
    fn move_highlight(table: &mut TableState<Self>, down: bool, cx: &mut Context<TableState<Self>>) {
        if let Some(Editing { editor: Editor::Choice { options, highlighted, .. }, .. }) = &mut table.delegate_mut().editing {
            let last = options.len().saturating_sub(1);
            *highlighted = if down { (*highlighted + 1).min(last) } else { highlighted.saturating_sub(1) };
            cx.notify();
        }
    }

    /// Enter: takes the highlighted choice, or confirms what was typed.
    fn accept(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        if let Some(Editing { editor: Editor::Choice { options, highlighted, .. }, .. }) = &table.delegate().editing {
            let picked = options.get(*highlighted).cloned();
            Rows::finish_here(table, picked, cx);
        } else if table.delegate().editing.is_some() {
            table.delegate_mut().refocus = true;
            Rows::confirm(table, cx);
        }
    }

    /// Something that floats under the cell being edited, over whatever
    /// is below, and gives way to a click anywhere else.
    fn popup(editing: &Editing, keep: bool, content: impl IntoElement, cx: &mut Context<TableState<Self>>) -> Div {
        let cell = editing.bounds.clone();
        let surface = div()
            .id("orba-grid-popup")
            .occlude()
            .mt_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .shadow_md()
            .child(content)
            .on_mouse_down_out(cx.listener(move |table, event: &MouseDownEvent, _, cx| {
                // A click on the cell itself is not a click away.
                if !cell.get().contains(&event.position) {
                    if keep { Rows::confirm(table, cx) } else { Rows::finish(table, None, cx) }
                }
            }));
        div().absolute().top_full().left_0().child(deferred(anchored().snap_to_window().child(surface)).with_priority(1))
    }

    fn render_editor(&self, editing: &Editing, cell: Cell, cx: &mut Context<TableState<Self>>) -> AnyElement {
        let bounds = editing.bounds.clone();
        let spec = self.columns.get(editing.column);
        let frame = div()
            .id("orba-grid-editor")
            .relative()
            .w_full()
            .on_prepaint(move |found, _, _| bounds.set(found))
            // Escape gives up the edit. A text field turns the key into its
            // own action and the table into another; both are caught here
            // before either can act on it.
            .capture_action(cx.listener(|table, _: &gpui_kit::base::input::Escape, _, cx| {
                Rows::finish_here(table, None, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|table, _: &gpui_kit::base::actions::Cancel, _, cx| {
                Rows::finish_here(table, None, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|table, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    Rows::accept(table, cx);
                    cx.stop_propagation();
                }
            }));
        match &editing.editor {
            Editor::Text(input) => {
                let field = Input::new(input).id("orba-grid-edit").xsmall();
                // Where no value is allowed, and typing nothing would not
                // say so, there is a button that does.
                let offer_null = spec.is_some_and(|spec| spec.nullable && matches!(spec.kind, CellKind::Auto | CellKind::Text));
                if !offer_null {
                    return frame.child(field).into_any_element();
                }
                // It floats under the cell, so that a narrow column keeps
                // all of its width for typing.
                let null = div()
                    .id("orba-grid-null")
                    .test_support()
                    .aria_label(crate::locale::t("orba.grid.set_null"))
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .hover(|this| this.bg(cx.theme().accent))
                    .child(crate::locale::t("orba.grid.set_null"))
                    // On the press, not the click: the press also takes the
                    // focus from the field, which would confirm what it holds.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|table, _, window, cx| {
                            Rows::finish_here(table, Some(Cell::Null), cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    );
                frame.child(field).child(Rows::popup(editing, true, null, cx)).into_any_element()
            }
            Editor::Date { input, calendar, .. } => frame
                .child(Input::new(input).id("orba-grid-edit").xsmall())
                .child(Rows::popup(editing, true, div().p_2().child(Calendar::new(calendar).small()), cx))
                .into_any_element(),
            Editor::Time { field, .. } => frame
                // The field keeps the arrow keys for itself; a click
                // elsewhere in the grid confirms it.
                .on_mouse_down_out(cx.listener(|table, _, _, cx| Rows::confirm(table, cx)))
                .child(TimeField::new(field).xsmall())
                .into_any_element(),
            Editor::Choice { options, focus, highlighted } => {
                let accent = cx.theme().accent;
                let list = div().id("orba-grid-choices").v_flex().min_w(rems(8.75)).max_h(rems(17.5)).overflow_y_scroll().p_1().children(options.iter().enumerate().map(|(index, option)| {
                    let picked = option.clone();
                    div()
                        .id(("orba-grid-choice", index))
                        .test_support()
                        .aria_label(option.text())
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .text_sm()
                        .when(index == *highlighted, |this| this.bg(accent))
                        .when(*option == Cell::Null, |this| this.text_color(cx.theme().muted_foreground))
                        .hover(|this| this.bg(accent))
                        .on_click(cx.listener(move |table, _, _, cx| Rows::finish_here(table, Some(picked.clone()), cx)))
                        .child(option.text())
                }));
                frame
                    .track_focus(focus)
                    .capture_action(cx.listener(|table, _: &gpui_kit::base::actions::SelectUp, _, cx| {
                        Rows::move_highlight(table, false, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|table, _: &gpui_kit::base::actions::SelectDown, _, cx| {
                        Rows::move_highlight(table, true, cx);
                        cx.stop_propagation();
                    }))
                    .child(div().truncate().child(cell.text()))
                    .child(Rows::popup(editing, false, list, cx))
                    .into_any_element()
            }
        }
    }
}

impl Rows {
    /// Works out which columns fit the grid's width; says whether that changed.
    fn fit_columns(&mut self) -> bool {
        let shown: Vec<usize> = (0..self.columns.len()).filter(|index| self.columns[*index].hide_below.is_none_or(|below| self.width >= below)).collect();
        let mut changed = shown != self.shown;
        self.shown = shown;
        // Narrowed together so that all of them fit, but never below a readable width.
        if self.fit_width {
            // Narrow columns (an icon, an age) keep their width; the wide ones give way.
            let (narrow, wide): (Vec<f32>, Vec<f32>) = self.shown.iter().map(|index| self.spec_width(*index)).partition(|width| *width <= NARROW_COLUMN);
            let (narrow, wide): (f32, f32) = (narrow.iter().sum(), wide.iter().sum());
            let scale = if wide > 0.0 && self.width < f32::MAX { ((self.width - narrow) / wide).clamp(0.5, 1.0) } else { 1.0 };
            if (scale - self.scale).abs() > 0.01 {
                self.scale = scale;
                changed = true;
            }
        }
        changed
    }

    /// A column's width before any narrowing: as given, or worked out from its cells.
    fn spec_width(&self, index: usize) -> f32 {
        self.columns[index].width.unwrap_or_else(|| self.natural_width(index))
    }

    /// The column at a place on screen.
    fn column_at(&self, shown: usize) -> usize {
        self.shown.get(shown).copied().unwrap_or(shown)
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.order.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        let index = self.column_at(index);
        let spec = &self.columns[index];
        // Less a pixel for each column's edge, so that the columns narrowed to fit do.
        let natural = self.spec_width(index);
        let width = if self.scale < 1.0 && natural > NARROW_COLUMN { (natural * self.scale - 1.0).max(24.0) } else { natural };
        let mut column = Column::new(spec.key.clone(), spec.title.clone()).width(px(width));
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
        if !spec.resizable {
            column = column.resizable(false);
        }
        if self.numeric.get(index).copied().unwrap_or(false) {
            column = column.text_right();
        }
        column
    }

    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let column = self.column_at(column);
        self.sort = match sort {
            ColumnSort::Ascending => Some((column, SortOrder::Ascending)),
            ColumnSort::Descending => Some((column, SortOrder::Descending)),
            ColumnSort::Default => None,
        };
        self.resort();
        cx.notify();
    }

    fn move_column(&mut self, from: usize, to: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let (from, to) = (self.column_at(from), self.column_at(to));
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
        // Where a column that was at `index` is now.
        let moved = |index: usize| {
            if index == from {
                to
            } else if from < index && index <= to {
                index - 1
            } else if to <= index && index < from {
                index + 1
            } else {
                index
            }
        };
        // The sorted column moved with the rest, and so did everything
        // remembered about changes.
        if let Some((sorted, direction)) = self.sort {
            self.sort = Some((moved(sorted), direction));
        }
        for state in self.states.values_mut() {
            if let Some(original) = &mut state.original
                && from < original.len()
                && to < original.len()
            {
                let cell = original.remove(from);
                original.insert(to, cell);
            }
        }
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            if let Step::Edit { column, .. } = step {
                *column = moved(*column);
            }
        }
        if let Some((_, column)) = &mut self.cursor {
            *column = moved(*column);
        }
        self.fit_columns();
        cx.notify();
    }

    fn render_tr(&mut self, row: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let line = div().id(("row", row));
        if self.states.is_empty() {
            return line;
        }
        match self.order.get(row).and_then(|original| self.states.get(original)) {
            Some(state) if state.deleted => line.bg(cx.theme().danger.opacity(0.14)),
            Some(state) if state.inserted => line.bg(cx.theme().success.opacity(0.14)),
            _ => line,
        }
    }

    fn context_menu(&mut self, row: usize, menu: PopupMenu, window: &mut Window, cx: &mut Context<TableState<Self>>) -> PopupMenu {
        // The app's items first, then the grid's own (when keeping changes).
        let menu = match (self.order.get(row).copied(), self.row_menu.clone()) {
            (Some(original), Some(row_menu)) => {
                let at = MenuRow { row: original, key: self.keys.get(original).cloned(), cells: self.rows.get(original).cloned().unwrap_or_default() };
                let menu = row_menu(&at, menu, window, cx);
                if self.tracking && self.editable { menu.separator() } else { menu }
            }
            _ => menu,
        };
        let Some(original) = self.order.get(row).copied().filter(|_| self.tracking && self.editable) else { return menu };
        let deleted = self.states.get(&original).is_some_and(|state| state.deleted);
        let table = cx.entity().downgrade();
        let act = move |label: SharedString, action: fn(&mut Rows, usize)| {
            let table = table.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = table.update(cx, |table, cx| {
                    action(table.delegate_mut(), original);
                    cx.notify();
                });
            })
        };
        menu.item(act(crate::locale::t("orba.grid.duplicate_row"), |rows, row| {
            rows.duplicate_row(row);
        }))
            .item(if deleted { act(crate::locale::t("orba.grid.keep_row"), |rows, row| rows.mark_deleted(row, false)) } else { act(crate::locale::t("orba.grid.delete_row"), |rows, row| rows.mark_deleted(row, true)) })
    }

    fn render_td(&mut self, row: usize, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let column = self.column_at(column);
        let original = self.order.get(row).copied();
        if let (Some(editing), Some(original)) = (&self.editing, original)
            && editing.row == original
            && editing.column == column
        {
            let cell = self.cell(row, column).cloned().unwrap_or(Cell::Null);
            return self.render_editor(editing, cell, cx);
        }
        let cell = self.cell(row, column).cloned().unwrap_or(Cell::Null);
        let state = if self.states.is_empty() { None } else { original.and_then(|row| self.states.get(&row)) };
        let deleted = state.is_some_and(|state| state.deleted);
        // A cell that differs from what was given is picked out.
        let changed = state.is_some_and(|state| state.original.as_ref().is_some_and(|before| before.get(column) != Some(&cell)));
        // The cell the keyboard acts on is outlined.
        let current = self.editable && original.is_some_and(|row| self.cursor == Some((row, column)));
        let ring = cx.theme().ring;
        let marked = |this: Div| {
            this.when(changed, |this| this.rounded_sm().bg(cx.theme().warning.opacity(0.25)))
                .when(current, |this| this.relative().child(div().absolute().inset_0().rounded_sm().border_1().border_color(ring)))
        };
        let can_edit = original.is_some_and(|row| self.can_edit(row, column));
        let spec = self.columns.get(column);
        if let (Some(original), true, Some(spec)) = (original, can_edit, spec.filter(|spec| spec.kind == CellKind::Bool)) {
            let nullable = spec.nullable;
            let held = cell.clone();
            return marked(div().w_full().h_5().h_flex().items_center())
                .child(
                    Checkbox::new(("orba-grid-check", original * 4096 + column))
                        .checked(is_true(&cell))
                        // Neither ticked nor clear: no value.
                        .indeterminate(cell == Cell::Null)
                        .tab_stop(false)
                        .small()
                        .on_click(cx.listener(move |table, _: &bool, _, cx| {
                            Rows::confirm(table, cx);
                            let data = table.delegate_mut();
                            data.cursor = Some((original, column));
                            data.record_edit(original, column, next_bool(&held, nullable));
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let shown = match (&cell, spec.and_then(|spec| spec.empty_text.clone())) {
            (Cell::Null, Some(empty)) => empty,
            (Cell::Int(moment), _) if spec.is_some_and(|spec| spec.kind == CellKind::Age) => crate::format::age(crate::format::now_unix() - moment),
            _ => cell.text(),
        };
        let text = match &cell {
            // A status is a pill in its tone, named for tests by the row as shown and the column.
            Cell::Status(_, tone) => div()
                .id(("orba-grid-status", row * 4096 + column))
                .test_support()
                .aria_label(shown.clone())
                .flex()
                .min_w_0()
                .child(crate::ui::pill(shown.clone(), *tone, cx).truncate())
                .when(deleted, |this| this.line_through())
                .into_any_element(),
            // A meter is a bar of its fraction with its text, named for tests like a status.
            Cell::Meter(fraction, _) => {
                let tone = if *fraction >= 0.9 { crate::ui::Tone::Danger } else if *fraction >= 0.75 { crate::ui::Tone::Warning } else { crate::ui::Tone::Info };
                let track = cx.theme().muted;
                div()
                    .id(("orba-grid-meter", row * 4096 + column))
                    .test_support()
                    .aria_label(shown.clone())
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .child(div().flex_1().max_w(px(80.)).h_1p5().rounded_full().bg(track).child(div().h_full().rounded_full().bg(tone.color(cx)).w(relative(*fraction as f32))))
                    .child(div().flex_none().text_xs().child(shown.clone()))
                    .into_any_element()
            }
            _ => div().truncate().when(cell == Cell::Null, |this| this.text_color(muted.opacity(0.6))).when(deleted, |this| this.line_through().text_color(muted)).child(shown.clone()).into_any_element(),
        };
        let Some(original) = original.filter(|_| self.editable) else {
            return if changed { marked(div().w_full()).child(text).into_any_element() } else { text.into_any_element() };
        };
        // A cell that cannot be edited can still be made current, to copy it.
        let name = if can_edit { "orba-grid-cell" } else { "orba-grid-fixed" };
        marked(div())
            .id((name, original * 4096 + column))
            .test_support()
            .aria_label(shown.clone())
            .w_full()
            // Tall enough to click when it holds nothing.
            .min_h_5()
            // The first click chooses the row as usual and makes the cell
            // current; the second starts the edit. Either one confirms an
            // edit under way elsewhere.
            .on_click(cx.listener(move |table, event: &ClickEvent, window, cx| {
                Rows::confirm(table, cx);
                table.delegate_mut().cursor = Some((original, column));
                if event.click_count() == 2 && can_edit {
                    Rows::begin_edit(table, original, column, window, cx);
                }
                cx.notify();
            }))
            .child(text)
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        self.cell(row, self.column_at(column)).map(Cell::text)
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        match self.cell(row, self.column_at(column)) {
            Some(Cell::Null) | None => String::new(),
            Some(cell) => cell.text().to_string(),
        }
    }

    fn loading(&self, _: &App) -> bool {
        self.loading
    }
}

#[cfg(feature = "sqlite")]
/// Runs a SQL query against a local database and returns its result ready
/// for [`DataGrid::set_data`]: a column per result column and a row per
/// result row. Binary values are shown as their size.
///
/// The SQL is run as given, so only pass text the user of this machine
/// wrote, or your own.
pub fn query(db: &orba_data::Database, sql: &str) -> anyhow::Result<(Vec<GridColumn>, Vec<Vec<Cell>>)> {
    use orba_data::rusqlite::types::ValueRef;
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

impl From<orba_db::Value> for Cell {
    fn from(value: orba_db::Value) -> Self {
        match value {
            orba_db::Value::Null => Cell::Null,
            orba_db::Value::Bool(value) => Cell::Bool(value),
            orba_db::Value::Int(value) => Cell::Int(value),
            orba_db::Value::Float(value) => Cell::Float(value),
            orba_db::Value::Text(text) => Cell::Text(text.into()),
            orba_db::Value::Bytes(length) => Cell::Text(format!("<{length} bytes>").into()),
        }
    }
}

impl From<&Cell> for orba_db::Value {
    fn from(cell: &Cell) -> Self {
        match cell {
            Cell::Null => orba_db::Value::Null,
            Cell::Bool(value) => orba_db::Value::Bool(*value),
            Cell::Int(value) => orba_db::Value::Int(*value),
            Cell::Float(value) => orba_db::Value::Float(*value),
            Cell::Text(text) | Cell::Status(text, _) | Cell::Meter(_, text) => orba_db::Value::Text(text.to_string()),
        }
    }
}

/// Turns what a database returned into rows for a grid.
pub fn rows_from(rows: Vec<Vec<orba_db::Value>>) -> Vec<Vec<Cell>> {
    rows.into_iter().map(|row| row.into_iter().map(Cell::from).collect()).collect()
}

/// Turns a query's result, from any database, into columns and rows for
/// [`DataGrid::set_data`].
pub fn from_result(result: orba_db::QueryResult) -> (Vec<GridColumn>, Vec<Vec<Cell>>) {
    // Two result columns can share a name, so each key carries its position.
    let columns = result.columns.iter().enumerate().map(|(index, name)| GridColumn::new(format!("{index}:{name}"), name.clone())).collect();
    (columns, rows_from(result.rows))
}

/// Sets up columns from what a database says about its table's: what
/// each holds, so its cells get the right editor; whether it may be empty
/// of value; and whether the database fills it in. Columns are matched by
/// their titles; those holding binary data become read-only.
pub fn describe(columns: &mut [GridColumn], details: &[orba_db::ColumnInfo]) {
    use orba_db::ColumnKind;
    for column in columns {
        let Some(detail) = details.iter().find(|detail| detail.name == column.title.as_ref()) else { continue };
        column.nullable = detail.nullable;
        column.generated = detail.generated;
        column.kind = match detail.kind {
            _ if !detail.choices.is_empty() => CellKind::Choice(detail.choices.iter().map(|choice| choice.clone().into()).collect()),
            ColumnKind::Text => CellKind::Text,
            ColumnKind::Integer => CellKind::Integer,
            ColumnKind::Decimal => CellKind::Decimal,
            ColumnKind::Bool => CellKind::Bool,
            ColumnKind::Date => CellKind::Date,
            ColumnKind::Time => CellKind::Time,
            ColumnKind::DateTime => CellKind::DateTime,
            ColumnKind::Binary => {
                // Shown as a size, which is not something to write back.
                column.editable = false;
                CellKind::Auto
            }
        };
    }
}

/// A sortable, searchable table of data. See the [module docs](self).
pub struct DataGrid {
    table: Entity<TableState<Rows>>,
    /// Redraws once a second while a column shows ages.
    ticker: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<GridEvent> for DataGrid {}

impl DataGrid {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rows {
            columns: Vec::new(),
            numeric: Vec::new(),
            rows: Vec::new(),
            keys: Vec::new(),
            by_key: HashMap::new(),
            order: Vec::new(),
            sort: None,
            filter: String::new(),
            haystacks: Vec::new(),
            loading: false,
            editable: false,
            editing: None,
            outbox: Vec::new(),
            tracking: false,
            states: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            cursor: None,
            refocus: false,
            row_menu: None,
            shown: Vec::new(),
            width: f32::MAX,
            fit_width: false,
            scale: 1.0,
            reselecting: false,
        };
        let table = cx.new(|cx| {
            // A heading's click sorts; whole columns are not chosen (they would only be tinted).
            let mut table = TableState::new(rows, window, cx);
            table.col_selectable = false;
            table
        });
        // What happens inside the table is left by it for the grid to announce.
        cx.observe_in(&table, window, |_, table, window, cx| {
            let (outbox, refocus) = table.update(cx, |table, _| {
                let data = table.delegate_mut();
                (std::mem::take(&mut data.outbox), std::mem::take(&mut data.refocus))
            });
            if refocus {
                table.focus_handle(cx).focus(window, cx);
            }
            let mut changed = false;
            for outgoing in outbox {
                match outgoing {
                    Outgoing::Edit(edit) => cx.emit(GridEvent::CellEdited(edit)),
                    Outgoing::Changed => changed = true,
                }
            }
            // However many things changed at once, it is said once.
            if changed {
                cx.emit(GridEvent::Changed);
                cx.notify();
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
                        // The keyboard's cell goes with the chosen row, keeping its column.
                        let reselected = table.update(cx, |table, _| {
                            let data = table.delegate_mut();
                            data.cursor = Some((row, data.cursor.map_or(0, |(_, column)| column)));
                            std::mem::take(&mut data.reselecting)
                        });
                        if !reselected {
                            cx.emit(GridEvent::RowSelected(row));
                        }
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
        Self { table, ticker: None, _subscription: subscription }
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
            data.fit_columns();
            data.forget_keys();
            data.sort = None;
            data.loading = false;
            data.forget_changes();
            data.rows_changed();
            table.clear_selection(cx);
            // Columns are remembered by the table until told they changed.
            table.refresh(cx);
            cx.notify();
        });
        self.tick_if_aging(cx);
        cx.notify();
    }

    /// Ages on screen go stale by the second: redraw once a second while
    /// any column shows them, and not otherwise. Only the rows in view are
    /// drawn, and nothing is sorted again.
    fn tick_if_aging(&mut self, cx: &mut Context<Self>) {
        let aging = self.table.read(cx).delegate().columns.iter().any(|column| column.kind == CellKind::Age);
        if !aging {
            self.ticker = None;
        } else if self.ticker.is_none() {
            self.ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    let ticked = this.update(cx, |grid, cx| grid.table.update(cx, |_, cx| cx.notify()));
                    if ticked.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// Whether the grid redraws by itself to keep ages current.
    pub fn is_ticking(&self) -> bool {
        self.ticker.is_some()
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
            data.forget_keys();
            data.loading = false;
            data.forget_changes();
            data.rows_changed();
            table.clear_selection(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Lets cells be edited: a double-click puts an editor in the cell,
    /// Enter or clicking away confirms, Escape gives up. The editor is the
    /// one the column's [`kind`](GridColumn::kind) calls for: a field for
    /// text and numbers, a calendar for a date, a list for a choice; a
    /// true-or-false cell is a checkbox that a single click changes.
    /// Each confirmed change arrives as [`GridEvent::CellEdited`], unless
    /// the grid is [keeping changes](Self::track_changes). Columns marked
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
            let allowed = data.can_edit(row, column) && data.order.contains(&row);
            if allowed {
                Rows::begin_edit(table, row, column, window, cx);
            }
        });
    }

    /// Has the grid keep changes itself instead of announcing each one:
    /// an edit shows at once, rows can be added, duplicated and removed,
    /// anything can be undone, and nothing is final until the app takes
    /// the [`changes`](Self::changes), saves them, and calls
    /// [`accept_changes`](Self::accept_changes), or throws them away with
    /// [`discard_changes`](Self::discard_changes). Changed cells, added
    /// rows and rows to be removed are each marked. Turning it off
    /// discards what is being kept.
    pub fn track_changes(&mut self, tracking: bool, cx: &mut Context<Self>) {
        self.change(cx, |data| {
            if !tracking && data.tracking {
                data.settle(false);
            }
            data.tracking = tracking;
        });
    }

    /// Runs something that may change what is kept, then lets the table
    /// and anyone watching the grid know.
    fn change<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Rows) -> R) -> R {
        let result = self.table.update(cx, |table, cx| {
            let result = f(table.delegate_mut());
            cx.notify();
            result
        });
        cx.notify();
        result
    }

    /// Adds a row at the bottom and chooses it. Cells left out are empty.
    /// Returns the row's number, or `None` unless changes are being kept.
    pub fn add_row(&mut self, cells: Vec<Cell>, cx: &mut Context<Self>) -> Option<usize> {
        if !self.table.read(cx).delegate().tracking {
            return None;
        }
        let row = self.change(cx, |data| data.add_row(cells));
        self.select(row, cx);
        Some(row)
    }

    /// Adds a copy of a row at the bottom and chooses it. Columns marked
    /// [`generated`](GridColumn::generated) are left empty in the copy.
    pub fn duplicate_row(&mut self, row: usize, cx: &mut Context<Self>) -> Option<usize> {
        if !self.table.read(cx).delegate().tracking {
            return None;
        }
        let copy = self.change(cx, |data| data.duplicate_row(row))?;
        self.select(copy, cx);
        Some(copy)
    }

    /// Marks a row to be removed. It stays in view, struck out, until the
    /// changes are accepted. A row that was added here just goes.
    pub fn delete_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.table.read(cx).delegate().tracking {
            self.change(cx, |data| data.mark_deleted(row, true));
        }
    }

    /// Takes back the latest change. Returns whether there was one.
    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        self.change(cx, Rows::step_back)
    }

    /// Brings back the change most recently taken back.
    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        self.change(cx, Rows::step_forward)
    }

    pub fn can_undo(&self, cx: &App) -> bool {
        !self.table.read(cx).delegate().undo.is_empty()
    }

    pub fn can_redo(&self, cx: &App) -> bool {
        !self.table.read(cx).delegate().redo.is_empty()
    }

    /// The changes being kept, as what they come to for each row, in an
    /// order that is safe to save them in: removals, then edits, then
    /// additions. A cell edited and then put back is not a change.
    pub fn changes(&self, cx: &App) -> Vec<RowChange> {
        self.table.read(cx).delegate().changes()
    }

    /// Whether a row is marked to be removed.
    pub fn is_deleted(&self, row: usize, cx: &App) -> bool {
        self.table.read(cx).delegate().states.get(&row).is_some_and(|state| state.deleted)
    }

    /// Makes the changes being kept the grid's own: removed rows go,
    /// marks clear, and there is nothing left to undo. Call it once they
    /// are saved. Rows after a removed one are renumbered.
    pub fn accept_changes(&mut self, cx: &mut Context<Self>) {
        self.settle(true, cx);
    }

    /// Throws away the changes being kept, putting every row back as it
    /// was given. Rows are renumbered if any had been added.
    pub fn discard_changes(&mut self, cx: &mut Context<Self>) {
        self.settle(false, cx);
    }

    fn settle(&mut self, keep: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().settle(keep);
            table.clear_selection(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// The cell the keyboard acts on: its row, numbered as it was given,
    /// and its column. There is one once a row is chosen in an editable grid.
    pub fn current_cell(&self, cx: &App) -> Option<(usize, usize)> {
        let data = self.table.read(cx).delegate();
        data.cursor.filter(|(row, column)| data.editable && *row < data.rows.len() && *column < data.columns.len() && data.order.contains(row))
    }

    /// Makes a cell current, choosing its row and bringing it into view.
    pub fn set_current_cell(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.select(row, cx);
        self.table.update(cx, |table, cx| {
            if column < table.delegate().columns.len() {
                table.delegate_mut().cursor = Some((row, column));
                table.scroll_to_col(column, cx);
                cx.notify();
            }
        });
    }

    /// Whether the keyboard is the grid's to act on: it is editable and
    /// no editor has it.
    fn ready(&self, cx: &App) -> bool {
        let data = self.table.read(cx).delegate();
        data.editable && data.editing.is_none()
    }

    /// Moves the current cell sideways. Past either end of a row, `wrap`
    /// carries on into the next or previous row on screen.
    fn step(&mut self, forward: bool, wrap: bool, cx: &mut Context<Self>) {
        let Some((row, column)) = self.current_cell(cx).or_else(|| self.selected(cx).map(|row| (row, 0))) else { return };
        let data = self.table.read(cx).delegate();
        let last = data.columns.len().saturating_sub(1);
        let view_row = data.order.iter().position(|&shown| shown == row);
        let target = match (forward, column) {
            (true, column) if column < last => Some((row, column + 1)),
            (false, column) if column > 0 => Some((row, column - 1)),
            _ if !wrap => None,
            (true, _) => view_row.and_then(|at| data.order.get(at + 1)).map(|&next| (next, 0)),
            (false, _) => view_row.and_then(|at| at.checked_sub(1)).and_then(|at| data.order.get(at)).map(|&previous| (previous, last)),
        };
        if let Some((row, column)) = target {
            self.set_current_cell(row, column, cx);
        }
    }

    fn on_edit_cell(&mut self, _: &EditCell, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_editing(cx) {
            self.table.update(cx, |table, cx| Rows::accept(table, cx));
        } else if let Some((row, column)) = self.current_cell(cx) {
            self.edit_cell(row, column, window, cx);
        } else {
            cx.propagate();
        }
    }

    fn on_next_cell(&mut self, _: &NextCell, _: &mut Window, cx: &mut Context<Self>) {
        self.tab(true, cx);
    }

    fn on_prev_cell(&mut self, _: &PrevCell, _: &mut Window, cx: &mut Context<Self>) {
        self.tab(false, cx);
    }

    fn tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.table.read(cx).delegate().editable || self.selected(cx).is_none() {
            // Not a grid for the keyboard: Tab moves on to the next control.
            return cx.propagate();
        }
        // Keeps what was typed, as a click on the next cell would.
        self.table.update(cx, |table, cx| {
            if table.delegate().editing.is_some() {
                table.delegate_mut().refocus = true;
                Rows::confirm(table, cx);
            }
        });
        self.step(forward, true, cx);
    }

    fn on_clear_cell(&mut self, _: &ClearCell, _: &mut Window, cx: &mut Context<Self>) {
        if !self.ready(cx) || !self.clear_current(cx) {
            cx.propagate();
        }
    }

    /// Empties the current cell, if there is one that can be edited.
    fn clear_current(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((row, column)) = self.current_cell(cx).filter(|(row, column)| self.table.read(cx).delegate().can_edit(*row, *column)) else { return false };
        self.change(cx, |data| {
            let empty = data.cleared(column);
            data.record_edit(row, column, empty);
        });
        true
    }

    /// The current cell as text, or the chosen row with tabs between its
    /// cells when no cell is current. No value copies as nothing.
    fn copied(&self, cx: &App) -> Option<String> {
        let plain = |cell: &Cell| if *cell == Cell::Null { String::new() } else { cell.text().to_string() };
        let data = self.table.read(cx).delegate();
        match self.current_cell(cx) {
            Some((row, column)) => Some(plain(&data.rows[row][column])),
            None => self.selected(cx).map(|row| data.rows[row].iter().map(plain).collect::<Vec<_>>().join("\t")),
        }
    }

    fn on_copy(&mut self, _: &gpui_kit::base::input::Copy, window: &mut Window, cx: &mut Context<Self>) {
        // Text selected with the mouse elsewhere in the window (a details pane beside the grid) is
        // what the user means to copy: the window copies it.
        if gpui_kit::base::TextSelection::has_selection(window, cx) {
            return cx.propagate();
        }
        match self.copied(cx).filter(|_| !self.is_editing(cx)) {
            Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            None => cx.propagate(),
        }
    }

    fn on_cut(&mut self, _: &gpui_kit::base::input::Cut, _: &mut Window, cx: &mut Context<Self>) {
        match self.copied(cx).filter(|_| self.ready(cx) && self.current_cell(cx).is_some()) {
            Some(text) if self.clear_current(cx) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            _ => cx.propagate(),
        }
    }

    fn on_paste(&mut self, _: &gpui_kit::base::input::Paste, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.current_cell(cx).filter(|(row, column)| self.ready(cx) && self.table.read(cx).delegate().can_edit(*row, *column));
        let (Some((row, column)), Some(text)) = (target, cx.read_from_clipboard().and_then(|item| item.text())) else { return cx.propagate() };
        // Text that is not a value of the column's kind is left on the clipboard.
        self.change(cx, |data| {
            if let Some(value) = data.pasted(row, column, &text) {
                data.record_edit(row, column, value);
            }
        });
    }

    /// Whether the keys for rows and for undoing apply.
    fn keeping(&self, cx: &App) -> bool {
        self.ready(cx) && self.table.read(cx).delegate().tracking
    }

    fn on_undo(&mut self, _: &gpui_kit::base::input::Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.keeping(cx) { self.undo(cx); } else { cx.propagate() }
    }

    fn on_redo(&mut self, _: &gpui_kit::base::input::Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.keeping(cx) { self.redo(cx); } else { cx.propagate() }
    }

    fn on_add_row(&mut self, _: &AddRow, _: &mut Window, cx: &mut Context<Self>) {
        if self.keeping(cx) { self.add_row(Vec::new(), cx); } else { cx.propagate() }
    }

    fn on_duplicate_row(&mut self, _: &DuplicateRow, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected(cx).filter(|_| self.keeping(cx)) {
            Some(row) => drop(self.duplicate_row(row, cx)),
            None => cx.propagate(),
        }
    }

    fn on_delete_row(&mut self, _: &DeleteRow, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected(cx).filter(|_| self.keeping(cx)) {
            Some(row) => self.delete_row(row, cx),
            None => cx.propagate(),
        }
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.table.read(cx).delegate().tracking {
            // What is being typed is part of what is saved.
            self.table.update(cx, |table, cx| Rows::confirm(table, cx));
            cx.emit(GridEvent::SaveRequested);
        } else {
            cx.propagate();
        }
    }

    /// A character typed onto a cell starts editing it with that character.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let Some(typed) = keys.key_char.clone().filter(|typed| !keys.modifiers.platform && !keys.modifiers.control && typed.chars().count() == 1 && !typed.chars().any(char::is_control)) else {
            return;
        };
        let Some((row, column)) = self.current_cell(cx).filter(|_| self.ready(cx)) else { return };
        let kind = self.table.read(cx).delegate().columns[column].kind.clone();
        match kind {
            // Space ticks and clears; nothing else means anything to a checkbox.
            CellKind::Bool if typed != " " => return,
            _ => {}
        }
        self.edit_cell(row, column, window, cx);
        self.table.update(cx, |table, cx| match table.delegate_mut().editing.as_mut().map(|editing| &mut editing.editor) {
            Some(Editor::Text(input) | Editor::Date { input, .. }) => {
                let input = input.clone();
                // Refused if the column could not hold it, which leaves the field empty.
                input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.replace(typed.as_str(), window, cx);
                });
            }
            // In a list, the letter goes to the first choice that starts with it.
            Some(Editor::Choice { options, highlighted, .. }) => {
                let letter = typed.to_lowercase();
                if let Some(found) = options.iter().position(|option| *option != Cell::Null && option.text().to_lowercase().starts_with(&letter)) {
                    *highlighted = found;
                }
            }
            _ => {}
        });
        cx.stop_propagation();
        cx.notify();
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
            data.forget_keys();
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

    /// Adds rows that each have a key of their own (a record's id), or
    /// replaces the row already there with that key: what a view kept up
    /// to date by a stream of changes wants. The sort, the search, the
    /// scroll position and the chosen row stay; a new row takes its place
    /// in the sort. Rows given earlier without keys are replaced. Changes
    /// being kept ([`track_changes`](Self::track_changes)) are dropped.
    ///
    /// Give a burst of changes in one call: the rows are arranged once.
    pub fn upsert_rows(&mut self, rows: Vec<(SharedString, Vec<Cell>)>, cx: &mut Context<Self>) {
        self.keyed(cx, |data| data.upsert(rows));
    }

    /// Removes the rows with these keys, keeping the view as
    /// [`upsert_rows`](Self::upsert_rows) does. Rows after a removed one
    /// move up a number: hold on to a row by its key, not its number.
    pub fn remove_rows(&mut self, keys: &[SharedString], cx: &mut Context<Self>) {
        self.keyed(cx, |data| data.remove(keys));
    }

    /// Replaces every row with these keyed rows, keeping the view: a full
    /// list arriving (a watch starting over) where earlier rows may be gone.
    pub fn replace_keyed_rows(&mut self, rows: Vec<(SharedString, Vec<Cell>)>, cx: &mut Context<Self>) {
        self.keyed(cx, |data| {
            let fresh: HashSet<&SharedString> = rows.iter().map(|(key, _)| key).collect();
            let stale: Vec<SharedString> = data.keys.iter().filter(|key| !fresh.contains(key)).cloned().collect();
            if data.keys.len() != data.rows.len() {
                data.rows.clear();
                data.haystacks.clear();
                data.forget_keys();
            }
            data.remove(&stale);
            data.upsert(rows);
        });
    }

    /// Adds items to each row's right-click menu: `build` is given the
    /// row (its number as given, its key and its cells) and the menu, and
    /// returns the menu with its items. It runs while the grid draws the
    /// menu, so it must not read the grid: what it needs is in the row.
    ///
    /// ```
    /// # use orba::kit::*;
    /// # use orba::grid::DataGrid;
    /// # use orba::ui::menu::PopupMenuItem;
    /// # fn wire(grid: &mut DataGrid, cx: &mut Context<DataGrid>) {
    /// grid.set_row_menu(
    ///     |at, menu, _window, _cx| {
    ///         let name = at.cells[0].text();
    ///         menu.item(PopupMenuItem::new("Open").on_click(move |_, _, _| println!("open {name}")))
    ///     },
    ///     cx,
    /// );
    /// # }
    /// ```
    pub fn set_row_menu(&mut self, build: impl Fn(&MenuRow, PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static, cx: &mut Context<Self>) {
        let build: RowMenu = Rc::new(build);
        self.table.update(cx, |table, _| table.delegate_mut().row_menu = Some(build));
    }

    /// A row's key, if the rows were given with keys.
    pub fn key_of(&self, row: usize, cx: &App) -> Option<SharedString> {
        self.table.read(cx).delegate().keys.get(row).cloned()
    }

    /// The row with this key, numbered as the rows now stand.
    pub fn row_of(&self, key: &str, cx: &App) -> Option<usize> {
        self.table.read(cx).delegate().by_key.get(key).copied()
    }

    /// The key of the chosen row.
    pub fn selected_key(&self, cx: &App) -> Option<SharedString> {
        self.selected(cx).and_then(|row| self.key_of(row, cx))
    }

    /// Changes keyed rows and keeps the chosen row chosen, by its key.
    fn keyed(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Rows)) {
        let selected = self.selected_key(cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.loading = false;
            data.forget_changes();
            change(data);
            let data = table.delegate();
            let view_row = selected.and_then(|key| data.by_key.get(&key).copied()).and_then(|row| data.order.iter().position(|&shown| shown == row));
            match view_row {
                Some(view_row) if table.selected_row() == Some(view_row) => {}
                Some(view_row) => {
                    table.delegate_mut().reselecting = true;
                    table.set_selected_row(view_row, cx);
                }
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
        let data = self.table.read(cx).delegate();
        data.rows.len() - data.states.values().filter(|state| state.gone).count()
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

impl DataGrid {
    /// Takes the grid's width as drawn, and leaves out (or brings back) the
    /// columns that hide below a width.
    fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            if (data.width - width).abs() < 1.0 {
                return;
            }
            data.width = width;
            if data.fit_columns() {
                table.refresh(cx);
                cx.notify();
            }
        });
    }

    /// Narrows the columns together, when they are wider than the grid, so
    /// that all of them are in sight; down to half their width at most, then
    /// the grid scrolls sideways. Off unless asked for: a grid of a
    /// database's columns usually has more than fit.
    pub fn set_fit_width(&mut self, fit: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.fit_width = fit;
            data.scale = 1.0;
            data.fit_columns();
            table.refresh(cx);
            cx.notify();
        });
    }

    /// The keys of the columns on screen, left to right.
    pub fn shown_columns(&self, cx: &App) -> Vec<SharedString> {
        let data = self.table.read(cx).delegate();
        data.shown.iter().filter_map(|index| data.columns.get(*index)).map(|column| column.key.clone()).collect()
    }

    /// The widths the columns on screen are drawn at, left to right.
    pub fn column_widths(&self, cx: &App) -> Vec<f32> {
        let table = self.table.read(cx);
        (0..self.shown_columns(cx).len()).filter_map(|index| table.col_width(index)).map(f32::from).collect()
    }
}

impl Render for DataGrid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = cx.entity().downgrade();
        // How wide the grid is, read as it is laid out, for columns that hide below a width.
        let measure = canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                let grid = grid.clone();
                cx.defer(move |cx| {
                    let _ = grid.update(cx, |grid, cx| grid.set_width(width, cx));
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let (total, shown) = (self.row_count(cx), self.shown_count(cx));
        let count = if shown == total {
            crate::locale::plural("orba.grid.rows", total as u64)
        } else {
            crate::locale::plural_with("orba.grid.rows_shown", total as u64, &[("shown", &crate::locale::number(shown as i64))])
        };
        use gpui_kit::base::actions::{SelectNextColumn, SelectPrevColumn};
        div()
            .v_flex()
            .size_full()
            .key_context(KEYS)
            // Left and right move between cells. The table would otherwise
            // take them for itself, so they are caught on the way down;
            // an editor that is open is left to use them.
            .capture_action(cx.listener(|this, _: &SelectPrevColumn, _, cx| {
                if this.ready(cx) && this.selected(cx).is_some() {
                    this.step(false, false, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &SelectNextColumn, _, cx| {
                if this.ready(cx) && this.selected(cx).is_some() {
                    this.step(true, false, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(Self::on_edit_cell))
            .on_action(cx.listener(Self::on_next_cell))
            .on_action(cx.listener(Self::on_prev_cell))
            .on_action(cx.listener(Self::on_clear_cell))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_add_row))
            .on_action(cx.listener(Self::on_duplicate_row))
            .on_action(cx.listener(Self::on_delete_row))
            .on_action(cx.listener(Self::on_save))
            .on_key_down(cx.listener(Self::on_key))
            .child(div().flex_1().min_h_0().relative().child(DataTable::new(&self.table).stripe(true).with_size(crate::density::spacing(cx).table)).child(measure))
            .child(
                div()
                    .id("orba-grid-count")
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
