//! The data grid and the log viewer, in a headless window.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use orba::grid::{Cell, CellEdit, CellKind, DataGrid, GridColumn, GridEvent, RowChange, SortOrder};
use orba::logs::LogView;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, Render, SharedString, TestAppContext, Window, WindowBounds, WindowOptions, px, size};

fn open<V: Render>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        orba::grid::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(900.), px(600.)) })),
            ..Default::default()
        };
        let (window, view) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx))).unwrap();
        (window, view)
    })
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .unwrap()
}

fn people() -> (Vec<GridColumn>, Vec<Vec<Cell>>) {
    let columns = vec![GridColumn::new("name", "Name").fixed(), GridColumn::new("team", "Team"), GridColumn::new("age", "Age"), GridColumn::new("active", "Active")];
    let rows = vec![
        vec!["grace".into(), "Compilers".into(), 85.into(), true.into()],
        vec!["Ada".into(), "Engines".into(), 36.into(), true.into()],
        vec!["linus".into(), "Kernels".into(), Cell::Null, false.into()],
        vec!["Barbara".into(), "Compilers".into(), 36.5.into(), true.into()],
        // A short row is padded out.
        vec!["Edsger".into()],
    ];
    (columns, rows)
}

fn grid(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DataGrid>) {
    let (window, grid) = open(cx, DataGrid::new);
    let (columns, rows) = people();
    grid.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
    (window, grid)
}

/// The first cell of each row on screen, top to bottom.
fn names(cx: &mut TestAppContext, grid: &Entity<DataGrid>) -> Vec<String> {
    grid.read_with(cx, |grid, cx| grid.shown_rows(cx).into_iter().map(|row| grid.row(row, cx).unwrap()[0].text().to_string()).collect())
}

#[gpui_kit::test]
fn the_grid_shows_its_rows_and_says_how_many(cx: &mut TestAppContext) {
    let (window, grid) = grid(cx);
    assert_eq!(names(cx, &grid), ["grace", "Ada", "linus", "Barbara", "Edsger"]);
    in_window(cx, window, |window, _| {
        assert_eq!(window.find("orba-grid-count").label(), Some("5 rows"));
        // The cells are really on screen, each readable by name.
        for cell in ["Ada", "Kernels", "36.5", "true"] {
            assert!(!window.find_all_by_label(cell).is_empty(), "{cell} should be showing");
        }
        // Nothing where there is no value, including the padded row.
        assert!(window.find_all_by_label("NULL").len() >= 4);
    });
    grid.read_with(cx, |grid, cx| {
        assert_eq!(grid.row(4, cx).unwrap(), vec![Cell::from("Edsger"), Cell::Null, Cell::Null, Cell::Null]);
        assert_eq!(grid.columns(cx).len(), 4);
    });
}

#[gpui_kit::test]
fn sorting_orders_by_the_kind_of_value_and_keeps_ties_as_given(cx: &mut TestAppContext) {
    let (_, grid) = grid(cx);
    let sort = |cx: &mut TestAppContext, sort| grid.update(cx, |grid, cx| grid.sort_by(sort, cx));

    // Text without regard to case.
    sort(cx, Some((0, SortOrder::Ascending)));
    assert_eq!(names(cx, &grid), ["Ada", "Barbara", "Edsger", "grace", "linus"]);
    sort(cx, Some((0, SortOrder::Descending)));
    assert_eq!(names(cx, &grid), ["linus", "grace", "Edsger", "Barbara", "Ada"]);

    // Numbers by size, whole and fractional together, with no value first.
    sort(cx, Some((2, SortOrder::Ascending)));
    assert_eq!(names(cx, &grid), ["linus", "Edsger", "Ada", "Barbara", "grace"]);

    // Rows that tie stay in the order they were given.
    sort(cx, Some((1, SortOrder::Ascending)));
    assert_eq!(names(cx, &grid), ["Edsger", "grace", "Barbara", "Ada", "linus"]);

    // False before true.
    sort(cx, Some((3, SortOrder::Ascending)));
    assert_eq!(names(cx, &grid)[..2], ["Edsger", "linus"]);

    sort(cx, None);
    assert_eq!(names(cx, &grid), ["grace", "Ada", "linus", "Barbara", "Edsger"]);
    // A column that is not there is ignored rather than a crash.
    sort(cx, Some((99, SortOrder::Ascending)));
    assert_eq!(names(cx, &grid).len(), 5);
}

#[gpui_kit::test]
fn searching_narrows_the_rows_and_keeps_the_sort_and_selection(cx: &mut TestAppContext) {
    let (window, grid) = grid(cx);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let seen = chosen.clone();
    cx.update(|cx| cx.subscribe(&grid, move |_, event: &GridEvent, _| seen.borrow_mut().push(event.clone())).detach());

    grid.update(cx, |grid, cx| {
        grid.sort_by(Some((0, SortOrder::Ascending)), cx);
        // Rows are named by where they were given, not where they show.
        grid.select(3, cx);
    });
    assert_eq!(*chosen.borrow(), [GridEvent::RowSelected(3)]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(3));

    // Any column, any case, every word.
    grid.update(cx, |grid, cx| grid.set_filter("  COMPILERS ", cx));
    assert_eq!(names(cx, &grid), ["Barbara", "grace"]);
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-count").label(), Some("2 of 5 rows")));
    // Barbara is still showing, so still chosen.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(3));

    grid.update(cx, |grid, cx| grid.set_filter("compilers 85", cx));
    assert_eq!(names(cx, &grid), ["grace"]);
    // Barbara is hidden now, so nothing is chosen, and a hidden row cannot be.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), None);
    grid.update(cx, |grid, cx| grid.select(3, cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), None);

    grid.update(cx, |grid, cx| grid.set_filter("no such person", cx));
    assert!(names(cx, &grid).is_empty());
    grid.update(cx, |grid, cx| grid.set_filter("", cx));
    assert_eq!(names(cx, &grid), ["Ada", "Barbara", "Edsger", "grace", "linus"]);
}

#[gpui_kit::test]
fn fresh_rows_keep_the_view_while_new_data_resets_it(cx: &mut TestAppContext) {
    let (_, grid) = grid(cx);
    grid.update(cx, |grid, cx| {
        grid.sort_by(Some((0, SortOrder::Descending)), cx);
        grid.set_filter("a", cx);
    });

    // A refresh: same columns, new rows, same sort and search.
    grid.update(cx, |grid, cx| grid.set_rows(vec![vec!["Zed".into()], vec!["Alan".into(), "Machines".into(), 41.into()], vec!["Mary".into()]], cx));
    assert_eq!(names(cx, &grid), ["Mary", "Alan"]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 3);

    // Different data altogether: the sort goes, the search stays.
    grid.update(cx, |grid, cx| grid.set_data(vec![GridColumn::new("k", "Key")], vec![vec!["b".into()], vec!["a".into()], vec!["c".into()]], cx));
    assert_eq!(names(cx, &grid), ["a"]);
    grid.update(cx, |grid, cx| grid.set_filter("", cx));
    assert_eq!(names(cx, &grid), ["b", "a", "c"]);
}

#[gpui_kit::test]
fn what_is_on_screen_can_be_exported_as_csv(cx: &mut TestAppContext) {
    let (_, grid) = open(cx, DataGrid::new);
    grid.update(cx, |grid, cx| {
        grid.set_data(
            vec![GridColumn::new("name", "Name"), GridColumn::new("note", "Note, if any")],
            vec![
                vec!["plain".into(), Cell::Null],
                vec!["with, comma".into(), "said \"hi\"".into()],
                vec!["hidden".into(), "x".into()],
                vec!["two\nparts".into(), 3.into()],
            ],
            cx,
        );
        grid.set_filter("a", cx);
        grid.sort_by(Some((0, SortOrder::Descending)), cx);
    });
    let csv = grid.read_with(cx, |grid, cx| grid.to_csv(cx));
    assert_eq!(csv, "Name,\"Note, if any\"\n\"with, comma\",\"said \"\"hi\"\"\"\n\"two\nparts\",3\nplain,\n");
}

#[gpui_kit::test]
fn a_hundred_thousand_rows_stay_quick(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, DataGrid::new);
    let rows: Vec<Vec<Cell>> = (0..100_000i64).map(|n| vec![format!("pod-{n:06}").into(), (n % 977).into(), (n % 3 == 0).into()]).collect();
    let started = Instant::now();
    grid.update(cx, |grid, cx| {
        grid.set_data(vec![GridColumn::new("name", "Name"), GridColumn::new("restarts", "Restarts"), GridColumn::new("ready", "Ready")], rows, cx);
        grid.sort_by(Some((1, SortOrder::Descending)), cx);
        grid.set_filter("pod-0999", cx);
    });
    // Only the rows on screen are drawn, however many there are.
    let drawn = in_window(cx, window, |window, _| window.elements().len());
    let took = started.elapsed();

    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_count(cx))), (100_000, 100));
    assert!(drawn < 2_000, "{drawn} elements were drawn for 100 matching rows");
    // Generous: this is an unoptimized build on a busy machine.
    assert!(took.as_secs() < 20, "loading, sorting, searching and drawing took {took:?}");
}

fn logs(cx: &mut TestAppContext, capacity: usize) -> (AnyWindowHandle, Entity<LogView>) {
    open(cx, move |window, cx| LogView::new(window, cx).capacity(capacity))
}

