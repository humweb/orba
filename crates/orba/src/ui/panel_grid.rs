//! [`PanelGrid`]: panels on a grid of columns and fixed-height rows, as on a
//! dashboard. While editing, a panel is moved by dragging its top strip and
//! resized from its lower right corner; the others make room and float up
//! ([`settle`]), and the new layout is handed over when the pointer is let go.

use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// Where a panel sits, in cells: its column and row, and how many of each it
/// spans.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub key: String,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

impl Cell {
    pub fn new(key: impl Into<String>, x: i64, y: i64, width: i64, height: i64) -> Self {
        Self { key: key.into(), x, y, width, height }
    }

    fn snapped(&self, columns: i64) -> Cell {
        let width = self.width.clamp(1, columns);
        Cell { key: self.key.clone(), x: self.x.clamp(0, columns - width), y: self.y.max(0), width, height: self.height.max(1) }
    }

    fn overlaps(&self, other: &Cell) -> bool {
        let apart_x = self.x + self.width <= other.x || other.x + other.width <= self.x;
        let apart_y = self.y + self.height <= other.y || other.y + other.height <= self.y;
        !apart_x && !apart_y
    }
}

fn fits(c: &Cell, others: &[Cell], dy: i64) -> bool {
    let probe = Cell { y: c.y + dy, ..c.clone() };
    !others.iter().any(|o| o.key != c.key && probe.overlaps(o))
}

fn rise(c: &mut Cell, others: &[Cell]) {
    while c.y > 0 && fits(c, others, -1) {
        c.y -= 1;
    }
}

/// A layout settled after `moved` was dropped where it is: every cell kept
/// inside the columns, those it overlaps pushed down, then everything floated
/// up as far as it goes. The cells come back in the order given.
///
/// ```
/// use orba::ui::panel_grid::{Cell, settle};
///
/// // b dropped onto a: a makes room below it.
/// let laid = settle(&[Cell::new("a", 0, 0, 12, 4), Cell::new("b", 0, 0, 12, 4)], Some("b"), 24);
/// assert_eq!((laid[0].y, laid[1].y), (4, 0));
/// ```
pub fn settle(cells: &[Cell], moved: Option<&str>, columns: i64) -> Vec<Cell> {
    let snapped: Vec<Cell> = cells.iter().map(|c| c.snapped(columns)).collect();
    let dropped = moved.and_then(|m| snapped.iter().find(|c| c.key == m).cloned());
    let mut queue: Vec<Cell> = snapped.iter().filter(|c| Some(c.key.as_str()) != moved).cloned().collect();
    queue.sort_by_key(|c| (c.y, c.x));
    let mut laid: Vec<Cell> = dropped.into_iter().collect();
    for mut c in queue {
        rise(&mut c, &laid);
        while !fits(&c, &laid, 0) {
            c.y += 1;
        }
        laid.push(c);
    }
    if let Some(m) = moved
        && let Some(i) = laid.iter().position(|c| c.key == m)
    {
        let mut d = laid[i].clone();
        rise(&mut d, &laid);
        laid[i] = d;
    }
    let order = |k: &str| cells.iter().position(|c| c.key == k).unwrap_or(0);
    laid.sort_by_key(|c| order(&c.key));
    laid
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Move,
    Resize,
}

#[derive(Clone, Debug)]
struct Drag {
    key: String,
    mode: Mode,
    from: Point<Pixels>,
    origin: Vec<Cell>,
    live: Vec<Cell>,
}

#[derive(Default)]
struct GridState {
    width: Pixels,
    drag: Option<Drag>,
}

/// Panels on a grid:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::panel_grid::{Cell, PanelGrid};
///
/// fn board(editing: bool) -> PanelGrid {
///     let cells = vec![Cell::new("cpu", 0, 0, 12, 6), Cell::new("memory", 12, 0, 12, 6)];
///     let panels = vec![div().child("CPU").into_any_element(), div().child("Memory").into_any_element()];
///     PanelGrid::new("board", cells, panels).editable(editing).on_change(|cells, _, _| println!("{cells:?}"))
/// }
/// ```
#[derive(IntoElement)]
pub struct PanelGrid {
    id: SharedString,
    cells: Vec<Cell>,
    panels: Vec<AnyElement>,
    columns: i64,
    row_height: Pixels,
    gap: Pixels,
    handle_height: Pixels,
    editable: bool,
    on_change: Option<Rc<dyn Fn(Vec<Cell>, &mut Window, &mut App)>>,
}

