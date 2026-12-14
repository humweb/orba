//! [`TimeChart`]: series over a fixed time window, as lines, areas or bars,
//! stacked or not, with a legend that hides and isolates series. Made for
//! dashboards: drag across it to zoom in, double-click to zoom out, click a
//! line to open what it is about, and a crosshair several charts can share.
//!
//! Unlike [`TimeSeriesChart`](super::chart::TimeSeriesChart), whose moments
//! are evenly spaced, times here are where they fall in the window, gaps
//! (missing values) stay gaps, and values may be negative.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::plot::label::{PlotLabel, Text};
use gpui_kit::component::plot::tooltip::{Dot, Tooltip};
use gpui_kit::*;

/// How a line is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// One series: its name, colour and points as (seconds since 1970, value),
/// `None` where it has no value (a gap).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub label: SharedString,
    pub color: Hsla,
    pub points: Vec<(f64, Option<f64>)>,
    pub dash: Dash,
    /// How opaque the area under the line is, 0 for none.
    pub fill: f32,
    /// What the legend shows beside the name (a mean, a last value), one per
    /// [`TimeChart::legend_columns`].
    pub values: Vec<SharedString>,
    /// What clicking the line opens ("pod shop/api-1"), when it opens anything.
    pub opens: Option<SharedString>,
}

impl Line {
    pub fn new(label: impl Into<SharedString>, color: Hsla, points: Vec<(f64, Option<f64>)>) -> Self {
        Self { label: label.into(), color, points, dash: Dash::Solid, fill: 0.0, values: Vec::new(), opens: None }
    }

    pub fn dash(mut self, dash: Dash) -> Self {
        self.dash = dash;
        self
    }