fn label(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> String {
    in_window(cx, window, |window, _| window.find(id).label().unwrap_or_default().to_owned())
}

#[gpui_kit::test]
fn the_log_view_holds_a_fixed_number_of_lines_and_drops_the_oldest(cx: &mut TestAppContext) {
    let (window, logs) = logs(cx, 5);
    logs.update(cx, |logs, cx| {
        logs.push("one\ntwo", cx);
        logs.extend(["three", "four"], cx);
    });
    assert_eq!(label(cx, window, "orba-logs-count"), "4 lines");

    logs.update(cx, |logs, cx| logs.extend((5..=8).map(|n| format!("line {n}")), cx));
    logs.read_with(cx, |logs, _| {
        assert_eq!((logs.len(), logs.dropped()), (5, 3));
        assert_eq!(logs.shown(), ["four", "line 5", "line 6", "line 7", "line 8"]);
    });
    assert_eq!(label(cx, window, "orba-logs-count"), "5 lines, 3 older dropped");

    in_window(cx, window, |window, cx| window.click("orba-logs-clear", cx));
    logs.read_with(cx, |logs, _| assert!(logs.is_empty() && logs.dropped() == 0));
}

#[gpui_kit::test]
fn filtering_a_running_log_keeps_up_with_new_and_dropped_lines(cx: &mut TestAppContext) {
    let (window, logs) = logs(cx, 4);
    logs.update(cx, |logs, cx| {
        logs.extend(["INFO started", "ERROR disk full", "INFO request ok"], cx);
        logs.set_filter("error", cx);
    });
    assert_eq!(logs.read_with(cx, |logs, _| logs.shown()), ["ERROR disk full"]);
    assert_eq!(label(cx, window, "orba-logs-count"), "1 of 3 lines");

    // Lines keep arriving: matching ones show, and one that matched is
    // dropped off the front when the view is full.
    logs.update(cx, |logs, cx| logs.extend(["Error: timeout", "INFO retrying", "INFO ok"], cx));
    logs.read_with(cx, |logs, _| {
        assert_eq!(logs.len(), 4);
        assert_eq!(logs.shown(), ["Error: timeout"]);
    });

    logs.update(cx, |logs, cx| logs.set_filter("", cx));
    assert_eq!(logs.read_with(cx, |logs, _| logs.shown()), ["INFO request ok", "Error: timeout", "INFO retrying", "INFO ok"]);
}

#[gpui_kit::test]
fn typing_in_the_log_search_filters_and_follow_can_be_switched_off(cx: &mut TestAppContext) {
    let (window, logs) = logs(cx, 100);
    logs.update(cx, |logs, cx| logs.extend(["alpha", "beta", "alphabet"], cx));

    in_window(cx, window, |window, cx| {
        window.click("orba-logs-filter", cx);
        window.input("alpha", cx);
    });
    cx.run_until_parked();
    assert_eq!(logs.read_with(cx, |logs, _| logs.shown()), ["alpha", "alphabet"]);

    assert!(logs.read_with(cx, |logs, _| logs.is_following()));
    in_window(cx, window, |window, cx| window.click("orba-logs-follow", cx));
    assert!(!logs.read_with(cx, |logs, _| logs.is_following()));
}

#[cfg(feature = "sqlite")]
#[test]
fn a_sql_query_comes_back_ready_for_the_grid() {
    use orba::data::Database;
    let db = Database::open_in_memory().unwrap();
    db.with(|c| {
        c.execute_batch(
            "CREATE TABLE pets (name TEXT, legs INTEGER, weight REAL, photo BLOB, note TEXT);
             INSERT INTO pets VALUES ('Rex', 4, 31.5, x'010203', NULL), ('Polly', 2, 0.4, NULL, 'talks');",
        )?;
        Ok(())
    })
    .unwrap();

    let (columns, rows) = orba::grid::query(&db, "SELECT name, legs, weight, photo, note, legs * 2 AS doubled FROM pets ORDER BY name").unwrap();

    assert_eq!(columns.iter().map(|column| column.title.as_ref()).collect::<Vec<_>>(), ["name", "legs", "weight", "photo", "note", "doubled"]);
    assert_eq!(rows[0], vec![Cell::from("Polly"), 2.into(), 0.4.into(), Cell::Null, "talks".into(), 4.into()]);
    assert_eq!(rows[1], vec![Cell::from("Rex"), 4.into(), 31.5.into(), "<3 bytes>".into(), Cell::Null, 8.into()]);
    // Two result columns with one name stay distinct.
    let (columns, _) = orba::grid::query(&db, "SELECT name, name FROM pets").unwrap();
    assert_ne!(columns[0].key, columns[1].key);
    // A mistake in the SQL is an error to show, not a crash.
    let error = orba::grid::query(&db, "SELEC nonsense").unwrap_err().to_string();
    assert!(error.contains("syntax error"), "{error}");
}

#[gpui_kit::test]
fn typing_a_search_letter_by_letter_gives_the_same_rows_as_typing_it_at_once(cx: &mut TestAppContext) {
    let rows = |n: i64| -> Vec<Vec<Cell>> {
        (0..n).map(|i| vec![format!("item {} {}", i % 37, ["Alpha", "beta", "GAMMA"][i as usize % 3]).into(), (i % 11).into(), (i % 4 == 0).into()]).collect()
    };
    let columns = || vec![GridColumn::new("a", "A"), GridColumn::new("b", "B"), GridColumn::new("c", "C")];
    let (_, typed) = open(cx, DataGrid::new);
    let (_, fresh) = open(cx, DataGrid::new);
    for grid in [&typed, &fresh] {
        grid.update(cx, |grid, cx| {
            grid.set_data(columns(), rows(3000), cx);
            grid.sort_by(Some((1, SortOrder::Descending)), cx);
        });
    }

    // Each longer search starts from the rows the shorter one left.
    for search in ["i", "it", "item 1", "item 1 al", "item 1 alpha", "item 1 alpha tr", "item 1 alpha true"] {
        typed.update(cx, |grid, cx| grid.set_filter(search, cx));
        fresh.update(cx, |grid, cx| {
            grid.set_filter("", cx);
            grid.set_filter(search, cx);
        });
        let (a, b) = (typed.read_with(cx, |grid, cx| grid.shown_rows(cx)), fresh.read_with(cx, |grid, cx| grid.shown_rows(cx)));
        assert_eq!(a, b, "searching {search:?}");
        assert!(!a.is_empty(), "{search:?} should match something");
    }
    // Deleting a letter widens the search again.
    typed.update(cx, |grid, cx| grid.set_filter("item 1 alpha", cx));
    let widened = typed.read_with(cx, |grid, cx| grid.shown_count(cx));
    typed.update(cx, |grid, cx| grid.set_filter("item 1 alpha true", cx));
    assert!(typed.read_with(cx, |grid, cx| grid.shown_count(cx)) < widened);

    // Changing the sort under a search, and the rows under both, stays right.
    typed.update(cx, |grid, cx| grid.sort_by(Some((0, SortOrder::Ascending)), cx));
    fresh.update(cx, |grid, cx| grid.sort_by(Some((0, SortOrder::Ascending)), cx));
    assert_eq!(typed.read_with(cx, |grid, cx| grid.shown_rows(cx)), fresh.read_with(cx, |grid, cx| grid.shown_rows(cx)));
    typed.update(cx, |grid, cx| grid.set_rows(rows(500), cx));
    assert!(typed.read_with(cx, |grid, cx| grid.shown_rows(cx)).iter().all(|&row| row < 500));
    // A word must sit within one cell: it cannot straddle two.
    typed.update(cx, |grid, cx| grid.set_filter("alpha0", cx));
    assert_eq!(typed.read_with(cx, |grid, cx| grid.shown_count(cx)), 0);
}

#[gpui_kit::test]
fn rows_that_tie_keep_their_given_order_in_both_directions(cx: &mut TestAppContext) {
    let (_, grid) = open(cx, DataGrid::new);
    let rows: Vec<Vec<Cell>> = [("d", 2), ("a", 1), ("c", 2), ("b", 1), ("e", 2)].iter().map(|(name, group)| vec![(*name).into(), (*group).into()]).collect();
    grid.update(cx, |grid, cx| grid.set_data(vec![GridColumn::new("n", "Name"), GridColumn::new("g", "Group")], rows, cx));

    grid.update(cx, |grid, cx| grid.sort_by(Some((1, SortOrder::Ascending)), cx));
    assert_eq!(names(cx, &grid), ["a", "b", "d", "c", "e"]);
    grid.update(cx, |grid, cx| grid.sort_by(Some((1, SortOrder::Descending)), cx));
    assert_eq!(names(cx, &grid), ["d", "c", "e", "a", "b"]);
    // Sorting again by something else starts from the order given, not from the last sort.
    grid.update(cx, |grid, cx| grid.sort_by(Some((1, SortOrder::Ascending)), cx));
    assert_eq!(names(cx, &grid), ["a", "b", "d", "c", "e"]);
}

#[gpui_kit::test]
fn rows_can_be_added_a_page_at_a_time_without_losing_the_view(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, DataGrid::new);
    let page = |from: i64| -> Vec<Vec<Cell>> { (from..from + 3).map(|n| vec![format!("row {n}").into(), (100 - n).into()]).collect() };
    grid.update(cx, |grid, cx| {
        grid.set_data(vec![GridColumn::new("name", "Name"), GridColumn::new("score", "Score")], page(0), cx);
        grid.sort_by(Some((1, SortOrder::Ascending)), cx);
        grid.select(0, cx);
    });
    assert_eq!(names(cx, &grid), ["row 2", "row 1", "row 0"]);

    grid.update(cx, |grid, cx| grid.append_rows(page(3), cx));

    // The new rows take their place in the sort, and the chosen row stays chosen.
    assert_eq!(names(cx, &grid), ["row 5", "row 4", "row 3", "row 2", "row 1", "row 0"]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(0));
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-count").label(), Some("6 rows")));

    // A search in force applies to what arrives later too.
    grid.update(cx, |grid, cx| {
        grid.set_filter("row 7", cx);
        grid.append_rows(page(6), cx);
    });
    // "row 3" also matches: its score, 97, has a 7 in it.
    assert_eq!(names(cx, &grid), ["row 7", "row 3"]);
}

#[test]
fn a_result_from_any_database_becomes_grid_data() {
    use orba::db::{QueryResult, Value};
    let result = QueryResult {
        columns: vec!["id".into(), "id".into(), "photo".into()],
        rows: vec![vec![Value::Int(1), Value::Text("a".into()), Value::Bytes(2048)], vec![Value::Float(1.5), Value::Null, Value::Bool(true)]],
        affected: None,
    };
    let (columns, rows) = orba::grid::from_result(result);
    assert_eq!(columns.iter().map(|column| column.title.as_ref()).collect::<Vec<_>>(), ["id", "id", "photo"]);
    assert_ne!(columns[0].key, columns[1].key);
    assert_eq!(rows[0], vec![Cell::Int(1), Cell::from("a"), Cell::from("<2048 bytes>")]);
    assert_eq!(rows[1], vec![Cell::Float(1.5), Cell::Null, Cell::Bool(true)]);
}

