# Data grids and logs

## A grid

`DataGrid` shows rows in columns. It draws only what is on screen, so two hundred thousand rows are as quick as twenty. Clicking a heading sorts; columns can be resized and reordered.

```rust
use orba::grid::{Cell, DataGrid, GridColumn, GridEvent};
use orba::kit::*;

struct People {
    grid: Entity<DataGrid>,
    _subscription: Subscription,
}

impl People {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        grid.update(cx, |grid, cx| {
            grid.set_data(
                vec![GridColumn::new("name", "Name").width(220.), GridColumn::new("age", "Age"), GridColumn::new("active", "Active")],
                // A row is a Vec<Cell>. Numbers, text and booleans convert with `.into()`.
                vec![vec!["Ada".into(), 36.into(), true.into()], vec!["Grace".into(), 85.into(), Cell::Null]],
                cx,
            );
        });
        let subscription = cx.subscribe(&grid, |_, grid, event: &GridEvent, cx| {
            if let GridEvent::RowSelected(row) = event {
                let cells = grid.read(cx).row(*row, cx);
                let _ = cells;
            }
        });
        Self { grid, _subscription: subscription }
    }
}

impl Render for People {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Give the grid a parent with a size.
        div().size_full().child(self.grid.clone())
    }
}
```

Rows are numbered as they were given, whatever the sort or search on screen. `grid.row(n, cx)` and every event use that number.

| To | Call | Returns |
|---|---|---|
| Replace everything (drops pending changes) | `set_data(columns, rows, cx)` | |
| Refresh rows, keeping the user's sort and search (drops pending changes) | `set_rows(rows, cx)` | |
| Add a page of rows | `append_rows(rows, cx)` | |
| Add or replace rows by key, keeping the view | `upsert_rows(vec![(key, cells)], cx)` | |
| Remove rows by key | `remove_rows(&[key], cx)` | |
| Replace all rows by key (a full list arrives again) | `replace_keyed_rows(rows, cx)` | |
| A row's key; the row with a key; the chosen row's key | `key_of(n, cx)`, `row_of(key, cx)`, `selected_key(cx)` | `Option<..>` |
| Search every column | `set_filter("text", cx)` | |
| Sort from code | `sort_by(Some((column, SortOrder::Ascending)), cx)` | |
| Show a placeholder while loading | `set_loading(true, cx)` | |
| Choose a row | `select(row, cx)` | |
| The chosen row | `selected(cx)` | `Option<usize>` |
| One row's cells | `row(n, cx)` | `Option<Vec<Cell>>` |
| The columns as the user has arranged them | `columns(cx)` | `Vec<GridColumn>` |
| How many rows there are, and how many the search shows | `row_count(cx)`, `shown_count(cx)` | `usize` |
| The rows on screen, top to bottom | `shown_rows(cx)` | `Vec<usize>` |
| Export what is on screen | `to_csv(cx)` | `String` |

### Rows that change while shown

When rows arrive as a stream of changes (a watch on a server, a feed), give each row a key, its record's id, and hand the grid each burst of changes as it comes. The sort, the search, the scroll position and the chosen row stay put; a changed row moves to its new place in the sort.

```rust
use orba::grid::{Cell, DataGrid};
use orba::kit::*;

enum Change {
    Upserted { id: SharedString, name: String, restarts: i64 },
    Deleted { id: SharedString },
}

fn apply(grid: &Entity<DataGrid>, changes: Vec<Change>, cx: &mut App) {
    let mut upserts: Vec<(SharedString, Vec<Cell>)> = Vec::new();
    let mut removals = Vec::new();
    for change in changes {
        match change {
            Change::Upserted { id, name, restarts } => upserts.push((id, vec![name.into(), restarts.into()])),
            Change::Deleted { id } => removals.push(id),
        }
    }
    grid.update(cx, |grid, cx| {
        grid.upsert_rows(upserts, cx);
        grid.remove_rows(&removals, cx);
    });
}
```

Removing a row moves the rows after it up a number, so hold on to a row by its key (`selected_key`, `row_of`) rather than its number. When the whole list arrives again, `replace_keyed_rows` drops the rows it no longer holds. Keyed rows are for showing; changes being kept for saving are dropped when they arrive.

 This is every case:

```rust
use orba::grid::Cell;

fn describe(cell: &Cell) -> String {
    match cell {
        Cell::Null => "no value".to_owned(),
        Cell::Bool(yes) => format!("{yes}"),
        Cell::Int(whole) => format!("{whole}"),
        Cell::Float(number) => format!("{number}"),
        // A SharedString: `text.to_string()` for a String, `text.as_ref()` for a &str.
        Cell::Text(text) => text.to_string(),
        // A short status drawn as a pill in its tone: `Cell::status("Running", Tone::Success)`.
        Cell::Status(text, _tone) => text.to_string(),
        // How full something is, drawn as a bar with its text: `Cell::meter(0.35, "35%")`.
        Cell::Meter(_fraction, text) => text.to_string(),
    }
}
```

A `Cell::Status` sorts, searches and exports by its text and is not edited in place. A `Cell::Meter` sorts by its fraction (held between 0 and 1), searches and exports by its text, turns amber from three quarters and red from nine tenths, and is not edited in place; in tests it is `("orba-grid-meter", row * 4096 + column)`. In tests it is `("orba-grid-status", row * 4096 + column)` with the row as shown, and its label is its text.

`cell.text()` gives any cell as the text the user sees (`NULL` for no value).

From a local SQLite database: `let (columns, rows) = orba::grid::query(&db, "SELECT ...")?;`. From any database: `orba::grid::from_result(result)`.

### Columns that give way

A list that gets narrow (beside a side pane, in a small window) leaves out what matters least rather than squeezing every column: `GridColumn::new("node", "Node").hide_below(800.)` drops the column while the grid is narrower than 800 pixels and brings it back when there is room. `grid.shown_columns(cx)` says which columns are on screen, and `grid.column_widths(cx)` how wide each is drawn. An icon column with no heading keeps its width with `.width(34.).not_resizable()`: dragging or double-clicking its edge would only widen it. Clicking a heading sorts; whole columns are not selected.

`grid.set_fit_width(true, cx)` narrows the columns together when they are wider than the grid, so all of them stay in sight, down to half their width before the grid scrolls sideways; columns 80 pixels wide or narrower (an icon, an age) keep their width. Use it for a list of a known set of columns; leave it off for a database table, which usually has more than fit.

### A row's menu

An app adds its own items to the menu a row opens on right-click with `set_row_menu`. The builder is given a `MenuRow`: the row as it was given (whatever the sort or search), its key and its cells. It runs while the grid draws the menu, so it must not read the grid; what it needs is in the `MenuRow`:

```rust
use orba::kit::*;
use orba::grid::DataGrid;
use orba::ui::menu::PopupMenuItem;

fn wire(grid: &mut DataGrid, cx: &mut Context<DataGrid>) {
    grid.set_row_menu(
        |at, menu, _window, _cx| {
            let key = at.key.clone().unwrap_or_default();
            menu.item(PopupMenuItem::new("Open").on_click(move |_, _, _| println!("open {key}")))
        },
        cx,
    );
}
```

A grid that keeps changes puts its own Duplicate row / Delete row after the app's items. In tests, a read-only grid's cell is `"table-cell-{row}:{column}"` with the row as shown: `window.right_click("table-cell-0:1", cx)`.

## Editing

```rust
use orba::grid::{CellKind, DataGrid, GridColumn};
use orba::kit::*;

fn make_editable(grid: &Entity<DataGrid>, cx: &mut App) {
    grid.update(cx, |grid, cx| {
        grid.set_data(
            vec![
                GridColumn::new("id", "ID").read_only().generated(),
                GridColumn::new("name", "Name").kind(CellKind::Text),
                GridColumn::new("qty", "Qty").kind(CellKind::Integer),
                GridColumn::new("price", "Price").kind(CellKind::Decimal),
                GridColumn::new("paid", "Paid").kind(CellKind::Bool).nullable(),
                GridColumn::new("status", "Status").kind(CellKind::Choice(vec!["new".into(), "sent".into()])),
                GridColumn::new("due", "Due").kind(CellKind::Date),
                GridColumn::new("seen", "Seen").kind(CellKind::DateTime),
                GridColumn::new("at", "At").kind(CellKind::Time),
            ],
            Vec::new(),
            cx,
        );
        grid.set_editable(true, cx);
        // Keep changes in the grid until the app saves them.
        grid.track_changes(true, cx);
    });
}
```

A column's kind decides its editor and what an edit leaves in the cell:

| Kind | Editor | An edited cell holds |
|---|---|---|
| `Text` | A field | `Cell::Text`, exactly as typed (empty text is `Text("")`, not `Null`) |
| `Integer` | A field that refuses letters | `Cell::Int`; `Cell::Text` for a number too long for an `i64` |
| `Decimal` | A field that refuses letters | `Cell::Int` or `Cell::Float`; `Cell::Text` when a float would lose digits |
| `Bool` | A checkbox, changed with one click | `Cell::Bool` (`Cell::Int` 1 or 0 if that is what the cell held) |
| `Choice(list)` | A list to pick from | `Cell::Text` of the choice |
| `Date` | A field with a calendar | `Cell::Text` such as `2026-11-27` |
| `Time` | An hours, minutes, seconds field | `Cell::Text` such as `14:30:00` |
| `DateTime` | A field with a calendar | `Cell::Text` such as `2026-11-27 14:30:00` |
| `Auto` (the default) | A field | The kind of value the cell held before |
| `Age` | None: not edited | Give `Cell::Int` seconds since 1970. Shown as how old it is (`45s`, `5m12s`, `2d4h`), kept current once a second; ascending puts the youngest first |

Emptying any cell but a `Text` one leaves `Cell::Null`. `.nullable()` adds a "Set to NULL" button for text. `.read_only()` keeps a column from being edited. `.generated()` marks a column the database fills in, such as an id: a duplicated row leaves it `Null`. `.empty_text("—")` says how a cell with no value reads in that column, instead of `NULL`; searching still sees no value.

There are two ways to handle edits.

**Keeping changes** (`track_changes(true)`): edits show at once and are marked; rows can be added, duplicated and removed; everything can be undone. The app saves when it chooses:

```rust
use orba::grid::{DataGrid, GridEvent, RowChange};
use orba::kit::*;

fn save(grid: &Entity<DataGrid>, cx: &mut App) {
    for change in grid.read(cx).changes(cx) {
        match change {
            // `before` is the whole row as it was: use its key to find it.
            RowChange::Delete { before, .. } => drop(before),
            // `cells` is each changed column's position and new value.
            RowChange::Update { before, cells, .. } => drop((before, cells)),
            RowChange::Insert { cells, .. } => drop(cells),
        }
    }
    // Once saved:
    grid.update(cx, |grid, cx| grid.accept_changes(cx));
}

fn on_event(event: &GridEvent) {
    match event {
        // Something was edited, added, removed, undone or redone.
        GridEvent::Changed => {}
        // The user pressed Cmd-S in the grid.
        GridEvent::SaveRequested => {}
        _ => {}
    }
}
```

The change itself:

- `RowChange::Insert { row: usize, cells: Vec<Cell> }`: a row the user added. `cells` is the whole row; columns the user did not fill are `Null`.
- `RowChange::Update { row: usize, before: Vec<Cell>, cells: Vec<(usize, Cell)> }`: `before` is the whole row as it was given; `cells` pairs each changed column's position with its new value.
- `RowChange::Delete { row: usize, before: Vec<Cell> }`: a row that was given and is now marked for removal.

They come out in an order that is safe to save: removals, then edits, then additions. A row added and then deleted before saving is in neither list, and a cell edited back to what it was is not a change.

| To | Call | Returns |
|---|---|---|
| Add an empty or filled row at the bottom | `add_row(cells, cx)` | `Option<usize>`: the new row's number, `None` if not keeping changes |
| Copy a row | `duplicate_row(row, cx)` | `Option<usize>` |
| Mark a row for removal | `delete_row(row, cx)` | |
| Take back, or bring back, the latest change | `undo(cx)`, `redo(cx)` | `bool`: whether there was one |
| Whether there is anything to take or bring back | `can_undo(cx)`, `can_redo(cx)` | `bool` |
| Throw the changes away | `discard_changes(cx)` | |
| Make them the grid's own, once saved | `accept_changes(cx)` | |
| Start editing a cell from code | `edit_cell(row, column, window, cx)` | |

`undo` returns a `bool`, so in a button handler end the statement: `this.grid.update(cx, |grid, cx| { grid.undo(cx); });`.

`set_cell(row, column, value, cx)` changes what is shown and is never recorded as a change. It is for the one-at-a-time way below, not for making edits from code.

**One at a time** (without `track_changes`): each confirmed edit arrives as `GridEvent::CellEdited(edit)` and the grid is not changed. Save it, then call `grid.set_cell(edit.row, edit.column, edit.value, cx)`.