impl PanelGrid {
    /// The cells and the panel in each, in the same order.
    pub fn new(id: impl Into<SharedString>, cells: Vec<Cell>, panels: Vec<AnyElement>) -> Self {
        Self { id: id.into(), cells, panels, columns: 24, row_height: px(30.), gap: px(8.), handle_height: px(28.), editable: false, on_change: None }
    }

    /// How many columns across (24 unless set).
    pub fn columns(mut self, columns: i64) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn row_height(mut self, height: Pixels) -> Self {
        self.row_height = height;
        self
    }

    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }

    /// How tall the strip at a panel's top is that moves it (its title bar).
    pub fn handle_height(mut self, height: Pixels) -> Self {
        self.handle_height = height;
        self
    }

    /// Panels can be moved and resized.
    pub fn editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    /// The layout after a move or resize, settled.
    pub fn on_change(mut self, f: impl Fn(Vec<Cell>, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

/// The geometry of a grid this wide.
#[derive(Clone, Copy)]
struct Metrics {
    column: f32,
    row: f32,
    gap: f32,
}

impl Metrics {
    fn bounds(&self, c: &Cell) -> (Pixels, Pixels, Pixels, Pixels) {
        let (w, h) = (c.width as f32, c.height as f32);
        (px(c.x as f32 * (self.column + self.gap)), px(c.y as f32 * (self.row + self.gap)), px(w * self.column + (w - 1.0) * self.gap), px(h * self.row + (h - 1.0) * self.gap))
    }
}

/// Where a drag puts its cell: moved or resized by whole cells.
fn dragged(cell: &Cell, mode: Mode, dx: f32, dy: f32, m: Metrics) -> Cell {
    let (cols, rows) = ((dx / (m.column + m.gap)).round() as i64, (dy / (m.row + m.gap)).round() as i64);
    match mode {
        Mode::Move => Cell { x: cell.x + cols, y: (cell.y + rows).max(0), ..cell.clone() },
        Mode::Resize => Cell { width: (cell.width + cols).max(1), height: (cell.height + rows).max(1), ..cell.clone() },
    }
}

impl RenderOnce for PanelGrid {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(SharedString::from(format!("{}-grid", self.id)), cx, |_, _| GridState::default());
        let (width, drag) = {
            let s = state.read(cx);
            (s.width, s.drag.clone())
        };
        let gap = f32::from(self.gap);
        let metrics = Metrics { column: ((f32::from(width) - gap * (self.columns - 1) as f32) / self.columns as f32).max(1.0), row: f32::from(self.row_height), gap };
        let shown = drag.as_ref().map(|d| d.live.clone()).unwrap_or_else(|| self.cells.clone());
        let bottom = shown.iter().map(|c| c.y + c.height).max().unwrap_or(0);
        let height = if bottom > 0 { px(bottom as f32 * (metrics.row + gap) - gap) } else if self.editable { px(60.) } else { px(0.) };
        let theme = cx.theme();
        let (accent, grip) = (theme.primary, theme.muted_foreground);

        let measured = width > px(0.);
        let mut panels: Vec<Option<AnyElement>> = self.panels.into_iter().map(Some).collect();
        let items = self.cells.iter().enumerate().filter(|_| measured).filter_map(|(index, cell)| {
            let panel = panels.get_mut(index)?.take()?;
            let at = shown.iter().find(|c| c.key == cell.key).unwrap_or(cell);
            let (left, top, w, h) = metrics.bounds(at);
            let moving = drag.as_ref().is_some_and(|d| d.key == cell.key);
            let start = |mode: Mode| {
                let (state, cells, key) = (state.clone(), self.cells.clone(), cell.key.clone());
                move |e: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                    state.update(cx, |s, cx| {
                        s.drag = Some(Drag { key: key.clone(), mode, from: e.position, origin: cells.clone(), live: cells.clone() });
                        cx.notify();
                    });
                }
            };
            let mut item = div().absolute().left(left).top(top).w(w).h(h).child(panel);
            if self.editable {
                let handle = div().id(SharedString::from(format!("{}-move-{index}", self.id))).test_support().absolute().top_0().left_0().right(px(96.)).h(self.handle_height).cursor_move().on_mouse_down(MouseButton::Left, start(Mode::Move));
                let corner = div()
                    .id(SharedString::from(format!("{}-resize-{index}", self.id))).test_support()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(14.))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, start(Mode::Resize))
                    .child(div().absolute().right(px(3.)).bottom(px(3.)).size(px(6.)).border_r_2().border_b_2().border_color(grip.opacity(0.7)));
                item = item.child(handle).child(corner);
                if moving {
                    item = item.border_1().border_color(accent).rounded_md();
                }
            }
            Some(item)
        });

        let (watch, on_change, columns) = (state.clone(), self.on_change.clone(), self.columns);
        let watcher = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                watch.update(cx, |s, cx| {
                    if s.width != bounds.size.width {
                        s.width = bounds.size.width;
                        cx.notify();
                    }
                });
                if watch.read(cx).drag.is_none() {
                    return;
                }
                window.on_mouse_event({
                    let watch = watch.clone();
                    move |e: &MouseMoveEvent, phase, _, cx| {
                        if !phase.bubble() {
                            return;
                        }
                        watch.update(cx, |s, cx| {
                            let Some(d) = &mut s.drag else { return };
                            let Some(cell) = d.origin.iter().find(|c| c.key == d.key) else { return };
                            let next = dragged(cell, d.mode, f32::from(e.position.x - d.from.x), f32::from(e.position.y - d.from.y), metrics);
                            let live = settle(&d.origin.iter().map(|c| if c.key == d.key { next.clone() } else { c.clone() }).collect::<Vec<_>>(), Some(&d.key), columns);
                            if live != d.live {
                                d.live = live;
                                cx.notify();
                            }
                        });
                    }
                });
                window.on_mouse_event({
                    let (watch, on_change) = (watch.clone(), on_change.clone());
                    move |_: &MouseUpEvent, phase, window, cx| {
                        if !phase.bubble() {
                            return;
                        }
                        let Some(done) = watch.update(cx, |s, cx| {
                            cx.notify();
                            s.drag.take()
                        }) else {
                            return;
                        };
                        if done.live != done.origin
                            && let Some(f) = &on_change
                        {
                            f(done.live, window, cx);
                        }
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let items: Vec<Div> = items.collect();
        div().id(self.id.clone()).test_support().relative().flex_none().w_full().h(height).child(watcher).children(items)
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, Metrics, Mode, dragged, settle};

    #[test]
    fn a_drop_pushes_what_it_covers_down_and_the_rest_floats_up() {
        let cells = [Cell::new("a", 0, 0, 12, 4), Cell::new("b", 12, 0, 12, 4), Cell::new("c", 0, 4, 24, 2)];
        // c dropped on top: a and b make room.
        let laid = settle(&[cells[0].clone(), cells[1].clone(), Cell::new("c", 0, 0, 24, 2)], Some("c"), 24);
        assert_eq!(laid.iter().map(|c| (c.key.as_str(), c.y)).collect::<Vec<_>>(), [("a", 2), ("b", 2), ("c", 0)]);
        // Nothing moved, a gap: everything floats up.
        let laid = settle(&[Cell::new("a", 0, 3, 12, 4)], None, 24);
        assert_eq!(laid[0].y, 0);
        // Kept inside the columns.
        let laid = settle(&[Cell::new("a", 20, 0, 12, 4)], Some("a"), 24);
        assert_eq!((laid[0].x, laid[0].width), (12, 12));
    }

    #[test]
    fn a_drag_moves_or_resizes_by_whole_cells() {
        let m = Metrics { column: 40.0, row: 30.0, gap: 8.0 };
        let c = Cell::new("a", 2, 2, 6, 4);
        assert_eq!(dragged(&c, Mode::Move, 100.0, -80.0, m), Cell::new("a", 4, 0, 6, 4));
        assert_eq!(dragged(&c, Mode::Resize, -500.0, 40.0, m), Cell::new("a", 2, 2, 1, 5));
    }
}