    /// Fill the area under the line, this opaque (0–1).
    pub fn fill(mut self, opacity: f32) -> Self {
        self.fill = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn values(mut self, values: Vec<SharedString>) -> Self {
        self.values = values;
        self
    }

    /// Clicking the line (or its legend's link) opens this.
    pub fn opens(mut self, what: impl Into<SharedString>) -> Self {
        self.opens = Some(what.into());
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Display {
    #[default]
    Lines,
    Bars,
}

/// Where the legend goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Legend {
    Hidden,
    #[default]
    Bottom,
    Right,
}

type OnHover = Rc<dyn Fn(Option<f64>, &mut Window, &mut App)>;
type OnZoom = Rc<dyn Fn(f64, f64, &mut Window, &mut App)>;
type OnAction = Rc<dyn Fn(&mut Window, &mut App)>;
type OnOpen = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Series over a time window:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::time_chart::{Line, TimeChart};
/// # use gpui_kit::component::ActiveTheme as _;
///
/// fn requests(cx: &App) -> TimeChart {
///     let points = vec![(1_700_000_000.0, Some(12.0)), (1_700_000_060.0, None), (1_700_000_120.0, Some(9.5))];
///     TimeChart::new("requests", vec![Line::new("GET /api", cx.theme().chart_1, points).fill(0.2)])
///         .window(1_700_000_000.0, 1_700_000_120.0)
///         .format(|v| format!("{v:.1}/s"))
///         .on_zoom(|start, end, _, _| println!("zoom to {start}–{end}"))
/// }
/// ```
#[derive(IntoElement)]
pub struct TimeChart {
    id: SharedString,
    lines: Vec<Line>,
    window: Option<(f64, f64)>,
    display: Display,
    stacked: bool,
    y_min: Option<f64>,
    y_max: Option<f64>,
    y_axis: bool,
    y_label: Option<SharedString>,
    line_width: f32,
    connect_gaps: bool,
    thresholds: Vec<(f64, Hsla)>,
    format: Rc<dyn Fn(f64) -> String>,
    time_label: Rc<dyn Fn(f64) -> String>,
    legend: Legend,
    legend_columns: Vec<SharedString>,
    crosshair: Option<Option<f64>>,
    on_hover: Option<OnHover>,
    on_zoom: Option<OnZoom>,
    on_zoom_out: Option<OnAction>,
    on_open: Option<OnOpen>,
}

impl TimeChart {
    pub fn new(id: impl Into<SharedString>, lines: Vec<Line>) -> Self {
        Self {
            id: id.into(),
            lines,
            window: None,
            display: Display::Lines,
            stacked: false,
            y_min: None,
            y_max: None,
            y_axis: true,
            y_label: None,
            line_width: 1.25,
            connect_gaps: false,
            thresholds: Vec::new(),
            format: Rc::new(|v| format!("{v}")),
            time_label: Rc::new(super::chart::clock_time),
            legend: Legend::Bottom,
            legend_columns: Vec::new(),
            crosshair: None,
            on_hover: None,
            on_zoom: None,
            on_zoom_out: None,
            on_open: None,
        }
    }

    /// The times shown, in seconds since 1970; the series' own first and last
    /// times unless given.
    pub fn window(mut self, start: f64, end: f64) -> Self {
        self.window = Some((start, end.max(start + 1.0)));
        self
    }

    pub fn display(mut self, display: Display) -> Self {
        self.display = display;
        self
    }

    /// Each series on top of those before it.
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// Fix the bottom and top of the value axis (otherwise round numbers
    /// around the values, from zero).
    pub fn y_range(mut self, min: Option<f64>, max: Option<f64>) -> Self {
        self.y_min = min;
        self.y_max = max;
        self
    }

    /// Show the values up the side (on unless turned off), and what they are.
    pub fn y_axis(mut self, show: bool, label: Option<SharedString>) -> Self {
        self.y_axis = show;
        self.y_label = label;
        self
    }

    pub fn line_width(mut self, width: f32) -> Self {
        self.line_width = width.max(0.5);
        self
    }

    /// Draw over missing values instead of leaving a gap.
    pub fn connect_gaps(mut self, connect: bool) -> Self {
        self.connect_gaps = connect;
        self
    }

    /// Dashed lines across at these values, in their colours.
    pub fn thresholds(mut self, thresholds: Vec<(f64, Hsla)>) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// How a value is written on the axis and in the tooltip.
    pub fn format(mut self, format: impl Fn(f64) -> String + 'static) -> Self {
        self.format = Rc::new(format);
        self
    }

    /// How a time is written along the bottom; the local hour and minute
    /// unless given.
    pub fn time_label(mut self, label: impl Fn(f64) -> String + 'static) -> Self {
        self.time_label = Rc::new(label);
        self
    }

    pub fn legend(mut self, legend: Legend) -> Self {
        self.legend = legend;
        self
    }

    /// Show the legend as a table with these columns, filled from each
    /// line's [`Line::values`].
    pub fn legend_columns(mut self, columns: Vec<SharedString>) -> Self {
        self.legend_columns = columns;
        self
    }

    /// Draw a crosshair at this time, which charts showing the same window
    /// share (with [`Self::on_hover`] keeping it). Without it, each chart
    /// draws its own where the pointer is.
    pub fn crosshair(mut self, time: Option<f64>) -> Self {
        self.crosshair = Some(time);
        self
    }

    /// Called with the time under the pointer, and `None` when it leaves.
    pub fn on_hover(mut self, f: impl Fn(Option<f64>, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(f));
        self
    }

    /// Dragging across the chart picks a time range (start, end).
    pub fn on_zoom(mut self, f: impl Fn(f64, f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_zoom = Some(Rc::new(f));
        self
    }

    /// Double-clicking the chart.
    pub fn on_zoom_out(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_zoom_out = Some(Rc::new(f));
        self
    }

    /// Clicking a line that [opens](Line::opens) something, with its index.
    pub fn on_open(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
}

/// What a chart remembers between frames.
#[derive(Default)]
struct ChartState {
    /// Where it was last drawn.
    bounds: Bounds<Pixels>,
    hover: Option<Point<Pixels>>,
    /// A drag's start and where it is now (x).
    drag: Option<(Pixels, Pixels)>,
    /// Series hidden from the legend, by key.
    hidden: HashSet<String>,
}

fn key_of(index: usize, line: &Line) -> String {
    format!("{index}:{}", line.label)
}

/// One series ready to draw: per point its time and, where it has a value,
/// its bottom and top (the bottom being the series below when stacked).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawn {
    pub index: usize,
    pub points: Vec<(f64, Option<(f64, f64)>)>,
}

/// The series to draw, stacked when asked: a value sits on the sum of the
/// series before it at the same time.
pub(crate) fn drawn(lines: &[(usize, &Line)], stacked: bool) -> Vec<Drawn> {
    let mut sums: BTreeMap<i64, f64> = BTreeMap::new();
    lines
        .iter()
        .map(|(index, line)| {
            let points = line
                .points
                .iter()
                .map(|(t, v)| {
                    let v = v.filter(|v| v.is_finite());
                    let value = v.map(|v| {
                        if stacked {
                            let sum = sums.entry((t * 1000.0).round() as i64).or_insert(0.0);
                            let bottom = *sum;
                            *sum += v;
                            (bottom, bottom + v)
                        } else {
                            (0.0, v)
                        }
                    });
                    (*t, value)
                })
                .collect();
            Drawn { index: *index, points }
        })
        .collect()
}

/// Round steps (1, 2, 2.5 or 5 times a power of ten) from below `lo` to above
/// `hi`, at most `count` of them; the first and last are the axis' ends.
pub(crate) fn nice_ticks(lo: f64, hi: f64, count: usize) -> Vec<f64> {
    let (lo, hi) = if !lo.is_finite() || !hi.is_finite() {
        (0.0, 1.0)
    } else if hi - lo < 1e-12 {
        if lo == 0.0 { (0.0, 1.0) } else { (lo - lo.abs() * 0.5, hi + hi.abs() * 0.5) }
    } else {
        (lo, hi)
    };
    let intervals = count.max(2) - 1;
    let raw = (hi - lo) / intervals as f64;
    let magnitude = 10f64.powi(raw.log10().floor() as i32);
    for step in [1.0, 2.0, 2.5, 5.0, 10.0, 20.0].iter().map(|m| m * magnitude) {
        let first = (lo / step).floor() * step;
        let last = (hi / step).ceil() * step;
        let n = ((last - first) / step).round() as usize;
        if n <= intervals {
            return (0..=n).map(|i| clean(first + step * i as f64)).collect();
        }
    }
    vec![lo, hi]
}

/// Cleared of floating-point dust (0.1 × 3 is 0.30000000000000004).
fn clean(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return 0.0;
    }
    format!("{value:.9e}").parse().unwrap_or(value)
}

/// The bottom and top of the value axis, and its ticks.
pub(crate) fn value_axis(drawn: &[Drawn], min: Option<f64>, max: Option<f64>, count: usize) -> (f64, f64, Vec<f64>) {
    let values = drawn.iter().flat_map(|d| d.points.iter().filter_map(|(_, v)| *v)).flat_map(|(b, t)| [b, t]);
    let (lo, hi) = values.fold((0.0f64, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let hi = if hi.is_finite() { hi } else { 1.0 };
    let ticks = nice_ticks(min.unwrap_or(lo), max.unwrap_or(hi), count);
    let bottom = min.unwrap_or(*ticks.first().unwrap_or(&0.0));
    let top = max.unwrap_or(*ticks.last().unwrap_or(&1.0));
    let ticks = ticks.into_iter().filter(|t| *t >= bottom - 1e-9 && *t <= top + 1e-9).collect();
    (bottom, if top > bottom { top } else { bottom + 1.0 }, ticks)
}

/// Times along the bottom: round steps (a minute, five, an hour, a day…), at
/// most `count`.
pub(crate) fn time_ticks(start: f64, end: f64, count: usize) -> Vec<f64> {
    const STEPS: [f64; 16] = [15., 30., 60., 120., 300., 600., 900., 1800., 3600., 7200., 10800., 21600., 43200., 86400., 172800., 604800.];
    let span = end - start;
    let step = STEPS.iter().copied().find(|s| span / s <= count.max(1) as f64).unwrap_or(span / count.max(1) as f64);
    // Whole hours and days fall on the local clock's.
    let offset = if step >= 3600.0 { local_offset(start) } else { 0.0 };
    let mut t = ((start + offset) / step).ceil() * step - offset;
    let mut out = Vec::new();
    while t <= end + 1e-9 {
        out.push(t);
        t += step;
    }
    out
}

fn local_offset(at: f64) -> f64 {
    jiff::Timestamp::from_second(at as i64).map(|t| jiff::tz::TimeZone::system().to_offset(t).seconds() as f64).unwrap_or(0.0)
}

/// The time nearest `t` that any series has a point at.
pub(crate) fn nearest_time(drawn: &[Drawn], t: f64) -> Option<f64> {
    drawn.iter().flat_map(|d| d.points.iter().map(|(time, _)| *time)).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

/// The plot inside the chart's bounds: room left below for the times.
fn plot_of(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let top = px(6.);
    let bottom = px(18.);
    Bounds { origin: point(bounds.origin.x, bounds.origin.y + top), size: size(bounds.size.width, (bounds.size.height - top - bottom).max(px(1.))) }
}

/// Maps times and values to the plot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scale {
    pub plot: Bounds<Pixels>,
    pub start: f64,
    pub end: f64,
    pub bottom: f64,
    pub top: f64,
}

impl Scale {
    pub fn x(&self, t: f64) -> Pixels {
        self.plot.origin.x + self.plot.size.width * (((t - self.start) / (self.end - self.start)) as f32)
    }

    pub fn y(&self, v: f64) -> Pixels {
        let share = ((v - self.bottom) / (self.top - self.bottom)).clamp(-0.05, 1.05) as f32;
        self.plot.origin.y + self.plot.size.height * (1.0 - share)
    }

    pub fn time_at(&self, x: Pixels) -> f64 {
        let share = f64::from(((x - self.plot.origin.x) / self.plot.size.width).clamp(0.0, 1.0));
        self.start + (self.end - self.start) * share
    }
}

/// The runs of a series between gaps (one run when gaps are drawn over).
fn runs(points: &[(f64, Option<(f64, f64)>)], connect: bool) -> Vec<Vec<(f64, f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64, f64)>> = vec![Vec::new()];
    for (t, v) in points {
        match v {
            Some((b, top)) => out.last_mut().unwrap().push((*t, *b, *top)),
            None if !connect && !out.last().unwrap().is_empty() => out.push(Vec::new()),
            None => {}
        }
    }
    out.retain(|r| !r.is_empty());
    out
}

/// The series nearest a point of the plot at the time under it: (index of
/// the line, its value there).
fn hit(drawn: &[Drawn], scale: &Scale, at: Point<Pixels>) -> Option<usize> {
    let t = nearest_time(drawn, scale.time_at(at.x))?;
    drawn
        .iter()
        .filter_map(|d| {
            let (_, v) = d.points.iter().find(|(time, _)| (*time - t).abs() < 1e-6)?;
            let (_, top) = (*v)?;
            Some((d.index, (scale.y(top) - at.y).abs()))
        })
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|(_, distance)| *distance < px(24.))
        .map(|(index, _)| index)
}

impl RenderOnce for TimeChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(SharedString::from(format!("{}-state", self.id)), cx, |_, _| ChartState::default());
        let theme = cx.theme();
        let (grid_color, muted, accent, background) = (theme.border, theme.muted_foreground, theme.primary, theme.background);
        let (hidden, bounds, hover, drag) = {
            let s = state.read(cx);
            (s.hidden.clone(), s.bounds, s.hover, s.drag)
        };
        let shown: Vec<(usize, &Line)> = self.lines.iter().enumerate().filter(|(i, l)| !hidden.contains(&key_of(*i, l))).collect();
        let drawn = Rc::new(drawn(&shown, self.stacked));
        let (start, end) = self.window.unwrap_or_else(|| {
            let times = self.lines.iter().flat_map(|l| l.points.iter().map(|(t, _)| *t));
            let (a, b) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
            if a.is_finite() && b > a { (a, b) } else { (0.0, 1.0) }
        });
        let plot = plot_of(bounds);
        let tick_count = ((f32::from(plot.size.height) / 36.0) as usize).clamp(2, 6);
        let (bottom, top, ticks) = value_axis(&drawn, self.y_min, self.y_max, tick_count);
        let scale = Scale { plot, start, end, bottom, top };
        let interactive = self.on_zoom.is_some() || self.on_open.is_some() || self.on_hover.is_some();
        let opens_any = self.on_open.is_some() && self.lines.iter().any(|l| l.opens.is_some());

        // The tooltip: each shown series' value at the time nearest the pointer.
        let tooltip = hover.filter(|_| drag.is_none() && bounds.size.width > px(0.)).and_then(|at| {
            let t = nearest_time(&drawn, scale.time_at(at.x))?;
            let mut tip = Tooltip::new(at - plot.origin, plot.size).glide(false).gap(px(10.)).title(super::chart::date_time(t));
            let mut dots = Vec::new();
            for d in drawn.iter() {
                let line = &self.lines[d.index];
                if let Some((_, Some((_, value)))) = d.points.iter().find(|(time, _)| (*time - t).abs() < 1e-6) {
                    let raw = if self.stacked { line.points.iter().find(|(time, _)| (*time - t).abs() < 1e-6).and_then(|(_, v)| *v).unwrap_or(*value) } else { *value };
                    tip = tip.row(line.color, line.label.clone(), (self.format)(raw));
                    dots.push(Dot::new(point(scale.x(t), scale.y(*value)) - plot.origin).size(px(6.)).fill(line.color).stroke(background));
                }
            }
            if self.on_zoom.is_some() || opens_any {
                tip = tip.plain_row(if opens_any { "Click a line to open it · drag to zoom" } else { "Drag to zoom" }, "");
            }
            Some(tip.dots(dots))
        });

        let cross = match self.crosshair {
            Some(shared) => shared,
            None => hover.map(|at| scale.time_at(at.x)),
        };
        let paint = Painting {
            drawn: drawn.clone(),
            lines: self.lines.iter().map(|l| (l.color, l.dash, l.fill)).collect(),
            display: self.display,
            stacked: self.stacked,
            line_width: self.line_width,
            connect: self.connect_gaps,
            thresholds: self.thresholds.clone(),
            ticks: ticks.clone(),
            y_axis: self.y_axis,
            y_label: self.y_label.clone(),
            format: self.format.clone(),
            time_label: self.time_label.clone(),
            window: (start, end),
            range: (bottom, top),
            cross,
            drag,
            colors: (grid_color, muted, accent),
        };
        let handlers = Handlers { state: state.clone(), drawn, on_hover: self.on_hover.clone(), on_zoom: self.on_zoom.clone(), on_zoom_out: self.on_zoom_out.clone(), on_open: self.on_open.clone().filter(|_| opens_any), opens: self.lines.iter().map(|l| l.opens.is_some()).collect(), window: (start, end), y: (self.y_min, self.y_max), stacked: self.stacked };
        let canvas_state = state.clone();
        let surface = canvas(
            move |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                canvas_state.update(cx, |s, cx| {
                    if s.bounds != bounds {
                        s.bounds = bounds;
                        cx.notify();
                    }
                });
                paint.paint(bounds, window, cx);
                if interactive {
                    window.set_cursor_style(CursorStyle::Crosshair, &hitbox);
                    handlers.listen(bounds, hitbox, window);
                }
            },
        )
        .absolute()
        .inset_0();