/// A grid of people that can be edited, except for its id, and the edits it reports.
fn editable(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DataGrid>, Rc<RefCell<Vec<CellEdit>>>) {
    let (window, grid) = open(cx, DataGrid::new);
    let columns = vec![GridColumn::new("id", "ID").read_only(), GridColumn::new("name", "Name"), GridColumn::new("age", "Age"), GridColumn::new("note", "Note")];
    let rows = vec![
        vec![1.into(), "grace".into(), 85.into(), Cell::Null],
        vec![2.into(), "Ada".into(), 36.into(), "first".into()],
        vec![3.into(), "linus".into(), 54.into(), Cell::Null],
    ];
    grid.update(cx, |grid, cx| {
        grid.set_data(columns, rows, cx);
        grid.set_editable(true, cx);
    });
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = edits.clone();
    cx.update(|cx| {
        cx.subscribe(&grid, move |_, event: &GridEvent, _| {
            if let GridEvent::CellEdited(edit) = event {
                seen.borrow_mut().push(edit.clone());
            }
        })
        .detach()
    });
    (window, grid, edits)
}

/// The id of the cell at a row (as given) and column.
fn cell(row: usize, column: usize) -> (&'static str, usize) {
    ("orba-grid-cell", row * 4096 + column)
}

fn type_and(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, key: &str) {
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input(text, cx);
        window.press(key, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn double_clicking_a_cell_edits_it_and_enter_reports_the_change(cx: &mut TestAppContext) {
    let (window, grid, edits) = editable(cx);
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // A single click chooses the row and edits nothing.
    in_window(cx, window, |window, cx| window.click(cell(1, 1), cx));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));

    in_window(cx, window, |window, cx| window.double_click(cell(1, 1), cx));
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    // The field starts with what the cell holds.
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("Ada")));
    type_and(cx, window, "Ada Lovelace", "enter");

    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(*edits.borrow(), [CellEdit::new(1, 1, "name", "Ada Lovelace".into())]);
    // The grid waits to be told the change was saved.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(1, cx).unwrap()[1].clone()), Cell::from("Ada"));
    grid.update(cx, |grid, cx| grid.set_cell(1, 1, "Ada Lovelace".into(), cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(1, cx).unwrap()[1].clone()), Cell::from("Ada Lovelace"));
    in_window(cx, window, |window, _| assert_eq!(window.find(cell(1, 1)).label(), Some("Ada Lovelace")));
}

#[gpui_kit::test]
fn escape_gives_up_an_edit_and_typing_nothing_new_is_not_one(cx: &mut TestAppContext) {
    let (window, grid, edits) = editable(cx);

    in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
    type_and(cx, window, "something else", "escape");
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert!(edits.borrow().is_empty());
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(0, cx).unwrap()[1].clone()), Cell::from("grace"));

    // Confirming the same text changes nothing, for a value and for no value.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
    type_and(cx, window, "grace", "enter");
    in_window(cx, window, |window, cx| window.double_click(cell(0, 3), cx));
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("")));
    in_window(cx, window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert!(edits.borrow().is_empty());
}

#[gpui_kit::test]
fn clicking_away_confirms_and_read_only_cells_cannot_be_edited(cx: &mut TestAppContext) {
    let (window, grid, edits) = editable(cx);

    in_window(cx, window, |window, cx| window.double_click(cell(2, 2), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("55", cx);
        // Elsewhere in the grid.
        window.click(cell(0, 1), cx);
    });
    cx.run_until_parked();
    assert_eq!(*edits.borrow(), [CellEdit::new(2, 2, "age", 55.into())]);

    // The id column was marked read-only: it has nothing to double-click,
    // and asking for it in code does nothing either.
    assert!(in_window(cx, window, |window, _| window.find_all(cell(0, 0)).is_empty()));
    cx.update_window(window, |_, window, cx| grid.update(cx, |grid, cx| grid.edit_cell(0, 0, window, cx))).unwrap();
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // A grid is not editable until it is said to be.
    grid.update(cx, |grid, cx| grid.set_editable(false, cx));
    assert!(in_window(cx, window, |window, _| window.find_all(cell(0, 1)).is_empty()));
    cx.update_window(window, |_, window, cx| grid.update(cx, |grid, cx| grid.edit_cell(0, 1, window, cx))).unwrap();
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
}

#[gpui_kit::test]
fn an_edit_names_the_row_as_given_whatever_the_sort_or_search(cx: &mut TestAppContext) {
    let (window, grid, edits) = editable(cx);
    grid.update(cx, |grid, cx| {
        grid.sort_by(Some((2, SortOrder::Ascending)), cx);
        grid.set_filter("s", cx);
    });
    // On screen, by age: Ada (36, whose note has an "s") then linus (54).
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [1, 2]);

    // Ada is first on screen but was given second.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 2), cx));
    type_and(cx, window, "90", "enter");
    assert_eq!(edits.borrow()[0], CellEdit::new(1, 2, "age", 90.into()));

    // Once saved, the row takes its new place in the sort and stays chosen.
    let value = edits.borrow()[0].value.clone();
    grid.update(cx, |grid, cx| {
        grid.select(1, cx);
        grid.set_cell(1, 2, value, cx);
    });
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [2, 1]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));
    // New data ends any edit in progress.
    in_window(cx, window, |window, cx| window.double_click(cell(2, 1), cx));
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    grid.update(cx, |grid, cx| grid.set_rows(vec![vec![9.into(), "new".into(), 1.into(), Cell::Null]], cx));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
}

#[test]
fn what_was_typed_becomes_the_kind_of_value_the_cell_held() {
    let typed = |text: &str, before: Cell| CellKind::Auto.read(text, &before).unwrap();
    // A number stays a number, whole or not.
    assert_eq!(typed("42", Cell::Int(1)), Cell::Int(42));
    assert_eq!(typed(" 19.5 ", Cell::Float(1.0)), Cell::Float(19.5));
    assert_eq!(typed("7", Cell::Float(1.0)), Cell::Int(7));
    // Text stays text, even when it looks like something else, and keeps its spaces.
    assert_eq!(typed("42", Cell::from("x")), Cell::from("42"));
    assert_eq!(typed(" ", Cell::from("x")), Cell::from(" "));
    assert_eq!(typed("", Cell::from("x")), Cell::from(""));
    assert_eq!(typed("TRUE", Cell::Bool(false)), Cell::Bool(true));
    assert_eq!(typed("0", Cell::Bool(true)), Cell::Bool(false));
    // Emptying a cell that held a number, or typing NULL, means no value.
    assert_eq!(typed("", Cell::Int(1)), Cell::Null);
    assert_eq!(typed("null", Cell::Bool(true)), Cell::Null);
    // A cell with no value takes a number if one is typed, text otherwise.
    assert_eq!(typed("3", Cell::Null), Cell::Int(3));
    assert_eq!(typed("soon", Cell::Null), Cell::from("soon"));
    // Something that is not a number, typed where a number was, is kept as typed for the app to refuse.
    assert_eq!(typed("abc", Cell::Int(1)), Cell::from("abc"));
}

#[test]
fn a_column_that_says_what_it_holds_reads_only_that() {
    let read = |kind: CellKind, text: &str| kind.read(text, &Cell::Null);
    assert_eq!(read(CellKind::Text, "42"), Some(Cell::from("42")));
    assert_eq!(read(CellKind::Text, ""), Some(Cell::from("")));
    assert_eq!(read(CellKind::Integer, " 42 "), Some(Cell::Int(42)));
    assert_eq!(read(CellKind::Integer, "4.2"), None);
    assert_eq!(read(CellKind::Integer, "-"), None);
    // Longer than the machine's own whole numbers: kept as written.
    assert_eq!(read(CellKind::Integer, "123456789012345678901234567890"), Some(Cell::from("123456789012345678901234567890")));
    assert_eq!(read(CellKind::Decimal, "19.99"), Some(Cell::Float(19.99)));
    assert_eq!(read(CellKind::Decimal, "7"), Some(Cell::Int(7)));
    // More digits than a float keeps: kept as written, not rounded.
    assert_eq!(read(CellKind::Decimal, "0.1234567890123456789"), Some(Cell::from("0.1234567890123456789")));
    assert_eq!(read(CellKind::Decimal, "1.2.3"), None);
    assert_eq!(read(CellKind::Bool, "yes"), Some(Cell::Bool(true)));
    assert_eq!(read(CellKind::Bool, "maybe"), None);
    assert_eq!(read(CellKind::Date, "2024-02-29"), Some(Cell::from("2024-02-29")));
    // Not a day that exists.
    assert_eq!(read(CellKind::Date, "2026-02-30"), None);
    assert_eq!(read(CellKind::Date, "tomorrow"), None);
    assert_eq!(read(CellKind::Time, "14:30:00"), Some(Cell::from("14:30:00")));
    assert_eq!(read(CellKind::Time, "25:00:00"), None);
    assert_eq!(read(CellKind::DateTime, "2026-11-27 14:30:00"), Some(Cell::from("2026-11-27 14:30:00")));
    assert_eq!(read(CellKind::DateTime, "2026-11-27 14:30:00.25+00"), Some(Cell::from("2026-11-27 14:30:00.25+00")));
    assert_eq!(read(CellKind::DateTime, "2026-13-01 00:00:00"), None);
    // Nothing typed is no value, for everything but text.
    for kind in [CellKind::Integer, CellKind::Decimal, CellKind::Bool, CellKind::Date, CellKind::Time, CellKind::DateTime] {
        assert_eq!(read(kind, "  "), Some(Cell::Null));
    }
}

