//! The pieces of a dashboard: a time chart that zooms, opens lines and hides
//! series from its legend; a grid whose panels are moved and resized; bars
//! that open what they stand for.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyElement, AnyWindowHandle, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, WindowOptions, div, point, px};
use orba::ui::figures::{Bar, Bars, Gauge};
use orba::ui::panel_grid::{Cell, PanelGrid};
use orba::ui::time_chart::{Legend, Line, TimeChart};

type Built = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

struct Host(Built);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child((self.0)(window, cx))
    }
}

fn open(cx: &mut TestAppContext, build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> AnyWindowHandle {
    let built: Built = Rc::new(build);
    cx.update(|cx| {
        gpui_kit::init(cx);
        let window = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Host(built))).unwrap();
        window.0
    })
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    let r = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        f(window, cx)
    });
    cx.run_until_parked();
    r.unwrap()
}

fn flat(value: f64) -> Vec<(f64, Option<f64>)> {
    (0..=10).map(|i| (i as f64 * 60.0, Some(value))).collect()
}

#[derive(Default)]
struct Seen {
    zoom: Option<(f64, f64)>,
    opened: Vec<usize>,
    zoomed_out: bool,
}

fn chart(seen: Rc<RefCell<Seen>>, legend: Legend) -> impl Fn(&mut Window, &mut App) -> AnyElement {
    move |_, _| {
        let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
        let lines = vec![Line::new("a", gpui_kit::red(), flat(10.0)), Line::new("b", gpui_kit::blue(), flat(20.0)).opens("pod shop/b")];
        div()
            .w(px(600.))
            .h(px(300.))
            .child(
                TimeChart::new("c", lines)
                    .window(0.0, 600.0)
                    .y_range(Some(0.0), Some(40.0))
                    .legend(legend)
                    .on_zoom(move |start, end, _, _| a.borrow_mut().zoom = Some((start, end)))
                    .on_zoom_out(move |_, _| b.borrow_mut().zoomed_out = true)
                    .on_open(move |index, _, _| c.borrow_mut().opened.push(index)),
            )
            .into_any_element()
    }
}

#[gpui_kit::test]
fn dragging_across_a_time_chart_zooms_and_clicking_a_line_opens_it(cx: &mut TestAppContext) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let window = open(cx, chart(seen.clone(), Legend::Hidden));
    let bounds = in_window(cx, window, |window, _| window.find("c").bounds());
    // The plot leaves 6px above and 18px below; values from 0 to 40.
    let plot_top = bounds.origin.y + px(6.);
    let plot_height = bounds.size.height - px(24.);
    let x = |share: f32| bounds.origin.x + bounds.size.width * share;
    in_window(cx, window, |window, cx| window.drag(point(x(0.25), plot_top + plot_height * 0.5), point(x(0.75), plot_top + plot_height * 0.5), cx));
    let zoom = seen.borrow().zoom.expect("a drag zooms");
    assert!((zoom.0 - 150.0).abs() <= 2.0 && (zoom.1 - 450.0).abs() <= 2.0, "{zoom:?}");

    // b (20 of 40) is halfway up: clicking it opens it; a (10) opens nothing.
    in_window(cx, window, |window, cx| window.click_at("c", point(bounds.size.width * 0.5, px(6.) + plot_height * 0.5), cx));
    assert_eq!(seen.borrow().opened, [1]);
    in_window(cx, window, |window, cx| window.click_at("c", point(bounds.size.width * 0.5, px(6.) + plot_height * 0.75), cx));
    assert_eq!(seen.borrow().opened, [1], "a opens nothing");

    in_window(cx, window, |window, cx| window.double_click("c", cx));
    assert!(seen.borrow().zoomed_out);
}

#[gpui_kit::test]
fn the_legend_shows_one_series_alone_and_then_all_again(cx: &mut TestAppContext) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let window = open(cx, chart(seen.clone(), Legend::Right));
    let bounds = in_window(cx, window, |window, _| window.find("c").bounds());
    let plot_height = bounds.size.height - px(24.);
    let at_b = point(px(40.), px(6.) + plot_height * 0.5);
    // Only a shown: b can't be clicked.
    in_window(cx, window, |window, cx| window.click("c-legend-0", cx));
    in_window(cx, window, |window, cx| window.click_at("c", at_b, cx));
    assert!(seen.borrow().opened.is_empty(), "b is hidden");
    // Clicking a again shows them all.
    in_window(cx, window, |window, cx| window.click("c-legend-0", cx));
    in_window(cx, window, |window, cx| window.click_at("c", at_b, cx));
    assert_eq!(seen.borrow().opened, [1]);
    // The legend's link opens it too.
    in_window(cx, window, |window, cx| {
        window.hover("c-legend-1", cx);
        window.click("c-open-1", cx);
    });
    assert_eq!(seen.borrow().opened, [1, 1]);
}

