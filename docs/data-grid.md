# Data grids and logs

## A grid

`DataGrid` shows rows in columns. It draws only what is on screen, so two hundred thousand rows are as quick as twenty. Clicking a heading sorts; columns can be resized and reordered.

```rust
use forge::grid::{Cell, DataGrid, GridColumn, GridEvent};
use forge::kit::*;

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

| To | Call |
|---|---|
| Replace everything | `set_data(columns, rows, cx)` |
| Refresh rows, keeping the user's sort and search | `set_rows(rows, cx)` |
| Add a page of rows | `append_rows(rows, cx)` |
| Search every column | `set_filter("text", cx)` |
| Sort from code | `sort_by(Some((column, SortOrder::Ascending)), cx)` |
| Show a placeholder while loading | `set_loading(true, cx)` |
| Choose a row | `select(row, cx)`; read it with `selected(cx)` |
| Export what is on screen | `to_csv(cx)` |

From a local SQLite database: `let (columns, rows) = forge::grid::query(&db, "SELECT ...")?;`. From any database: `forge::grid::from_result(result)`.

## Editing

```rust
use forge::grid::{CellKind, DataGrid, GridColumn};
use forge::kit::*;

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

A column's kind decides its editor: a field for text and numbers (number fields refuse letters), a checkbox, a list, a calendar, a time field. Dates are text in the form `2026-11-27`, times `14:30:00`, date-times `2026-11-27 14:30:00`.

There are two ways to handle edits.

**Keeping changes** (`track_changes(true)`): edits show at once and are marked; rows can be added, duplicated and removed; everything can be undone. The app saves when it chooses:

```rust
use forge::grid::{DataGrid, GridEvent, RowChange};
use forge::kit::*;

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

`add_row(cells, cx)`, `duplicate_row(row, cx)`, `delete_row(row, cx)`, `undo(cx)`, `redo(cx)`, `discard_changes(cx)`. Changes come out in an order that is safe to save: removals, then edits, then additions.

**One at a time** (without `track_changes`): each confirmed edit arrives as `GridEvent::CellEdited(edit)` and the grid is not changed. Save it, then call `grid.set_cell(edit.row, edit.column, edit.value, cx)`.

The grid's keys (arrows, Tab, Enter or typing to edit, Backspace to empty, Cmd-C/X/V, Cmd-Z, Cmd-I/D/Backspace for rows, Cmd-S) are listed on `forge::grid::init`.

For a table in a database, `forge::grid::describe(&mut columns, &details)` sets every column's kind from what the database says about it. See [Data](data.md), and `examples/dbclient` in the Forge repository for a complete database client.

## A log

```rust
use forge::kit::*;
use forge::logs::LogView;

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

It has its own search box and a follow switch that keeps the newest line in view.