/// A grid of orders with a column of every kind, and the edits it reports.
fn orders(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DataGrid>, Rc<RefCell<Vec<CellEdit>>>) {
    let (window, grid) = open(cx, DataGrid::new);
    let columns = vec![
        GridColumn::new("id", "ID").read_only().generated(),
        GridColumn::new("qty", "Qty").kind(CellKind::Integer),
        GridColumn::new("price", "Price").kind(CellKind::Decimal),
        GridColumn::new("paid", "Paid").kind(CellKind::Bool).nullable(),
        GridColumn::new("status", "Status").kind(CellKind::Choice(vec!["new".into(), "packed".into(), "sent".into()])).nullable(),
        GridColumn::new("due", "Due").kind(CellKind::Date),
        GridColumn::new("seen", "Seen").kind(CellKind::DateTime),
        GridColumn::new("at", "At").kind(CellKind::Time),
        GridColumn::new("note", "Note").kind(CellKind::Text).nullable(),
    ];
    let rows = vec![
        vec![1.into(), 2.into(), 9.5.into(), Cell::Null, "new".into(), "2026-11-10".into(), "2026-11-10 08:15:00".into(), "09:30:00".into(), "fragile".into()],
        vec![2.into(), 1.into(), 20.into(), true.into(), "sent".into(), Cell::Null, Cell::Null, Cell::Null, Cell::Null],
        vec![3.into(), 7.into(), 3.25.into(), false.into(), "packed".into(), "2026-12-01".into(), Cell::Null, "23:59:59".into(), "".into()],
    ];
    grid.update(cx, |grid, cx| {
        grid.set_data(columns, rows, cx);
        grid.set_editable(true, cx);
    });
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = edits.clone();
    cx.update(|cx| {
        cx.subscribe(&grid, move |_, event: &GridEvent, _| {
            if let GridEvent::CellEdited(edit) = event {
                seen.borrow_mut().push(edit.clone());
            }
        })
        .detach()
    });
    (window, grid, edits)
}

/// Clicks the one element with this label.
fn click_label(window: &mut Window, label: &str, cx: &mut App) {
    let id = window.find_by_label(label).path().last().expect("an element with an id").clone();
    window.click(id, cx);
}

/// The value of the latest edit, which is then forgotten.
fn latest(edits: &Rc<RefCell<Vec<CellEdit>>>) -> Option<(usize, usize, Cell)> {
    let edit = edits.borrow_mut().pop()?;
    assert!(edits.borrow().is_empty(), "more than one edit: {:?}", edits.borrow());
    Some((edit.row, edit.column, edit.value))
}

#[gpui_kit::test]
fn number_cells_take_only_numbers(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("1", cx);
        // Neither a letter nor a point belongs in a whole number.
        window.input("x", cx);
        window.input(".", cx);
        window.input("2", cx);
        assert_eq!(window.find("orba-grid-edit").value(), Some("12"));
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 1, Cell::Int(12))));

    in_window(cx, window, |window, cx| window.double_click(cell(0, 2), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        for key in ["-", "7", ".", "2", ".", "5", "e"] {
            window.input(key, cx);
        }
        // One point, and no letters.
        assert_eq!(window.find("orba-grid-edit").value(), Some("-7.25"));
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 2, Cell::Float(-7.25))));

    // Emptied, a number is no value.
    in_window(cx, window, |window, cx| window.double_click(cell(2, 1), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((2, 1, Cell::Null)));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
}

#[gpui_kit::test]
fn a_true_or_false_cell_is_a_checkbox_that_one_click_changes(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);
    let check = |row: usize| ("orba-grid-check", row * 4096 + 3);
    let click = |cx: &mut TestAppContext, row: usize| {
        in_window(cx, window, |window, cx| window.click(check(row), cx));
        cx.run_until_parked();
    };
    // There is no text to double-click in that column.
    assert!(in_window(cx, window, |window, _| window.find_all(cell(0, 3)).is_empty()));

    // No value becomes true, true becomes false, and false, where no value
    // is allowed, becomes no value again.
    click(cx, 0);
    assert_eq!(latest(&edits), Some((0, 3, Cell::Bool(true))));
    click(cx, 1);
    assert_eq!(latest(&edits), Some((1, 3, Cell::Bool(false))));
    click(cx, 2);
    assert_eq!(latest(&edits), Some((2, 3, Cell::Null)));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Where true and false are kept as 1 and 0, they stay so.
    grid.update(cx, |grid, cx| grid.set_cell(1, 3, Cell::Int(1), cx));
    click(cx, 1);
    assert_eq!(latest(&edits), Some((1, 3, Cell::Int(0))));
}

#[gpui_kit::test]
fn a_choice_cell_opens_a_list_to_pick_from(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);
    let choice = |index: usize| ("orba-grid-choice", index);

    in_window(cx, window, |window, cx| window.double_click(cell(0, 4), cx));
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    // The choices, then no value, since the column allows it.
    let labels: Vec<String> = in_window(cx, window, |window, _| (0..4).map(|index| window.find(choice(index)).label().unwrap().to_string()).collect());
    assert_eq!(labels, ["new", "packed", "sent", "NULL"]);
    in_window(cx, window, |window, cx| window.click(choice(2), cx));
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 4, Cell::from("sent"))));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // By keyboard: the list opens on what the cell holds, the arrows move, Enter takes.
    in_window(cx, window, |window, cx| window.double_click(cell(2, 4), cx));
    in_window(cx, window, |window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((2, 4, Cell::Null)));
    in_window(cx, window, |window, cx| window.double_click(cell(2, 4), cx));
    in_window(cx, window, |window, cx| {
        window.press("up", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((2, 4, Cell::from("new"))));
    // The arrow keys moved through the list, not through the rows.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(2));

    // Picking what is already there, Escape, and a click elsewhere all change nothing.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 4), cx));
    in_window(cx, window, |window, cx| window.click(choice(2), cx));
    in_window(cx, window, |window, cx| window.double_click(cell(1, 4), cx));
    in_window(cx, window, |window, cx| {
        window.press("up", cx);
        window.press("escape", cx);
    });
    cx.run_until_parked();
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    in_window(cx, window, |window, cx| window.double_click(cell(1, 4), cx));
    in_window(cx, window, |window, cx| window.click(cell(0, 1), cx));
    cx.run_until_parked();
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(latest(&edits), None);
}

#[gpui_kit::test]
fn a_date_cell_is_typed_or_picked_from_a_calendar(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    // Typed.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 5), cx));
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("2026-11-10")));
    type_and(cx, window, "2026-11-25", "enter");
    assert_eq!(latest(&edits), Some((0, 5, Cell::from("2026-11-25"))));

    // A day that does not exist is not taken.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 5), cx));
    type_and(cx, window, "2026-02-30", "enter");
    assert_eq!(latest(&edits), None);
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Picked: the calendar opens on the month of the date in the cell.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 5), cx));
    in_window(cx, window, |window, cx| click_label(window, "2026-11-15", cx));
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 5, Cell::from("2026-11-15"))));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Escape gives up, wherever the focus is; a click elsewhere keeps what was typed.
    in_window(cx, window, |window, cx| window.double_click(cell(2, 5), cx));
    type_and(cx, window, "2027-01-01", "escape");
    assert_eq!(latest(&edits), None);
    in_window(cx, window, |window, cx| window.double_click(cell(2, 5), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("2027-01-02", cx);
        window.click(cell(0, 1), cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((2, 5, Cell::from("2027-01-02"))));

    // Emptied, it is no value.
    in_window(cx, window, |window, cx| window.double_click(cell(2, 5), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((2, 5, Cell::Null)));
}

#[gpui_kit::test]
fn a_date_and_time_cell_keeps_its_time_when_a_day_is_picked(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    in_window(cx, window, |window, cx| window.double_click(cell(0, 6), cx));
    in_window(cx, window, |window, cx| click_label(window, "2026-11-20", cx));
    cx.run_until_parked();
    // The day changed, the time did not, and the edit waits for Enter.
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("2026-11-20 08:15:00")));
    in_window(cx, window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 6, Cell::from("2026-11-20 08:15:00"))));

    // With no time to keep, the day starts at midnight.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 6), cx));
    type_and(cx, window, "2026-12-24 18:00:00", "enter");
    assert_eq!(latest(&edits), Some((1, 6, Cell::from("2026-12-24 18:00:00"))));
}

#[gpui_kit::test]
fn a_time_cell_steps_hours_minutes_and_seconds(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    in_window(cx, window, |window, cx| window.double_click(cell(0, 7), cx));
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    in_window(cx, window, |window, cx| {
        // The hour goes up one; then across to the minutes, which go down one.
        window.press("up", cx);
        window.press("right", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 7, Cell::from("10:29:00"))));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Opened and left alone, a cell with no time stays without one.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 7), cx));
    in_window(cx, window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(latest(&edits), None);
    in_window(cx, window, |window, cx| window.double_click(cell(1, 7), cx));
    in_window(cx, window, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(latest(&edits), None);
}

#[gpui_kit::test]
fn text_that_may_be_empty_or_missing_can_be_set_to_either(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    // Emptied, text is empty text, which is not the same as no value.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 8), cx));
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 8, Cell::from(""))));

    // The button in the editor says no value.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 8), cx));
    in_window(cx, window, |window, cx| window.click("orba-grid-null", cx));
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 8, Cell::Null)));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // A number that looks like one is still text in a text column.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 8), cx));
    type_and(cx, window, "42", "enter");
    assert_eq!(latest(&edits), Some((1, 8, Cell::from("42"))));
    // Columns that cannot be empty of value offer no such button.
    in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
    assert!(in_window(cx, window, |window, _| window.find_all("orba-grid-null").is_empty()));
}

/// An editable grid of orders that keeps its changes, and how many times it said they changed.
fn kept(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DataGrid>, Rc<RefCell<usize>>) {
    let (window, grid, _) = orders(cx);
    grid.update(cx, |grid, cx| grid.track_changes(true, cx));
    let said = Rc::new(RefCell::new(0));
    let count = said.clone();
    cx.update(|cx| {
        cx.subscribe(&grid, move |_, event: &GridEvent, _| match event {
            GridEvent::Changed => *count.borrow_mut() += 1,
            GridEvent::CellEdited(edit) => panic!("a grid keeping its changes announced one: {edit:?}"),
            _ => {}
        })
        .detach()
    });
    (window, grid, said)
}

fn changes(cx: &mut TestAppContext, grid: &Entity<DataGrid>) -> Vec<RowChange> {
    grid.read_with(cx, |grid, cx| grid.changes(cx))
}

fn value(cx: &mut TestAppContext, grid: &Entity<DataGrid>, row: usize, column: usize) -> Cell {
    grid.read_with(cx, |grid, cx| grid.row(row, cx).unwrap()[column].clone())
}