#[gpui_kit::test]
fn panels_are_moved_by_their_top_and_resized_from_their_corner(cx: &mut TestAppContext) {
    let changes: Rc<RefCell<Vec<Vec<Cell>>>> = Rc::default();
    let cells = Rc::new(RefCell::new(vec![Cell::new("a", 0, 0, 12, 4), Cell::new("b", 12, 0, 12, 4)]));
    let window = open(cx, {
        let (changes, cells) = (changes.clone(), cells.clone());
        move |_, _| {
            let (changes, cells_after) = (changes.clone(), cells.clone());
            let panels = vec![div().size_full().child("A").into_any_element(), div().size_full().child("B").into_any_element()];
            div()
                .w(px(1000.))
                .child(PanelGrid::new("g", cells.borrow().clone(), panels).editable(true).on_change(move |laid, _, _| {
                    *cells_after.borrow_mut() = laid.clone();
                    changes.borrow_mut().push(laid);
                }))
                .into_any_element()
        }
    });
    // 24 columns of (1000 - 23 × 8) / 24 = 34px, 8px apart: 12 columns is 504px.
    let handle = in_window(cx, window, |window, _| window.find("g-move-0").bounds().center());
    in_window(cx, window, |window, cx| window.drag(handle, point(handle.x + px(504.), handle.y), cx));
    let laid = changes.borrow().last().cloned().expect("a move is reported");
    assert_eq!(laid, [Cell::new("a", 12, 0, 12, 4), Cell::new("b", 12, 4, 12, 4)]);

    // b, now below a, made two rows taller (rows of 30px, 8px apart).
    let corner = in_window(cx, window, |window, _| window.find("g-resize-1").bounds().center());
    in_window(cx, window, |window, cx| window.drag(corner, point(corner.x, corner.y + px(76.)), cx));
    let laid = changes.borrow().last().cloned().unwrap();
    assert_eq!(laid[1], Cell::new("b", 12, 4, 12, 6));
    assert_eq!(changes.borrow().len(), 2);
}

#[gpui_kit::test]
fn bars_open_what_they_stand_for_and_a_gauge_writes_its_value(cx: &mut TestAppContext) {
    let opened: Rc<RefCell<Vec<usize>>> = Rc::default();
    let window = open(cx, {
        let opened = opened.clone();
        move |_, _| {
            let opened = opened.clone();
            let red = gpui_kit::red();
            div()
                .w(px(400.))
                .h(px(200.))
                .flex()
                .child(Gauge::new("gauge", 0.5, "50%").name("disk"))
                .child(
                    Bars::new("bars", vec![Bar { label: "shop".into(), share: 1.0, text: "2".into(), color: red, opens: Some("namespace shop".into()) }, Bar { label: "auth".into(), share: 0.5, text: "1".into(), color: red, opens: None }])
                        .on_open(move |index, _, _| opened.borrow_mut().push(index)),
                )
                .into_any_element()
        }
    });
    in_window(cx, window, |window, cx| {
        window.click("bars-bar-0", cx);
        window.click("bars-bar-1", cx);
    });
    assert_eq!(*opened.borrow(), [0]);
    assert!(in_window(cx, window, |window, _| window.find("gauge").visible()));
}

#[gpui_kit::test]
fn a_tree_row_dragged_onto_a_folder_is_moved_there(cx: &mut TestAppContext) {
    use orba::ui::{TreeItem, TreeState, TreeView};
    let moved: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let window = open(cx, {
        let moved = moved.clone();
        move |_, _| {
            let items = vec![TreeItem::new("team", "team").folder().children([TreeItem::new("team/cpu", "CPU")]), TreeItem::new("ops", "ops").folder(), TreeItem::new("mem", "Memory")];
            let rows = TreeState::new().open_by_default().rows(&items);
            let moved = moved.clone();
            div()
                .w(px(300.))
                .h(px(300.))
                .child(TreeView::new("lib", rows, None).on_move(|id| !matches!(id.as_ref(), "team" | "ops"), move |row, folder, _, _| moved.borrow_mut().push((row.to_string(), folder.to_string()))))
                .into_any_element()
        }
    });
    in_window(cx, window, |window, cx| window.drag_to("lib-team/cpu", "lib-ops", cx));
    // A folder can't be picked up, and nothing lands on a row that isn't one.
    in_window(cx, window, |window, cx| window.drag_to("lib-ops", "lib-team", cx));
    in_window(cx, window, |window, cx| window.drag_to("lib-mem", "lib-team/cpu", cx));
    assert_eq!(*moved.borrow(), [("team/cpu".to_owned(), "ops".to_owned())]);
}

#[gpui_kit::test]
fn a_picker_toggles_isolates_and_picks_all_or_one(cx: &mut TestAppContext) {
    use orba::ui::picker::{PickOption, Picked, Picker};
    let said: Rc<RefCell<Vec<String>>> = Rc::default();
    let window = open(cx, {
        let said = said.clone();
        move |_, _| {
            let (a, b, c, d) = (said.clone(), said.clone(), said.clone(), said.clone());
            let options = vec![PickOption::new("shop"), PickOption::new("auth").hint("not connected")];
            div()
                .flex()
                .gap_2()
                .child(
                    Picker::new("many", "Namespace", "All")
                        .options(options.clone())
                        .picked(Picked::All)
                        .multiple(true)
                        .allow_all(true)
                        .on_toggle(move |v, _, _| a.borrow_mut().push(format!("toggle {v}")))
                        .on_only(move |v, _, _| b.borrow_mut().push(format!("only {v}")))
                        .on_all(move |_, _| c.borrow_mut().push("all".into())),
                )
                .child(Picker::new("one", "Source", "shop").options(options).picked(Picked::Values(vec!["shop".into()])).on_choose(move |v, _, _| d.borrow_mut().push(format!("choose {v}"))))
                .into_any_element()
        }
    });
    in_window(cx, window, |window, cx| window.click("many", cx));
    in_window(cx, window, |window, cx| window.click("many-option-1", cx));
    in_window(cx, window, |window, cx| {
        window.hover("many-option-0", cx);
        window.click("many-only-0", cx);
    });
    in_window(cx, window, |window, cx| window.click("many-all", cx));
    assert_eq!(*said.borrow(), ["toggle auth", "only shop", "all"]);
    // One at a time: choosing closes the list.
    in_window(cx, window, |window, cx| window.click("one", cx));
    in_window(cx, window, |window, cx| window.click("one-option-1", cx));
    assert_eq!(said.borrow().last().map(String::as_str), Some("choose auth"));
    assert!(in_window(cx, window, |window, _| window.try_find("one-option-1").is_none()), "the list closed");
}