        let chart = div()
            .relative()
            .flex_1()
            .min_h(px(60.))
            .min_w_0()
            .child(surface)
            .children(tooltip.map(|tip| div().absolute().left(plot.origin.x - bounds.origin.x).top(plot.origin.y - bounds.origin.y).w(plot.size.width).h(plot.size.height).child(tip)));

        let legend = (self.legend != Legend::Hidden && !self.lines.is_empty()).then(|| legend(&self.id, &self.lines, &hidden, &self.legend_columns, self.legend, state.clone(), self.on_open.clone(), cx));
        let body = div().id(self.id.clone()).test_support().size_full().min_h_0().flex().gap_1p5();
        match self.legend {
            Legend::Right => body.flex_row().child(chart).children(legend),
            _ => body.flex_col().child(chart).children(legend),
        }
    }
}

/// Everything painting needs, taken out of the builder.
struct Painting {
    drawn: Rc<Vec<Drawn>>,
    lines: Vec<(Hsla, Dash, f32)>,
    display: Display,
    stacked: bool,
    line_width: f32,
    connect: bool,
    thresholds: Vec<(f64, Hsla)>,
    ticks: Vec<f64>,
    y_axis: bool,
    y_label: Option<SharedString>,
    format: Rc<dyn Fn(f64) -> String>,
    time_label: Rc<dyn Fn(f64) -> String>,
    window: (f64, f64),
    range: (f64, f64),
    cross: Option<f64>,
    drag: Option<(Pixels, Pixels)>,
    colors: (Hsla, Hsla, Hsla),
}