#[gpui_kit::test]
fn a_grid_keeping_changes_shows_edits_at_once_and_can_undo_them(cx: &mut TestAppContext) {
    let (window, grid, said) = kept(cx);
    assert!(changes(cx, &grid).is_empty());
    assert!(!grid.read_with(cx, |grid, cx| grid.can_undo(cx) || grid.can_redo(cx)));

    in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
    type_and(cx, window, "5", "enter");
    in_window(cx, window, |window, cx| window.double_click(cell(0, 8), cx));
    type_and(cx, window, "handle with care", "enter");
    in_window(cx, window, |window, cx| window.click(("orba-grid-check", 2usize * 4096 + 3), cx));
    cx.run_until_parked();

    // The grid shows the new values without being told to.
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(5));
    in_window(cx, window, |window, _| assert_eq!(window.find(cell(0, 8)).label(), Some("handle with care")));
    assert_eq!(*said.borrow(), 3);
    let original = vec![1.into(), 2.into(), 9.5.into(), Cell::Null, "new".into(), "2026-11-10".into(), "2026-11-10 08:15:00".into(), "09:30:00".into(), "fragile".into()];
    assert_eq!(
        changes(cx, &grid),
        [
            // Both edits to the first row are one change to it, found by what it was.
            RowChange::Update { row: 0, before: original.clone(), cells: vec![(1, Cell::Int(5)), (8, "handle with care".into())] },
            RowChange::Update { row: 2, before: vec![3.into(), 7.into(), 3.25.into(), false.into(), "packed".into(), "2026-12-01".into(), Cell::Null, "23:59:59".into(), "".into()], cells: vec![(3, Cell::Null)] },
        ]
    );

    // Undo takes them back latest first; redo brings them back.
    assert!(grid.update(cx, |grid, cx| grid.undo(cx)));
    assert_eq!(value(cx, &grid, 2, 3), Cell::Bool(false));
    assert!(grid.update(cx, |grid, cx| grid.undo(cx)));
    assert_eq!(value(cx, &grid, 0, 8), Cell::from("fragile"));
    assert_eq!(changes(cx, &grid), [RowChange::Update { row: 0, before: original.clone(), cells: vec![(1, Cell::Int(5))] }]);
    assert!(grid.update(cx, |grid, cx| grid.redo(cx)));
    assert_eq!(value(cx, &grid, 0, 8), Cell::from("handle with care"));
    assert!(grid.read_with(cx, |grid, cx| grid.can_undo(cx) && grid.can_redo(cx)));
    // A new edit ends what could be redone.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 1), cx));
    type_and(cx, window, "4", "enter");
    assert!(!grid.read_with(cx, |grid, cx| grid.can_redo(cx)));
    assert!(!grid.update(cx, |grid, cx| grid.redo(cx)));

    // Typing a cell back to what it was is no change, with nothing undone.
    in_window(cx, window, |window, cx| window.double_click(cell(1, 1), cx));
    type_and(cx, window, "1", "enter");
    assert_eq!(changes(cx, &grid).len(), 1);
    // Everything undone, nothing is left.
    while grid.update(cx, |grid, cx| grid.undo(cx)) {}
    assert!(changes(cx, &grid).is_empty());
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(0, cx).unwrap()), original);
}

#[gpui_kit::test]
fn rows_can_be_added_duplicated_and_removed_and_all_of_it_undone(cx: &mut TestAppContext) {
    let (window, grid, said) = kept(cx);

    // A new row goes at the bottom, chosen, and can be filled in.
    let added = grid.update(cx, |grid, cx| grid.add_row(Vec::new(), cx)).unwrap();
    assert_eq!(added, 3);
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_rows(cx), grid.selected(cx))), (4, vec![0, 1, 2, 3], Some(3)));
    in_window(cx, window, |window, cx| window.double_click(cell(3, 1), cx));
    type_and(cx, window, "9", "enter");
    // A copy takes everything but what is filled in for it.
    let copy = grid.update(cx, |grid, cx| grid.duplicate_row(0, cx)).unwrap();
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(copy, cx).unwrap()[..3].to_vec()), [Cell::Null, 2.into(), 9.5.into()]);
    grid.update(cx, |grid, cx| grid.delete_row(1, cx));
    assert!(grid.read_with(cx, |grid, cx| grid.is_deleted(1, cx)));
    // A row to be removed stays in view until that is final, and cannot be edited.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [0, 1, 2, 3, 4]);
    assert!(in_window(cx, window, |window, _| window.find_all(cell(1, 1)).is_empty()));
    assert_eq!(*said.borrow(), 4);

    let all = changes(cx, &grid);
    // Removals first, then additions.
    assert!(matches!(&all[0], RowChange::Delete { row: 1, before } if before[0] == Cell::Int(2)));
    assert!(matches!(&all[1], RowChange::Insert { row: 3, cells } if cells[1] == Cell::Int(9) && cells[0] == Cell::Null));
    assert!(matches!(&all[2], RowChange::Insert { row: 4, cells } if cells[8] == Cell::from("fragile")));
    assert_eq!(all.len(), 3);

    // A search or a sort does not hide what was added.
    grid.update(cx, |grid, cx| grid.set_filter("packed", cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [2, 3, 4]);
    grid.update(cx, |grid, cx| {
        grid.set_filter("", cx);
        grid.sort_by(Some((1, SortOrder::Descending)), cx);
    });
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [2, 0, 1, 3, 4]);
    grid.update(cx, |grid, cx| grid.sort_by(None, cx));

    // Removing a row that was only just added simply takes it away again.
    grid.update(cx, |grid, cx| grid.delete_row(copy, cx));
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_rows(cx))), (4, vec![0, 1, 2, 3]));
    assert_eq!(changes(cx, &grid).len(), 2);

    // Undo walks all of it back: the copy returns, the removal is lifted,
    // the copy and the new row go.
    grid.update(cx, |grid, cx| grid.undo(cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_rows(cx)), [0, 1, 2, 3, 4]);
    grid.update(cx, |grid, cx| grid.undo(cx));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_deleted(1, cx)));
    for _ in 0..3 {
        grid.update(cx, |grid, cx| grid.undo(cx));
    }
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_rows(cx))), (3, vec![0, 1, 2]));
    assert!(changes(cx, &grid).is_empty());
    assert!(!grid.update(cx, |grid, cx| grid.undo(cx)));
    // And redo walks it forward again.
    while grid.update(cx, |grid, cx| grid.redo(cx)) {}
    assert_eq!(changes(cx, &grid).len(), 2);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(3, cx).unwrap()[1].clone()), Cell::Int(9));
}

#[gpui_kit::test]
fn kept_changes_are_made_final_or_thrown_away(cx: &mut TestAppContext) {
    let (window, grid, _) = kept(cx);
    let change = |cx: &mut TestAppContext| {
        in_window(cx, window, |window, cx| window.double_click(cell(0, 1), cx));
        type_and(cx, window, "50", "enter");
        grid.update(cx, |grid, cx| {
            grid.add_row(vec![Cell::Null, 8.into()], cx);
            grid.delete_row(1, cx);
        });
    };

    change(cx);
    grid.update(cx, |grid, cx| grid.discard_changes(cx));
    // As given: the edit is gone, the removed row is back, the added one is not.
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.shown_rows(cx))), (3, vec![0, 1, 2]));
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(2));
    assert!(changes(cx, &grid).is_empty() && !grid.read_with(cx, |grid, cx| grid.can_undo(cx)));

    change(cx);
    grid.update(cx, |grid, cx| grid.accept_changes(cx));
    // As changed: the edit stays, the removed row is gone, the added one is an ordinary row.
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 3);
    let ids: Vec<Cell> = grid.read_with(cx, |grid, cx| (0..3).map(|row| grid.row(row, cx).unwrap()[0].clone()).collect());
    assert_eq!(ids, [Cell::Int(1), Cell::Int(3), Cell::Null]);
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(50));
    assert!(changes(cx, &grid).is_empty() && !grid.read_with(cx, |grid, cx| grid.can_undo(cx)));

    // New data starts clean, and a grid that is not keeping changes adds nothing.
    change(cx);
    grid.update(cx, |grid, cx| grid.set_rows(vec![vec![9.into(), 1.into()]], cx));
    assert!(changes(cx, &grid).is_empty());
    grid.update(cx, |grid, cx| grid.track_changes(false, cx));
    assert_eq!(grid.update(cx, |grid, cx| grid.add_row(Vec::new(), cx)), None);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 1);
}

#[gpui_kit::test]
fn a_row_s_menu_duplicates_and_removes_it(cx: &mut TestAppContext) {
    let (window, grid, _) = kept(cx);
    in_window(cx, window, |window, cx| window.right_click(cell(2, 1), cx));
    in_window(cx, window, |window, cx| click_label(window, "Duplicate row", cx));
    cx.run_until_parked();
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 4);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(3, cx).unwrap()[1].clone()), Cell::Int(7));

    in_window(cx, window, |window, cx| window.right_click(cell(0, 1), cx));
    in_window(cx, window, |window, cx| click_label(window, "Delete row", cx));
    cx.run_until_parked();
    assert!(grid.read_with(cx, |grid, cx| grid.is_deleted(0, cx)));
    assert_eq!(changes(cx, &grid).len(), 2);
}

