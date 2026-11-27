//! The data grid and the log viewer, in a headless window.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use forge::grid::{Cell, DataGrid, GridColumn, GridEvent, SortOrder};
use forge::logs::LogView;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, Render, TestAppContext, Window, WindowBounds, WindowOptions, px, size};

fn open<V: Render>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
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
        assert_eq!(window.find("forge-grid-count").label(), Some("5 rows"));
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
    in_window(cx, window, |window, _| assert_eq!(window.find("forge-grid-count").label(), Some("2 of 5 rows")));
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
    assert_eq!(label(cx, window, "forge-logs-count"), "4 lines");

    logs.update(cx, |logs, cx| logs.extend((5..=8).map(|n| format!("line {n}")), cx));
    logs.read_with(cx, |logs, _| {
        assert_eq!((logs.len(), logs.dropped()), (5, 3));
        assert_eq!(logs.shown(), ["four", "line 5", "line 6", "line 7", "line 8"]);
    });
    assert_eq!(label(cx, window, "forge-logs-count"), "5 lines, 3 older dropped");

    in_window(cx, window, |window, cx| window.click("forge-logs-clear", cx));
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
    assert_eq!(label(cx, window, "forge-logs-count"), "1 of 3 lines");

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
        window.click("forge-logs-filter", cx);
        window.input("alpha", cx);
    });
    cx.run_until_parked();
    assert_eq!(logs.read_with(cx, |logs, _| logs.shown()), ["alpha", "alphabet"]);

    assert!(logs.read_with(cx, |logs, _| logs.is_following()));
    in_window(cx, window, |window, cx| window.click("forge-logs-follow", cx));
    assert!(!logs.read_with(cx, |logs, _| logs.is_following()));
}

#[test]
fn a_sql_query_comes_back_ready_for_the_grid() {
    use forge::data::Database;
    let db = Database::open_in_memory().unwrap();
    db.with(|c| {
        c.execute_batch(
            "CREATE TABLE pets (name TEXT, legs INTEGER, weight REAL, photo BLOB, note TEXT);
             INSERT INTO pets VALUES ('Rex', 4, 31.5, x'010203', NULL), ('Polly', 2, 0.4, NULL, 'talks');",
        )?;
        Ok(())
    })
    .unwrap();

    let (columns, rows) = forge::grid::query(&db, "SELECT name, legs, weight, photo, note, legs * 2 AS doubled FROM pets ORDER BY name").unwrap();

    assert_eq!(columns.iter().map(|column| column.title.as_ref()).collect::<Vec<_>>(), ["name", "legs", "weight", "photo", "note", "doubled"]);
    assert_eq!(rows[0], vec![Cell::from("Polly"), 2.into(), 0.4.into(), Cell::Null, "talks".into(), 4.into()]);
    assert_eq!(rows[1], vec![Cell::from("Rex"), 4.into(), 31.5.into(), "<3 bytes>".into(), Cell::Null, 8.into()]);
    // Two result columns with one name stay distinct.
    let (columns, _) = forge::grid::query(&db, "SELECT name, name FROM pets").unwrap();
    assert_ne!(columns[0].key, columns[1].key);
    // A mistake in the SQL is an error to show, not a crash.
    let error = forge::grid::query(&db, "SELEC nonsense").unwrap_err().to_string();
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
    in_window(cx, window, |window, _| assert_eq!(window.find("forge-grid-count").label(), Some("6 rows")));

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
    use forge::db::{QueryResult, Value};
    let result = QueryResult {
        columns: vec!["id".into(), "id".into(), "photo".into()],
        rows: vec![vec![Value::Int(1), Value::Text("a".into()), Value::Bytes(2048)], vec![Value::Float(1.5), Value::Null, Value::Bool(true)]],
        affected: None,
    };
    let (columns, rows) = forge::grid::from_result(result);
    assert_eq!(columns.iter().map(|column| column.title.as_ref()).collect::<Vec<_>>(), ["id", "id", "photo"]);
    assert_ne!(columns[0].key, columns[1].key);
    assert_eq!(rows[0], vec![Cell::Int(1), Cell::from("a"), Cell::from("<2048 bytes>")]);
    assert_eq!(rows[1], vec![Cell::Float(1.5), Cell::Null, Cell::Bool(true)]);
}