fn stroke(points: &[Point<Pixels>], width: f32, dash: Dash, color: Hsla, window: &mut Window) {
    if points.len() < 2 {
        if let Some(p) = points.first() {
            window.paint_quad(fill(Bounds::centered_at(*p, size(px(width + 2.), px(width + 2.))), color));
        }
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
    path = match dash {
        Dash::Solid => path,
        Dash::Dashed => path.dash_array(&[px(6.), px(4.)]),
        Dash::Dotted => path.dash_array(&[px(2.), px(3.)]),
    };
    path.move_to(points[0]);
    for p in &points[1..] {
        path.line_to(*p);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl Painting {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let plot = plot_of(bounds);
        let scale = Scale { plot, start: self.window.0, end: self.window.1, bottom: self.range.0, top: self.range.1 };
        let (grid, muted, accent) = self.colors;
        let mut labels = Vec::new();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for tick in &self.ticks {
                let y = scale.y(*tick).round();
                window.paint_quad(fill(Bounds { origin: point(plot.origin.x, y), size: size(plot.size.width, px(1.)) }, grid.opacity(0.6)));
                if self.y_axis {
                    labels.push(Text::new((self.format)(*tick), point(px(2.), y - bounds.origin.y - px(12.)), muted));
                }
            }
            if let Some(label) = self.y_label.clone().filter(|_| self.y_axis) {
                labels.push(Text::new(label, point(plot.size.width - px(2.), px(0.)), muted).align(TextAlign::Right));
            }
            let width = f32::from(plot.size.width);
            for t in time_ticks(self.window.0, self.window.1, ((width / 80.0) as usize).max(2)) {
                let x = scale.x(t);
                labels.push(Text::new((self.time_label)(t), point(x - bounds.origin.x, bounds.size.height - px(14.)), muted).align(TextAlign::Center));
            }
            for (value, color) in &self.thresholds {
                let y = scale.y(*value);
                stroke(&[point(plot.origin.x, y), point(plot.origin.x + plot.size.width, y)], 1.0, Dash::Dashed, *color, window);
            }
            window.with_content_mask(Some(ContentMask { bounds: plot }), |window| match self.display {
                Display::Lines => self.paint_lines(&scale, window),
                Display::Bars => self.paint_bars(&scale, window),
            });
            if let Some(t) = self.cross.filter(|t| *t >= self.window.0 && *t <= self.window.1) {
                let x = scale.x(t).round();
                stroke(&[point(x, plot.origin.y), point(x, plot.origin.y + plot.size.height)], 1.0, Dash::Dashed, muted, window);
            }
            if let Some((a, b)) = self.drag.filter(|(a, b)| (*a - *b).abs() > px(1.)) {
                let (left, right) = (a.min(b), a.max(b));
                let area = Bounds { origin: point(left, plot.origin.y), size: size(right - left, plot.size.height) };
                window.paint_quad(fill(area, accent.opacity(0.12)));
                window.paint_quad(outline(area, accent.opacity(0.6), BorderStyle::Solid));
            }
        });
        PlotLabel::new(labels).paint(&bounds, window, cx);
    }

    fn paint_lines(&self, scale: &Scale, window: &mut Window) {
        // Areas first, so lines stay on top.
        for d in self.drawn.iter() {
            let (color, _, opacity) = self.lines[d.index];
            let opacity = if self.stacked && opacity == 0.0 { 0.15 } else { opacity };
            if opacity == 0.0 {
                continue;
            }
            for run in runs(&d.points, self.connect) {
                let mut area = PathBuilder::fill();
                area.move_to(point(scale.x(run[0].0), scale.y(run[0].2)));
                for (t, _, top) in &run[1..] {
                    area.line_to(point(scale.x(*t), scale.y(*top)));
                }
                for (t, bottom, _) in run.iter().rev() {
                    area.line_to(point(scale.x(*t), scale.y(*bottom)));
                }
                area.close();
                if let Ok(area) = area.build() {
                    window.paint_path(area, color.opacity(opacity));
                }
            }
        }
        for d in self.drawn.iter() {
            let (color, dash, _) = self.lines[d.index];
            for run in runs(&d.points, self.connect) {
                let points: Vec<Point<Pixels>> = run.iter().map(|(t, _, top)| point(scale.x(*t), scale.y(*top))).collect();
                stroke(&points, self.line_width, dash, color, window);
            }
        }
    }

    fn paint_bars(&self, scale: &Scale, window: &mut Window) {
        let mut times: Vec<f64> = self.drawn.iter().flat_map(|d| d.points.iter().map(|(t, _)| *t)).collect();
        times.sort_by(f64::total_cmp);
        times.dedup();
        let gap = times.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min);
        let slot = if gap.is_finite() { scale.x(scale.start + gap) - scale.x(scale.start) } else { scale.plot.size.width / 4.0 };
        let groups = if self.stacked { 1 } else { self.drawn.len().max(1) };
        let width = (slot * 0.8 / groups as f32).max(px(1.));
        for (n, d) in self.drawn.iter().enumerate() {
            let (color, _, _) = self.lines[d.index];
            let shift = if self.stacked { -width / 2.0 } else { -slot * 0.4 + width * n as f32 };
            for (t, v) in &d.points {
                let Some((bottom, top)) = v else { continue };
                let (y0, y1) = (scale.y(*bottom), scale.y(*top));
                let bar = Bounds { origin: point(scale.x(*t) + shift, y0.min(y1)), size: size(width, (y0 - y1).abs().max(px(1.))) };
                window.paint_quad(fill(bar, color.opacity(0.8)));
            }
        }
    }
}

