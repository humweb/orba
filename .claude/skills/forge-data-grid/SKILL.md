---
name: forge-data-grid
description: Show, search, sort or edit tabular data in a Forge app with DataGrid, including typed cell editors, adding and deleting rows, undo, saving changes to a database, and log views. Use for tables, admin consoles, database tools and dashboards.
---

# Data grids

Read `docs/data-grid.md`. It covers loading data, the events, the two ways of handling edits, and `LogView`.

## A grid with search

```rust
use forge::grid::{DataGrid, GridColumn, GridEvent};
use forge::kit::*;
use forge::ui::input::{Input, InputEvent, InputState};
use forge::ui::{Sizable as _, StyledExt as _};

struct Orders {
    grid: Entity<DataGrid>,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Orders {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        grid.update(cx, |grid, cx| {
            let columns = vec![GridColumn::new("id", "ID"), GridColumn::new("customer", "Customer").width(240.), GridColumn::new("total", "Total")];
            let rows = vec![vec![1.into(), "Ada".into(), 19.99.into()], vec![2.into(), "Grace".into(), 5.into()]];
            grid.set_data(columns, rows, cx);
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscriptions = vec![
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = search.read(cx).value().to_string();
                    this.grid.update(cx, |grid, cx| grid.set_filter(&text, cx));
                }
            }),
            cx.subscribe(&grid, |_, _, event: &GridEvent, _| {
                if let GridEvent::RowSelected(_row) = event {}
            }),
        ];
        Self { grid, search, _subscriptions: subscriptions }
    }
}

impl Render for Orders {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().child(div().p_2().child(Input::new(&self.search).small())).child(div().flex_1().min_h_0().child(self.grid.clone()))
    }
}
```

## What to remember

- A row is a `Vec<Cell>`; values convert with `.into()`; no value is `Cell::Null`.
- Rows are numbered as they were given, not as they are sorted on screen. Events and `grid.row(n, cx)` use that number.
- The grid needs a parent with a size: `div().flex_1().min_h_0().child(grid)` inside a column.
- Load slow data in `cx.spawn`, with `grid.set_loading(true, cx)` meanwhile, then `set_data`.
- Refresh on a timer with `set_rows`, which keeps the user's sort, search and place.
- For editing, give each column a `CellKind` and call `set_editable(true, cx)`. To let the user make several changes and save them together, call `track_changes(true, cx)` and read `grid.changes(cx)` when saving; call `accept_changes(cx)` once saved, or reload the rows.
- Saving to the app's own SQLite database: the guide's "Saving to the app's own database" section has the whole function, one transaction over `RowChange`s. Copy it.
- Saving to someone else's database (`forge::db`): `db.insert_row` / `update_row` / `delete_row`, each `.expecting(1)`, in one `db.transaction(...)`.
- `set_cell` is never recorded as a change. `set_data` and `set_rows` drop pending changes.
- `undo`, `redo` return `bool`; `add_row`, `duplicate_row` return `Option<usize>`. In a `cx.listener` handler, end the call with `;` inside a block.
- Never paste a cell's value into SQL. Bind it.
- Testing a grid is in `docs/testing.md`: `edit_cell`, then `cmd-a`, type, `enter`.