## Saving to the app's own database

The usual case: a grid over a table in the app's SQLite database. One transaction, so that either every change is saved or none is.

```rust
use orba::data::Database;
use orba::data::rusqlite::{self, types::Value};
use orba::grid::{Cell, RowChange};

/// A cell as a value SQLite can store.
fn sql(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Bool(yes) => Value::Integer((*yes).into()),
        Cell::Int(whole) => Value::Integer(*whole),
        Cell::Float(number) => Value::Real(*number),
        Cell::Text(text) | Cell::Status(text, _) | Cell::Meter(_, text) => Value::Text(text.to_string()),
    }
}

/// Saves a grid's changes to `items (id, name, qty)`, whose columns are
/// in that order in the grid.
fn save(db: &Database, changes: &[RowChange]) -> anyhow::Result<()> {
    const COLUMNS: [&str; 3] = ["id", "name", "qty"];
    db.with(|connection| {
        let transaction = connection.transaction()?;
        for change in changes {
            match change {
                // The row is found by its key as it was before any change.
                RowChange::Delete { before, .. } => {
                    transaction.execute("DELETE FROM items WHERE id = ?1", [sql(&before[0])])?;
                }
                RowChange::Update { before, cells, .. } => {
                    for (column, value) in cells {
                        // Column names come from the app's own list, never from the user.
                        transaction.execute(&format!("UPDATE items SET {} = ?1 WHERE id = ?2", COLUMNS[*column]), [sql(value), sql(&before[0])])?;
                    }
                }
                // The id is left for the database to hand out.
                RowChange::Insert { cells, .. } => {
                    transaction.execute("INSERT INTO items (name, qty) VALUES (?1, ?2)", rusqlite::params![sql(&cells[1]), sql(&cells[2])])?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    })
}
```

After a successful save, load the rows again and `set_data` them (so new rows show the ids they were given), or call `accept_changes(cx)`. If the save fails, leave the changes pending and show the error.

For a table in someone else's database (PostgreSQL, MySQL, SQL Server), build the statements with `db.insert_row`, `update_row` and `delete_row` from `orba::db`, add `.expecting(1)` to each, and run them in one `db.transaction(...)`; `orba::grid::describe(&mut columns, &details)` sets every column's kind from what the database says about it. See [Data](data.md).

## Keys

In a grid that is editable:

| Key | Does |
|---|---|
| Arrows | Move between cells |
| Tab, Shift-Tab | Next and previous cell, confirming an edit |
| Enter, F2 | Edit the cell; Enter again confirms |
| Any character | Edit the cell, starting with that character |
| Space | Tick or clear a checkbox |
| Escape | Give up an edit |
| Backspace, Delete | Empty the cell |
| Cmd-C, Cmd-X, Cmd-V | Copy, cut and paste the cell |
| Cmd-Z, Cmd-Shift-Z | Undo and redo (when keeping changes) |
| Cmd-I, Cmd-D, Cmd-Backspace | Add, duplicate and remove a row (when keeping changes) |
| Cmd-S | Sends `GridEvent::SaveRequested` (when keeping changes) |

Cmd is Ctrl on Windows and Linux. A grid that is not editable copies the chosen row with Cmd-C, unless text is selected elsewhere in the window (a details pane beside it): then the window copies that.

## A log

```rust
use orba::kit::*;
use orba::logs::LogView;

fn logs(window: &mut Window, cx: &mut App) -> Entity<LogView> {
    // Holds the last 50,000 lines and drops the oldest.
    let logs = cx.new(|cx| LogView::new(window, cx).capacity(50_000));
    logs.update(cx, |logs, cx| {
        logs.push("INFO  started", cx);
        logs.extend(["WARN  disk is 90% full", "INFO  done"], cx);
    });
    logs
}
```

It has its own search box, a follow switch that keeps the newest line in view, and a Wrap switch for long lines (`set_wrap`). `text()` is every line held, whatever the search shows, to save or copy.

Lines can be selected with the mouse and copied with Cmd-C; a press on them takes the focus, so this works with or without the app shell. Its Copy button copies every line the search shows (`shown_text()`), including those scrolled out of view, which a drag can't reach. `set_save_name("web-1.log")` adds a Save button that asks where, writes every line held and says how it went (`save` does the same from the app).