/// The pointer on a chart: hovering, dragging to zoom, clicking a line.
struct Handlers {
    state: Entity<ChartState>,
    drawn: Rc<Vec<Drawn>>,
    on_hover: Option<OnHover>,
    on_zoom: Option<OnZoom>,
    on_zoom_out: Option<OnAction>,
    on_open: Option<OnOpen>,
    opens: Vec<bool>,
    window: (f64, f64),
    y: (Option<f64>, Option<f64>),
    stacked: bool,
}

impl Handlers {
    fn scale(&self, bounds: Bounds<Pixels>) -> Scale {
        let (bottom, top, _) = value_axis(&self.drawn, self.y.0, self.y.1, ((f32::from(plot_of(bounds).size.height) / 36.0) as usize).clamp(2, 6));
        let _ = self.stacked;
        Scale { plot: plot_of(bounds), start: self.window.0, end: self.window.1, bottom, top }
    }

    fn listen(self, bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window) {
        let this = Rc::new(self);
        let scale = this.scale(bounds);
        window.on_mouse_event({
            let (this, hitbox) = (this.clone(), hitbox.clone());
            move |e: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                let inside = hitbox.is_hovered(window);
                let x = e.position.x.clamp(scale.plot.origin.x, scale.plot.origin.x + scale.plot.size.width);
                let moved = this.state.update(cx, |s, cx| {
                    let hover = inside.then_some(e.position);
                    if let Some(drag) = &mut s.drag {
                        drag.1 = x;
                    }
                    let changed = s.hover != hover || s.drag.is_some();
                    s.hover = hover;
                    if changed {
                        cx.notify();
                    }
                    changed
                });
                if moved && let Some(on_hover) = &this.on_hover {
                    on_hover(inside.then(|| scale.time_at(e.position.x)), window, cx);
                }
            }
        });
        window.on_mouse_event({
            let (this, hitbox) = (this.clone(), hitbox.clone());
            move |e: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || e.button != MouseButton::Left || !hitbox.is_hovered(window) {
                    return;
                }
                if e.click_count >= 2 {
                    this.state.update(cx, |s, _| s.drag = None);
                    if let Some(f) = &this.on_zoom_out {
                        f(window, cx);
                    }
                    return;
                }
                if this.on_zoom.is_some() || this.on_open.is_some() {
                    this.state.update(cx, |s, _| s.drag = Some((e.position.x, e.position.x)));
                }
            }
        });
        window.on_mouse_event({
            let this = this.clone();
            move |e: &MouseUpEvent, phase, window, cx| {
                if !phase.bubble() || e.button != MouseButton::Left {
                    return;
                }
                let Some((a, b)) = this.state.update(cx, |s, cx| {
                    let drag = s.drag.take();
                    if drag.is_some() {
                        cx.notify();
                    }
                    drag
                }) else {
                    return;
                };
                if (a - b).abs() > px(4.) {
                    if let Some(f) = &this.on_zoom {
                        let (t0, t1) = (scale.time_at(a.min(b)), scale.time_at(a.max(b)));
                        f(t0.floor(), t1.ceil(), window, cx);
                    }
                } else if let Some(f) = &this.on_open
                    && let Some(index) = hit(&this.drawn, &scale, e.position)
                    && this.opens.get(index).copied().unwrap_or(false)
                {
                    f(index, window, cx);
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn legend(id: &SharedString, lines: &[Line], hidden: &HashSet<String>, columns: &[SharedString], place: Legend, state: Entity<ChartState>, on_open: Option<OnOpen>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    let keys: Rc<Vec<String>> = Rc::new(lines.iter().enumerate().map(|(i, l)| key_of(i, l)).collect());
    let toggle = move |state: &Entity<ChartState>, keys: &Rc<Vec<String>>, index: usize, only: bool, cx: &mut App| {
        state.update(cx, |s, cx| {
            let key = &keys[index];
            if only {
                // Clicking the only series shown shows them all again.
                let alone = !s.hidden.contains(key) && keys.iter().all(|k| k == key || s.hidden.contains(k));
                s.hidden = if alone { HashSet::new() } else { keys.iter().filter(|k| *k != key).cloned().collect() };
            } else if !s.hidden.remove(key) {
                s.hidden.insert(key.clone());
            }
            cx.notify();
        });
    };
    let item = |index: usize, line: &Line| {
        let off = hidden.contains(&keys[index]);
        let (state, keys) = (state.clone(), keys.clone());
        let link = line.opens.clone().zip(on_open.clone()).map(|(what, open)| {
            div()
                .id(SharedString::from(format!("{id}-open-{index}"))).test_support()
                .flex_none()
                .invisible()
                .group_hover(SharedString::from(format!("{id}-item-{index}")), |d| d.visible())
                .text_color(muted)
                .hover(|d| d.text_color(fg))
                .cursor_pointer()
                .child(crate::icons::Icon::new(crate::icons::Lucide::ExternalLink).xsmall())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("Open {what}")).build(window, cx))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    open(index, window, cx);
                })
        });
        div()
            .id(SharedString::from(format!("{id}-legend-{index}"))).test_support()
            .group(SharedString::from(format!("{id}-item-{index}")))
            .h_flex()
            .min_w_0()
            .gap_1()
            .items_center()
            .cursor_pointer()
            .when(off, |d| d.opacity(0.4))
            .hover(|d| d.text_color(fg))
            .on_click(move |e, _, cx| {
                let m = e.modifiers();
                toggle(&state, &keys, index, !(m.platform || m.control), cx);
            })
            .child(div().flex_none().w(px(10.)).h(px(3.)).rounded_sm().bg(line.color))
            .child(div().min_w_0().truncate().child(line.label.clone()))
            .children(link)
    };
    let base = div().id(SharedString::from(format!("{id}-legend"))).test_support().overflow_y_scroll().text_xs().text_color(muted);
    let base = match place {
        Legend::Right => base.flex_none().w(relative(0.34)).max_w(px(280.)),
        _ => base.max_h(relative(0.4)),
    };
    if columns.is_empty() {
        let list = lines.iter().enumerate().map(|(i, l)| item(i, l).max_w_full().children(l.values.iter().map(|v| div().pl_2().text_color(fg).child(v.clone()))));
        return match place {
            Legend::Right => base.v_flex().gap_0p5().children(list).into_any_element(),
            _ => base.h_flex().flex_wrap().gap_x_2p5().gap_y_0p5().children(list).into_any_element(),
        };
    }
    let header = div().h_flex().gap_2().child(div().flex_1()).children(columns.iter().map(|c| div().w(px(64.)).text_right().font_medium().child(c.clone())));
    let rows = lines.iter().enumerate().map(|(i, l)| {
        div().h_flex().gap_2().child(item(i, l).flex_1()).children(l.values.iter().map(|v| div().w(px(64.)).flex_none().text_right().text_color(fg).child(v.clone())))
    });
    base.v_flex().gap_0p5().child(header).children(rows).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Drawn, Line, drawn, nearest_time, nice_ticks, runs, time_ticks, value_axis};

    fn line(points: &[(f64, Option<f64>)]) -> Line {
        Line::new("x", gpui_kit::red(), points.to_vec())
    }

    #[test]
    fn stacked_series_sit_on_the_ones_before_them() {
        let (a, b) = (line(&[(0.0, Some(1.0)), (60.0, Some(2.0))]), line(&[(0.0, Some(3.0)), (60.0, None)]));
        let stacked = drawn(&[(0, &a), (1, &b)], true);
        assert_eq!(stacked[1], Drawn { index: 1, points: vec![(0.0, Some((1.0, 4.0))), (60.0, None)] });
        let apart = drawn(&[(0, &a), (1, &b)], false);
        assert_eq!(apart[1].points[0], (0.0, Some((0.0, 3.0))));
    }

    #[test]
    fn the_value_axis_ends_on_round_numbers_and_takes_negatives() {
        assert_eq!(nice_ticks(0.0, 18.0, 5), [0.0, 5.0, 10.0, 15.0, 20.0]);
        assert_eq!(nice_ticks(-3.0, 7.0, 6), [-5.0, -2.5, 0.0, 2.5, 5.0, 7.5]);
        assert_eq!(nice_ticks(0.0, 0.0, 5), [0.0, 0.25, 0.5, 0.75, 1.0]);
        let d = drawn(&[(0, &line(&[(0.0, Some(0.37))]))], false);
        let (bottom, top, ticks) = value_axis(&d, None, None, 5);
        assert_eq!((bottom, top), (0.0, 0.4));
        assert_eq!(ticks.len(), 5);
        // A fixed range is kept as given.
        let (bottom, top, _) = value_axis(&d, Some(0.0), Some(1.0), 5);
        assert_eq!((bottom, top), (0.0, 1.0));
    }

    #[test]
    fn gaps_split_a_series_unless_drawn_over() {
        let d = drawn(&[(0, &line(&[(0.0, Some(1.0)), (1.0, None), (2.0, Some(2.0)), (3.0, Some(3.0))]))], false);
        assert_eq!(runs(&d[0].points, false).len(), 2);
        assert_eq!(runs(&d[0].points, true).len(), 1);
        assert_eq!(nearest_time(&d, 1.4), Some(1.0));
        assert_eq!(nearest_time(&d, 2.6), Some(3.0));
    }

    #[test]
    fn times_along_the_bottom_fall_on_round_steps() {
        let ticks = time_ticks(30.0, 3630.0, 6);
        assert_eq!(ticks.windows(2).map(|w| w[1] - w[0]).next(), Some(600.0));
        assert!(ticks.iter().all(|t| (*t % 600.0).abs() < 1e-9));
        assert!(time_ticks(0.0, 600.0, 10).len() <= 11);
    }
}