fn current(cx: &mut TestAppContext, grid: &Entity<DataGrid>) -> Option<(usize, usize)> {
    grid.read_with(cx, |grid, cx| grid.current_cell(cx))
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, keys: &[&str]) {
    for key in keys {
        // Written with Cmd, pressed with Ctrl where that is the platform's key.
        let key = if cfg!(target_os = "macos") { (*key).to_owned() } else { key.replace("cmd-", "ctrl-") };
        in_window(cx, window, |window, cx| window.press(&key, cx));
        cx.run_until_parked();
    }
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui_kit::test]
fn the_keyboard_moves_between_cells_and_edits_them(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);
    assert_eq!(current(cx, &grid), None);

    // A click makes a cell current; the arrows move from it.
    in_window(cx, window, |window, cx| window.click(cell(0, 1), cx));
    assert_eq!(current(cx, &grid), Some((0, 1)));
    press(cx, window, &["right", "right", "left", "down"]);
    assert_eq!(current(cx, &grid), Some((1, 2)));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));
    // The ends of a row stop the arrows.
    press(cx, window, &["left", "left", "left", "left"]);
    assert_eq!(current(cx, &grid), Some((1, 0)));
    // A cell that cannot be edited can be current, but Enter does nothing there.
    press(cx, window, &["enter"]);
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Enter edits, Enter confirms, and the keyboard is the grid's again.
    press(cx, window, &["right", "enter"]);
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("1")));
    type_and(cx, window, "6", "enter");
    assert_eq!(latest(&edits), Some((1, 1, Cell::Int(6))));
    press(cx, window, &["down"]);
    assert_eq!(current(cx, &grid), Some((2, 1)));

    // F2 edits too; Escape gives up and still leaves the keyboard with the grid.
    press(cx, window, &["f2"]);
    type_and(cx, window, "99", "escape");
    assert_eq!(latest(&edits), None);
    press(cx, window, &["up"]);
    assert_eq!(current(cx, &grid), Some((1, 1)));

    // Space ticks a checkbox, and Enter does the same.
    press(cx, window, &["right", "right", "space"]);
    assert_eq!(latest(&edits), Some((1, 3, Cell::Bool(false))));
    press(cx, window, &["enter"]);
    assert_eq!(latest(&edits), Some((1, 3, Cell::Bool(false))));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));

    // Enter on a choice opens its list, which the arrows then move through.
    press(cx, window, &["right", "enter", "up", "enter"]);
    assert_eq!(latest(&edits), Some((1, 4, Cell::from("packed"))));
    assert_eq!(current(cx, &grid), Some((1, 4)));
}

#[gpui_kit::test]
fn tab_walks_the_cells_and_confirms_what_was_typed(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);
    in_window(cx, window, |window, cx| window.click(cell(0, 8), cx));

    // Past the last cell of a row is the first of the next, and back again.
    press(cx, window, &["tab"]);
    assert_eq!(current(cx, &grid), Some((1, 0)));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));
    press(cx, window, &["shift-tab"]);
    assert_eq!(current(cx, &grid), Some((0, 8)));
    press(cx, window, &["shift-tab", "shift-tab"]);
    assert_eq!(current(cx, &grid), Some((0, 6)));
    // At the very end there is nowhere further.
    grid.update(cx, |grid, cx| grid.set_current_cell(2, 8, cx));
    press(cx, window, &["tab"]);
    assert_eq!(current(cx, &grid), Some((2, 8)));

    // While typing, Tab keeps what was typed and moves on.
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 1, cx));
    press(cx, window, &["enter"]);
    type_and(cx, window, "41", "tab");
    assert_eq!(latest(&edits), Some((0, 1, Cell::Int(41))));
    assert_eq!(current(cx, &grid), Some((0, 2)));
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    // And the next key is the grid's.
    press(cx, window, &["enter"]);
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    type_and(cx, window, "1.5", "shift-tab");
    assert_eq!(latest(&edits), Some((0, 2, Cell::Float(1.5))));
    assert_eq!(current(cx, &grid), Some((0, 1)));
}

#[gpui_kit::test]
fn typing_on_a_cell_starts_an_edit_with_what_was_typed(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);
    let key = |cx: &mut TestAppContext, key: &'static str, typed: &str| {
        let mut keystroke = gpui_kit::Keystroke::parse(key).unwrap();
        keystroke.key_char = Some(typed.to_owned());
        cx.dispatch_keystroke(window, keystroke);
        cx.run_until_parked();
    };

    in_window(cx, window, |window, cx| window.click(cell(0, 8), cx));
    key(cx, "h", "h");
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    // The character replaces what was there, and typing carries on from it.
    in_window(cx, window, |window, cx| {
        assert_eq!(window.find("orba-grid-edit").value(), Some("h"));
        window.input("i", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert_eq!(latest(&edits), Some((0, 8, Cell::from("hi"))));

    // A letter is not the start of a number, so the field opens empty.
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 1, cx));
    key(cx, "x", "x");
    in_window(cx, window, |window, _| assert_eq!(window.find("orba-grid-edit").value(), Some("")));
    press(cx, window, &["escape"]);
    key(cx, "7", "7");
    press(cx, window, &["enter"]);
    assert_eq!(latest(&edits), Some((0, 1, Cell::Int(7))));

    // In a list of choices a letter goes to the choice that starts with it.
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 4, cx));
    key(cx, "s", "s");
    press(cx, window, &["enter"]);
    assert_eq!(latest(&edits), Some((0, 4, Cell::from("sent"))));

    // A key held with Cmd is a shortcut, not something typed.
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 8, cx));
    key(cx, "cmd-j", "j");
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
}

#[gpui_kit::test]
fn cells_can_be_emptied_copied_cut_and_pasted(cx: &mut TestAppContext) {
    let (window, grid, edits) = orders(cx);

    // Backspace empties: no value for a number, and for text that allows it.
    in_window(cx, window, |window, cx| window.click(cell(0, 1), cx));
    press(cx, window, &["backspace"]);
    assert_eq!(latest(&edits), Some((0, 1, Cell::Null)));
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 8, cx));
    press(cx, window, &["delete"]);
    assert_eq!(latest(&edits), Some((0, 8, Cell::Null)));
    // A cell that cannot be edited is left alone.
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 0, cx));
    press(cx, window, &["backspace"]);
    assert_eq!(latest(&edits), None);

    // Copy takes the cell as text, even one that cannot be edited.
    press(cx, window, &["cmd-c"]);
    assert_eq!(clipboard(cx).as_deref(), Some("1"));
    grid.update(cx, |grid, cx| grid.set_current_cell(0, 5, cx));
    press(cx, window, &["cmd-c"]);
    assert_eq!(clipboard(cx).as_deref(), Some("2026-11-10"));
    // Paste reads it as the kind of value the column holds.
    grid.update(cx, |grid, cx| grid.set_current_cell(2, 5, cx));
    press(cx, window, &["cmd-v"]);
    assert_eq!(latest(&edits), Some((2, 5, Cell::from("2026-11-10"))));
    // What is not such a value is not pasted: a date into a number, a
    // word into a list that does not have it.
    grid.update(cx, |grid, cx| grid.set_current_cell(2, 1, cx));
    press(cx, window, &["cmd-v"]);
    grid.update(cx, |grid, cx| grid.set_current_cell(2, 4, cx));
    press(cx, window, &["cmd-v"]);
    assert_eq!(latest(&edits), None);
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sent".into())));
    press(cx, window, &["cmd-v"]);
    assert_eq!(latest(&edits), Some((2, 4, Cell::from("sent"))));

    // Cut copies and empties.
    grid.update(cx, |grid, cx| grid.set_current_cell(2, 7, cx));
    press(cx, window, &["cmd-x"]);
    assert_eq!(clipboard(cx).as_deref(), Some("23:59:59"));
    assert_eq!(latest(&edits), Some((2, 7, Cell::Null)));
}

#[gpui_kit::test]
fn a_grid_that_is_not_editable_copies_the_chosen_row(cx: &mut TestAppContext) {
    let (window, grid) = grid(cx);
    in_window(cx, window, |window, cx| window.click(("row", 1usize), cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));
    press(cx, window, &["cmd-c"]);
    assert_eq!(clipboard(cx).as_deref(), Some("Ada\tEngines\t36\ttrue"));
    // There is no cell to act on, so the other keys do nothing.
    assert_eq!(current(cx, &grid), None);
    press(cx, window, &["enter", "backspace", "cmd-v", "cmd-z", "cmd-d"]);
    assert!(!grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 5);
}

#[gpui_kit::test]
fn shortcuts_undo_redo_and_change_rows_in_a_grid_keeping_changes(cx: &mut TestAppContext) {
    let (window, grid, _) = kept(cx);
    let saves = Rc::new(RefCell::new(0));
    let count = saves.clone();
    cx.update(|cx| {
        cx.subscribe(&grid, move |_, event: &GridEvent, _| {
            if *event == GridEvent::SaveRequested {
                *count.borrow_mut() += 1;
            }
        })
        .detach()
    });

    in_window(cx, window, |window, cx| window.click(cell(0, 1), cx));
    press(cx, window, &["enter"]);
    type_and(cx, window, "5", "enter");
    press(cx, window, &["backspace"]);
    assert_eq!(value(cx, &grid, 0, 1), Cell::Null);
    // Undo, twice, then redo once.
    press(cx, window, &["cmd-z"]);
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(5));
    press(cx, window, &["cmd-z"]);
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(2));
    press(cx, window, &["cmd-shift-z"]);
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(5));

    // While typing in a cell, undo belongs to the typing, not to the grid.
    press(cx, window, &["enter"]);
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("77", cx);
        window.press(&orba::app::shortcut("z"), cx);
    });
    cx.run_until_parked();
    assert!(grid.read_with(cx, |grid, cx| grid.is_editing(cx)));
    assert_eq!(value(cx, &grid, 0, 1), Cell::Int(5));
    press(cx, window, &["escape"]);

    // Rows: duplicate the chosen one, add an empty one, remove one.
    press(cx, window, &["cmd-d"]);
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.selected(cx))), (4, Some(3)));
    assert_eq!(value(cx, &grid, 3, 1), Cell::Int(5));
    press(cx, window, &["cmd-i"]);
    assert_eq!(grid.read_with(cx, |grid, cx| (grid.row_count(cx), grid.selected(cx))), (5, Some(4)));
    press(cx, window, &["up", "up", "cmd-backspace"]);
    assert!(grid.read_with(cx, |grid, cx| grid.is_deleted(2, cx)));
    assert_eq!(changes(cx, &grid).len(), 4);
    press(cx, window, &["cmd-z"]);
    assert!(!grid.read_with(cx, |grid, cx| grid.is_deleted(2, cx)));

    // Saving is the app's to do: the grid asks, with what was being typed kept.
    grid.update(cx, |grid, cx| grid.set_current_cell(1, 1, cx));
    press(cx, window, &["enter"]);
    in_window(cx, window, |window, cx| {
        window.press(&orba::app::shortcut("a"), cx);
        window.input("8", cx);
        window.press(&orba::app::shortcut("s"), cx);
    });
    cx.run_until_parked();
    assert_eq!(*saves.borrow(), 1);
    assert_eq!(value(cx, &grid, 1, 1), Cell::Int(8));
}

/// Rows with keys, as a stream of changes (a Kubernetes watch, a feed) gives them.
fn keyed(name: &str, score: i64) -> (SharedString, Vec<Cell>) {
    (SharedString::from(name.to_lowercase()), vec![name.into(), score.into()])
}

#[gpui_kit::test]
fn keyed_rows_change_in_place_and_keep_the_sort_search_and_chosen_row(cx: &mut TestAppContext) {
    let (_, grid) = open(cx, DataGrid::new);
    let announced = Rc::new(std::cell::Cell::new(0));
    let count = announced.clone();
    cx.update(|cx| {
        cx.subscribe(&grid, move |_, event: &GridEvent, _| {
            if matches!(event, GridEvent::RowSelected(_)) {
                count.set(count.get() + 1);
            }
        })
        .detach()
    });
    grid.update(cx, |grid, cx| {
        grid.set_data(vec![GridColumn::new("name", "Name"), GridColumn::new("score", "Score")], Vec::new(), cx);
        grid.upsert_rows(vec![keyed("Ada", 3), keyed("Grace", 1), keyed("Linus", 2)], cx);
        grid.sort_by(Some((1, SortOrder::Ascending)), cx);
    });
    assert_eq!(names(cx, &grid), ["Grace", "Linus", "Ada"]);
    let grace = grid.read_with(cx, |grid, cx| grid.row_of("grace", cx)).unwrap();
    grid.update(cx, |grid, cx| grid.select(grace, cx));
    cx.run_until_parked();
    assert_eq!(announced.get(), 1);

    // Grace's score changes and a new row arrives: the sort places both,
    // and Grace stays chosen without being announced again.
    grid.update(cx, |grid, cx| grid.upsert_rows(vec![keyed("Grace", 9), keyed("Barbara", 0)], cx));
    cx.run_until_parked();
    assert_eq!(names(cx, &grid), ["Barbara", "Linus", "Ada", "Grace"]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected_key(cx)), Some("grace".into()));
    assert_eq!(announced.get(), 1, "the same row staying chosen is not news");
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row_count(cx)), 4);

    // Removing a row before Grace renumbers her; her key still finds her.
    grid.update(cx, |grid, cx| grid.remove_rows(&["ada".into(), "nobody".into()], cx));
    assert_eq!(names(cx, &grid), ["Barbara", "Linus", "Grace"]);
    let grace = grid.read_with(cx, |grid, cx| grid.row_of("grace", cx)).unwrap();
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(grace));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.key_of(grace, cx)), Some("grace".into()));

    // A search in force covers rows that change and rows that arrive.
    grid.update(cx, |grid, cx| {
        grid.set_filter("a", cx);
        grid.upsert_rows(vec![keyed("Linus", 4), keyed("Alan", 5)], cx);
    });
    assert_eq!(names(cx, &grid), ["Barbara", "Alan", "Grace"]);
    grid.update(cx, |grid, cx| grid.upsert_rows(vec![("barbara".into(), vec!["Bob".into(), 0.into()])], cx));
    assert_eq!(names(cx, &grid), ["Alan", "Grace"], "Bob no longer matches the search");

    // A full list starting over drops what it no longer holds, and keeps Grace chosen.
    grid.update(cx, |grid, cx| {
        grid.set_filter("", cx);
        grid.replace_keyed_rows(vec![keyed("Grace", 9), keyed("Edsger", 7)], cx);
    });
    assert_eq!(names(cx, &grid), ["Edsger", "Grace"]);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected_key(cx)), Some("grace".into()));
}

#[gpui_kit::test]
fn a_column_can_say_how_a_cell_with_no_value_reads(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, DataGrid::new);
    grid.update(cx, |grid, cx| {
        grid.set_data(vec![GridColumn::new("name", "Name"), GridColumn::new("ns", "Namespace").empty_text("—"), GridColumn::new("note", "Note")], vec![vec!["web".into(), Cell::Null, Cell::Null]], cx);
        grid.set_editable(true, cx);
    });
    in_window(cx, window, |window, _| {
        assert_eq!(window.find(cell(0, 1)).label(), Some("—"));
        assert_eq!(window.find(cell(0, 2)).label(), Some("NULL"), "other columns read as a database would");
    });
    // The value is still no value: searching for the dash finds nothing.
    grid.update(cx, |grid, cx| grid.set_filter("—", cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_count(cx)), 0);
}

#[gpui_kit::test]
fn an_age_column_shows_how_old_each_moment_is_and_sorts_youngest_first(cx: &mut TestAppContext) {
    use orba::grid::CellKind;
    let (window, grid) = open(cx, DataGrid::new);
    let now = orba::format::now_unix();
    grid.update(cx, |grid, cx| {
        grid.set_data(
            vec![GridColumn::new("name", "Name"), GridColumn::new("age", "Age").kind(CellKind::Age)],
            vec![vec!["old".into(), (now - 2 * 86_400).into()], vec!["new".into(), (now - 45).into()], vec!["mid".into(), (now - 3600).into()]],
            cx,
        );
        grid.set_editable(true, cx);
        grid.sort_by(Some((1, SortOrder::Ascending)), cx);
    });
    assert_eq!(names(cx, &grid), ["new", "mid", "old"]);
    assert!(grid.read_with(cx, |grid, _| grid.is_ticking()));
    // Ages are not edited: their cells are read-only even in an editable grid.
    in_window(cx, window, |window, _| {
        assert_eq!(window.find(("orba-grid-fixed", 4096usize + 1)).label(), Some("45s"));
        assert_eq!(window.find(("orba-grid-fixed", 2usize * 4096 + 1)).label(), Some("60m"));
        assert_eq!(window.find(("orba-grid-fixed", 1usize)).label(), Some("2d"));
    });
    // Data without ages stops the ticking.
    grid.update(cx, |grid, cx| grid.set_data(vec![GridColumn::new("name", "Name")], vec![vec!["a".into()]], cx));
    assert!(!grid.read_with(cx, |grid, _| grid.is_ticking()));
}

#[gpui_kit::test]
fn an_app_adds_its_own_items_to_a_row_s_menu(cx: &mut TestAppContext) {
    let (window, grid) = grid(cx);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    grid.update(cx, |grid, cx| {
        grid.set_row_menu(
            move |at, menu, _, _| {
                let (seen, row, name) = (seen.clone(), at.row, at.cells[0].text().to_string());
                menu.item(gpui_kit::component::menu::PopupMenuItem::new("Open").on_click(move |_, _, _| seen.borrow_mut().push((row, name.clone()))))
            },
            cx,
        );
        // Sorted, so the row on top is not the first given.
        grid.sort_by(Some((0, SortOrder::Descending)), cx);
    });
    let top = names(cx, &grid)[0].clone();
    // A read-only grid's cells carry the table's ids: the row on screen and the column.
    in_window(cx, window, |window, cx| window.right_click("table-cell-0:1", cx));
    in_window(cx, window, |window, cx| click_label(window, "Open", cx));
    cx.run_until_parked();
    let (row, name) = opened.borrow().first().cloned().expect("the item ran");
    // The item is given the row as it was given, which is the one on top, and its cells.
    assert_eq!(name, top);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(row, cx).unwrap()[0].text().to_string()), top);
    assert_ne!(row, 0);
}

#[gpui_kit::test]
fn a_status_is_drawn_as_a_pill_and_sorts_and_searches_by_its_text(cx: &mut TestAppContext) {
    use orba::ui::Tone;
    let (window, grid) = open(cx, DataGrid::new);
    let columns = vec![GridColumn::new("name", "Name"), GridColumn::new("status", "Status")];
    let rows = vec![
        vec!["web".into(), Cell::status("Running", Tone::Success)],
        vec!["api".into(), Cell::status("CrashLoopBackOff", Tone::Danger)],
        vec!["job".into(), Cell::status("Completed", Tone::Neutral)],
    ];
    grid.update(cx, |grid, cx| {
        grid.set_data(columns, rows, cx);
        grid.sort_by(Some((1, SortOrder::Ascending)), cx);
    });
    // Completed, CrashLoopBackOff, Running.
    assert_eq!(names(cx, &grid), ["job", "api", "web"]);
    // Shown as the text it says, on the row as shown.
    assert_eq!(in_window(cx, window, |window, _| window.find(("orba-grid-status", 4096usize + 1)).label().map(str::to_owned)), Some("CrashLoopBackOff".into()));
    grid.update(cx, |grid, cx| grid.set_filter("crash", cx));
    assert_eq!(names(cx, &grid), ["api"]);
    assert!(grid.read_with(cx, |grid, cx| grid.to_csv(cx)).contains("CrashLoopBackOff"));
}

/// A grid in a box of a given width.
struct Boxed {
    grid: Entity<DataGrid>,
    width: f32,
}

impl Render for Boxed {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        gpui_kit::div().h(px(400.)).w(px(self.width)).child(self.grid.clone())
    }
}

#[gpui_kit::test]
fn a_column_is_left_out_while_the_grid_is_narrow(cx: &mut TestAppContext) {
    let (window, boxed) = open(cx, |window, cx| {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        Boxed { grid, width: 500. }
    });
    let grid = boxed.read_with(cx, |boxed, _| boxed.grid.clone());
    grid.update(cx, |grid, cx| {
        let columns = vec![GridColumn::new("name", "Name"), GridColumn::new("node", "Node").hide_below(800.), GridColumn::new("status", "Status")];
        grid.set_data(columns, vec![vec!["web".into(), "worker-1".into(), "Running".into()]], cx);
    });
    let settle = |cx: &mut TestAppContext| {
        for _ in 0..3 {
            in_window(cx, window, |window, _| window.refresh());
            cx.run_until_parked();
        }
    };
    settle(cx);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_columns(cx)), ["name", "status"]);
    // Status is drawn in the second place, where Node was.
    assert_eq!(in_window(cx, window, |window, _| window.find("table-cell-0:1").label().map(str::to_owned)).as_deref(), Some("Running"));

    boxed.update(cx, |boxed, cx| {
        boxed.width = 1100.;
        cx.notify();
    });
    settle(cx);
    assert_eq!(grid.read_with(cx, |grid, cx| grid.shown_columns(cx)), ["name", "node", "status"]);
}

#[gpui_kit::test]
fn columns_can_be_narrowed_together_to_fit_the_grid(cx: &mut TestAppContext) {
    let (window, boxed) = open(cx, |window, cx| {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        Boxed { grid, width: 600. }
    });
    let grid = boxed.read_with(cx, |boxed, _| boxed.grid.clone());
    grid.update(cx, |grid, cx| {
        let columns = ["a", "b", "c"].map(|key| GridColumn::new(key, key.to_uppercase()).width(300.)).to_vec();
        grid.set_data(columns, vec![vec!["1".into(), "2".into(), "3".into()]], cx);
        grid.set_fit_width(true, cx);
    });
    for _ in 0..3 {
        in_window(cx, window, |window, _| window.refresh());
        cx.run_until_parked();
    }
    let (last, frame) = in_window(cx, window, |window, _| (window.find("table-cell-0:2").bounds(), window.find(("row", 0usize)).bounds()));
    // The third column ends inside the grid rather than past its edge.
    assert!(last.origin.x + last.size.width <= frame.origin.x + px(600.), "{last:?} in {frame:?}");
    assert!(last.size.width > px(100.), "and is still readable: {last:?}");
}

#[gpui_kit::test]
fn a_narrow_column_keeps_its_width_when_the_others_give_way(cx: &mut TestAppContext) {
    let (window, boxed) = open(cx, |window, cx| {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        Boxed { grid, width: 600. }
    });
    let grid = boxed.read_with(cx, |boxed, _| boxed.grid.clone());
    grid.update(cx, |grid, cx| {
        let columns = vec![GridColumn::new("name", "Name").width(400.), GridColumn::new("age", "Age").width(70.), GridColumn::new("node", "Node").width(400.)];
        grid.set_data(columns, vec![vec!["web".into(), "3d".into(), "worker".into()]], cx);
        grid.set_fit_width(true, cx);
    });
    for _ in 0..3 {
        in_window(cx, window, |window, _| window.refresh());
        cx.run_until_parked();
    }
    let age = in_window(cx, window, |window, _| window.find("table-cell-0:1").bounds());
    assert!((age.size.width - px(70.)).abs() < px(2.), "{age:?}");
}

#[gpui_kit::test]
fn a_meter_is_drawn_with_its_text_and_sorts_by_how_full_it_is(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, DataGrid::new);
    let columns = vec![GridColumn::new("node", "Node"), GridColumn::new("cpu", "CPU")];
    let rows = vec![
        vec!["a".into(), Cell::meter(0.9, "90%")],
        vec!["b".into(), Cell::meter(0.05, "5%")],
        // Out of range is held to full.
        vec!["c".into(), Cell::meter(1.7, "170%")],
    ];
    grid.update(cx, |grid, cx| {
        grid.set_data(columns, rows, cx);
        grid.sort_by(Some((1, SortOrder::Ascending)), cx);
    });
    // 5%, 90%, then the full one; not "170%" < "5%" < "90%" as text would sort.
    assert_eq!(names(cx, &grid), ["b", "a", "c"]);
    assert_eq!(in_window(cx, window, |window, _| window.find(("orba-grid-meter", 4096usize + 1)).label().map(str::to_owned)), Some("90%".into()));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.row(2, cx).unwrap()[1].clone()), Cell::Meter(1.0, "170%".into()));
}

#[gpui_kit::test]
fn a_log_wraps_long_lines_on_demand_and_gives_all_its_text(cx: &mut TestAppContext) {
    let (window, logs) = logs(cx, 3);
    let long = "x".repeat(2_000);
    logs.update(cx, |logs, cx| logs.extend(["first", long.as_str(), "ERROR third", "fourth"], cx));
    // The text is every line held (the oldest dropped), whatever the search shows.
    logs.update(cx, |logs, cx| logs.set_filter("third", cx));
    logs.read_with(cx, |logs, _| assert_eq!(logs.text(), format!("{long}\nERROR third\nfourth\n")));

    assert!(!logs.read_with(cx, |logs, _| logs.is_wrapping()));
    in_window(cx, window, |window, cx| window.click("orba-logs-wrap", cx));
    assert!(logs.read_with(cx, |logs, _| logs.is_wrapping()));
    // Drawn wrapped, and lines still arrive and are filtered.
    logs.update(cx, |logs, cx| {
        logs.set_filter("", cx);
        logs.push("fifth", cx);
    });
    in_window(cx, window, |window, cx| window.render_frame(cx));
    logs.read_with(cx, |logs, _| assert_eq!(logs.shown().last().map(|l| l.as_ref()), Some("fifth")));
}

#[gpui_kit::test]
fn a_narrow_icon_column_is_drawn_at_its_width(cx: &mut TestAppContext) {
    let (window, grid) = open(cx, |window, cx| {
        let mut grid = DataGrid::new(window, cx);
        grid.set_fit_width(true, cx);
        let columns = vec![
            GridColumn::new("name", "Name").width(220.),
            GridColumn::new("warning", "").width(34.).read_only().empty_text("").not_resizable(),
            GridColumn::new("ns", "Namespace").width(110.),
            GridColumn::new("containers", "Containers").width(110.),
            GridColumn::new("cpu", "CPU").width(70.).hide_below(760.),
            GridColumn::new("memory", "Memory").width(80.).hide_below(760.),
            GridColumn::new("restarts", "Restarts").width(80.).hide_below(760.),
            GridColumn::new("node", "Node").width(160.).hide_below(1000.),
            GridColumn::new("age", "Age").width(70.),
        ];
        let row = |name: &str, warn: &str| vec![Cell::from(name), Cell::from(warn), Cell::from("shop"), Cell::from("1/1"), Cell::Null, Cell::Null, Cell::Int(0), Cell::from("n1"), Cell::from("1h")];
        grid.set_data(columns, vec![row("web", "⚠"), row("db", "")], cx);
        grid
    });
    // Wide, then narrowed (a details pane opened beside it).
    in_window(cx, window, |window, cx| window.render_frame(cx));
    let wide = grid.read_with(cx, |grid, cx| (grid.shown_columns(cx), grid.column_widths(cx)));
    in_window(cx, window, |window, cx| {
        window.resize(size(px(560.), px(600.)));
        window.render_frame(cx);
    });
    in_window(cx, window, |window, cx| window.render_frame(cx));
    let narrow = grid.read_with(cx, |grid, cx| (grid.shown_columns(cx), grid.column_widths(cx)));
    for (columns, widths) in [wide, narrow] {
        assert_eq!((columns[1].as_ref(), widths[1]), ("warning", 34.), "{columns:?} {widths:?}");
    }
}

/// Presses at `from`, drags to `to` and lets go, drawing between, as a hand would.
fn drag(cx: &mut TestAppContext, window: AnyWindowHandle, from: Point<gpui_kit::Pixels>, to: Point<gpui_kit::Pixels>) {
    use gpui_kit::MouseButton;
    use gpui_kit::test::TestEventExt as _;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.render_frame(cx);
        window.pointer_move(gpui_kit::point((from.x + to.x) / 2., (from.y + to.y) / 2.), Some(MouseButton::Left), cx);
        window.render_frame(cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.render_frame(cx);
        window.pointer_up(to, MouseButton::Left, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn log_lines_can_be_selected_with_the_mouse_and_copied(cx: &mut TestAppContext) {
    let (window, logs) = logs(cx, 100);
    logs.update(cx, |logs, cx| logs.extend(["first line", "INFO second line", "ERROR third line", "fourth line"], cx));

    // From the start of the first line into the third, across the second.
    drag(cx, window, gpui_kit::point(px(14.), px(52.)), gpui_kit::point(px(60.), px(100.)));
    press(cx, window, &["cmd-c"]);
    let copied = clipboard(cx).unwrap_or_default();
    assert!(copied.starts_with("first line\nINFO second line\nERROR"), "copied {copied:?}");

    // Saving to a file is offered once the app names the file.
    assert!(in_window(cx, window, |window, _| window.find_all("orba-logs-save").is_empty()));
    logs.update(cx, |logs, cx| logs.set_save_name("web-1.log", cx));
    assert!(!in_window(cx, window, |window, _| window.find_all("orba-logs-save").is_empty()));

    // The Copy button takes every line shown, whatever is selected.
    in_window(cx, window, |window, cx| window.click("orba-logs-copy", cx));
    assert_eq!(clipboard(cx).as_deref(), Some("first line\nINFO second line\nERROR third line\nfourth line"));
}

#[gpui_kit::test]
fn text_selected_beside_a_grid_is_copied_instead_of_its_row(cx: &mut TestAppContext) {
    struct Beside {
        grid: Entity<DataGrid>,
    }
    impl Render for Beside {
        fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _, div};
            div().flex().size_full().child(div().w(px(450.)).h_full().child(self.grid.clone())).child(div().flex_1().child(gpui_kit::base::SelectableText::new("beside", "selected beside the grid")))
        }
    }
    let (window, beside) = open(cx, |window, cx| {
        Beside { grid: cx.new(|cx| DataGrid::new(window, cx)) }
    });
    let (columns, rows) = people();
    let grid = beside.read_with(cx, |beside, _| beside.grid.clone());
    grid.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
    in_window(cx, window, |window, cx| window.click(("row", 1usize), cx));
    assert_eq!(grid.read_with(cx, |grid, cx| grid.selected(cx)), Some(1));

    // The grid keeps the focus, but the text the user selected is what Cmd-C copies.
    drag(cx, window, gpui_kit::point(px(452.), px(6.)), gpui_kit::point(px(890.), px(6.)));
    press(cx, window, &["cmd-c"]);
    assert_eq!(clipboard(cx).as_deref(), Some("selected beside the grid"));

    // A click on the grid lets go of that text, and the row is copied again.
    in_window(cx, window, |window, cx| window.click(("row", 2usize), cx));
    press(cx, window, &["cmd-c"]);
    assert!(clipboard(cx).is_some_and(|row| row.contains('\t')), "{:?}", clipboard(cx));
}
