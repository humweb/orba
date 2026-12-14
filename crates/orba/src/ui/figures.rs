//! Single figures for dashboards: a [`Gauge`] (a value against a maximum), a
//! [`StatTile`] (one big number, with a [`Sparkline`] of how it got there),
//! and [`Bars`] (values side by side, to compare them now).

use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// The gauge's sweep: 240°, from lower left round to lower right.
const SWEEP: f32 = 240.0;
const FROM: f32 = 150.0;

/// A point on a circle, `degrees` clockwise from three o'clock.
fn on_circle(center: Point<Pixels>, radius: Pixels, degrees: f32) -> Point<Pixels> {
    let r = degrees.to_radians();
    point(center.x + radius * r.cos(), center.y + radius * r.sin())
}

fn arc(center: Point<Pixels>, radius: Pixels, width: Pixels, from: f32, to: f32, color: Hsla, window: &mut Window) {
    if to - from < 0.1 {
        return;
    }
    let mut path = PathBuilder::stroke(width);
    path.move_to(on_circle(center, radius, from));
    // Arcs of at most 120° each, so none is ambiguous.
    let steps = ((to - from) / 120.0).ceil().max(1.0) as usize;
    for i in 1..=steps {
        let at = from + (to - from) * i as f32 / steps as f32;
        path.arc_to(point(radius, radius), px(0.), false, true, on_circle(center, radius, at));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
    // Round ends.
    for at in [from, to] {
        let p = on_circle(center, radius, at);
        window.paint_quad(fill(Bounds::centered_at(p, size(width, width)), color).corner_radii(width / 2.0));
    }
}

/// A value against a maximum, as a 240° arc with the value written in it:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::figures::Gauge;
/// # use gpui_kit::component::ActiveTheme as _;
///
/// fn disk(cx: &App) -> Gauge {
///     Gauge::new("disk", 0.72, "72%").color(cx.theme().warning).name("/var")
/// }
/// ```
#[derive(IntoElement)]
pub struct Gauge {
    id: SharedString,
    share: f32,
    text: SharedString,
    color: Option<Hsla>,
    name: Option<SharedString>,
}

impl Gauge {
    /// `share` of the maximum (0–1, clamped), and the value as written.
    pub fn new(id: impl Into<SharedString>, share: f64, text: impl Into<SharedString>) -> Self {
        let share = if share.is_finite() { share.clamp(0.0, 1.0) as f32 } else { 0.0 };
        Self { id: id.into(), share, text: text.into(), color: None, name: None }
    }

    /// The arc's colour (the first chart colour unless given).
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// What is measured, under the gauge.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }
}

impl RenderOnce for Gauge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (track, color, muted) = (theme.muted, self.color.unwrap_or(theme.chart_1), theme.muted_foreground);
        let share = self.share;
        let dial = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                // Fits the room: the arc is a circle's top 5/6, so it's wider than tall.
                let radius = (bounds.size.width / 2.0).min(bounds.size.height / 1.55) * 0.82;
                let width = (radius * 0.2).max(px(3.));
                let center = point(bounds.center().x, bounds.origin.y + (bounds.size.height - radius * 1.5) / 2.0 + radius);
                arc(center, radius, width, FROM, FROM + SWEEP, track, window);
                if share > 0.001 {
                    arc(center, radius, width, FROM, FROM + SWEEP * share, color, window);
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .id(self.id.clone()).test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .v_flex()
            .items_center()
            .child(div().relative().flex_1().w_full().min_h(px(40.)).child(dial).child(div().absolute().inset_0().flex().items_center().justify_center().font_semibold().child(self.text.clone())))
            .children(self.name.map(|name| div().max_w_full().truncate().text_xs().text_color(muted).child(name)))
    }
}

/// A line of how values went, stretched to its room, without axes:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::figures::Sparkline;
///
/// fn trend(color: Hsla) -> Sparkline {
///     Sparkline::new("trend", vec![Some(1.0), Some(3.0), None, Some(2.0)], color)
/// }
/// ```
#[derive(IntoElement)]
pub struct Sparkline {
    id: SharedString,
    values: Vec<Option<f64>>,
    color: Hsla,
}

impl Sparkline {
    pub fn new(id: impl Into<SharedString>, values: Vec<Option<f64>>, color: Hsla) -> Self {
        Self { id: id.into(), values, color }
    }
}

/// Where each value goes in a box of `width` × `height`: left to right, the
/// lowest at the bottom; none for missing values, nothing under two values.
pub(crate) fn spark_points(values: &[Option<f64>], width: f32, height: f32) -> Vec<Option<(f32, f32)>> {
    let finite: Vec<f64> = values.iter().flatten().copied().filter(|v| v.is_finite()).collect();
    if finite.len() < 2 {
        return Vec::new();
    }
    let min = finite.iter().copied().fold(f64::INFINITY, f64::min);
    let max = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = if max > min { max - min } else { 1.0 };
    let last = (values.len() - 1).max(1) as f32;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| v.filter(|v| v.is_finite()).map(|v| (width * i as f32 / last, 1.0 + (height - 2.0) * (1.0 - ((v - min) / span) as f32))))
        .collect()
}

impl RenderOnce for Sparkline {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (values, color) = (self.values, self.color);
        let line = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let points = spark_points(&values, f32::from(bounds.size.width), f32::from(bounds.size.height));
                let mut run: Vec<Point<Pixels>> = Vec::new();
                let flush = |run: &mut Vec<Point<Pixels>>, window: &mut Window| {
                    if run.len() >= 2 {
                        let mut path = PathBuilder::stroke(px(1.5));
                        path.move_to(run[0]);
                        for p in &run[1..] {
                            path.line_to(*p);
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    }
                    run.clear();
                };
                for p in points {
                    match p {
                        Some((x, y)) => run.push(point(bounds.origin.x + px(x), bounds.origin.y + px(y))),
                        None => flush(&mut run, window),
                    }
                }
                flush(&mut run, window);
            },
        )
        .size_full();
        div().id(self.id).test_support().w_full().h(px(28.)).child(line)
    }
}

/// How a stat's colour shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatColor {
    /// The number in it.
    #[default]
    Value,
    /// The tile filled with it.
    Background,
    None,
}

/// One big number, centred in its room, with what it is above it and,
/// optionally, a sparkline of its values below:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::figures::{StatColor, StatTile};
/// # use gpui_kit::component::ActiveTheme as _;
///
/// fn pods(cx: &App) -> StatTile {
///     StatTile::new("pods", "42").name("Running pods").color(cx.theme().success, StatColor::Value).sparkline(vec![Some(40.0), Some(42.0)])
/// }
/// ```
#[derive(IntoElement)]
pub struct StatTile {
    id: SharedString,
    text: SharedString,
    name: Option<SharedString>,
    color: Option<Hsla>,
    mode: StatColor,
    sparkline: Option<Vec<Option<f64>>>,
}

impl StatTile {
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into(), name: None, color: None, mode: StatColor::Value, sparkline: None }
    }

    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The colour the value is (a threshold's), and how it shows.
    pub fn color(mut self, color: Hsla, mode: StatColor) -> Self {
        self.color = Some(color);
        self.mode = mode;
        self
    }

    pub fn sparkline(mut self, values: Vec<Option<f64>>) -> Self {
        self.sparkline = Some(values);
        self
    }
}

impl RenderOnce for StatTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let solid = self.mode == StatColor::Background && self.color.is_some();
        let value_color = match (self.mode, self.color) {
            (StatColor::Value, Some(c)) => c,
            _ if solid => theme.primary_foreground,
            _ => theme.foreground,
        };
        let name_color = if solid { theme.primary_foreground.opacity(0.85) } else { theme.muted_foreground };
        let line_color = if solid { theme.primary_foreground } else { self.color.unwrap_or(theme.chart_1) };
        div()
            .id(self.id.clone()).test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .v_flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .overflow_hidden()
            .when_some(self.color.filter(|_| solid), |d, c| d.bg(c))
            .children(self.name.map(|name| div().max_w_full().px_1().truncate().text_xs().text_color(name_color).child(name)))
            .child(div().max_w_full().truncate().text_3xl().font_semibold().line_height(relative(1.15)).text_color(value_color).child(self.text))
            .children(self.sparkline.map(|values| div().w_full().px_1().child(Sparkline::new(SharedString::from(format!("{}-spark", self.id)), values, line_color))))
    }
}

/// One bar: what it is, its length as a share of the longest (0–1), the
/// value as written and its colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub label: SharedString,
    pub share: f64,
    pub text: SharedString,
    pub color: Hsla,
    /// What clicking the bar opens, when it opens anything.
    pub opens: Option<SharedString>,
}

/// Values side by side to compare them: a bar per value, across (the label
/// beside it) or upright:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::figures::{Bar, Bars};
/// # use gpui_kit::component::ActiveTheme as _;
///
/// fn by_namespace(cx: &App) -> Bars {
///     let c = cx.theme().chart_1;
///     Bars::new("ns", vec![
///         Bar { label: "shop".into(), share: 1.0, text: "2.1 cores".into(), color: c, opens: None },
///         Bar { label: "auth".into(), share: 0.4, text: "0.8 cores".into(), color: c, opens: None },
///     ])
/// }
/// ```
#[derive(IntoElement)]
pub struct Bars {
    id: SharedString,
    bars: Vec<Bar>,
    upright: bool,
    on_open: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Bars {
    pub fn new(id: impl Into<SharedString>, bars: Vec<Bar>) -> Self {
        Self { id: id.into(), bars, upright: false, on_open: None }
    }

    /// Bars standing up, side by side, instead of across.
    pub fn upright(mut self, upright: bool) -> Self {
        self.upright = upright;
        self
    }

    /// Clicking a bar that [opens](Bar::opens) something, with its index.
    pub fn on_open(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Bars {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, track, fg) = (theme.muted_foreground, theme.muted, theme.foreground);
        let id = self.id.clone();
        let rows = self.bars.into_iter().enumerate().map(|(index, bar)| {
            let share = if bar.share.is_finite() { bar.share.clamp(0.0, 1.0) as f32 } else { 0.0 };
            let open = bar.opens.clone().zip(self.on_open.clone());
            let tip = bar.opens.clone().map(|what| format!("{}: {} — click to open {what}", bar.label, bar.text)).unwrap_or_else(|| format!("{}: {}", bar.label, bar.text));
            let item = div()
                .id(SharedString::from(format!("{id}-bar-{index}"))).test_support()
                .when(open.is_some(), |d| d.cursor_pointer().hover(|d| d.text_color(fg)))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .when_some(open, |d, (_, open)| d.on_click(move |_, window, cx| open(index, window, cx)));
            if self.upright {
                item.flex_1()
                    .min_w_0()
                    .h_full()
                    .v_flex()
                    .items_center()
                    .gap_0p5()
                    .child(div().text_xs().child(bar.text.clone()))
                    .child(div().flex_1().w(relative(0.7)).v_flex().justify_end().child(div().w_full().h(relative(share)).min_h(px(1.)).rounded_t_sm().bg(bar.color.opacity(0.85))))
                    .child(div().max_w_full().truncate().text_xs().text_color(muted).child(bar.label.clone()))
                    .into_any_element()
            } else {
                item.h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .child(div().w(relative(0.3)).flex_none().truncate().text_color(muted).child(bar.label.clone()))
                    .child(div().flex_1().h(px(10.)).rounded_sm().bg(track.opacity(0.5)).child(div().h_full().w(relative(share)).rounded_sm().bg(bar.color.opacity(0.85))))
                    .child(div().flex_none().min_w(px(56.)).text_right().child(bar.text.clone()))
                    .into_any_element()
            }
        });
        let list = div().id(self.id).test_support().size_full().min_h_0();
        if self.upright { list.h_flex().gap_1().items_end().children(rows) } else { list.v_flex().gap_1().overflow_y_scroll().children(rows) }
    }
}

#[cfg(test)]
mod tests {
    use super::spark_points;

    #[test]
    fn a_sparkline_spans_its_box_lowest_at_the_bottom() {
        let p = spark_points(&[Some(1.0), None, Some(3.0)], 100.0, 30.0);
        assert_eq!(p, [Some((0.0, 29.0)), None, Some((100.0, 1.0))]);
        assert!(spark_points(&[Some(1.0)], 100.0, 30.0).is_empty());
        // All the same: a flat line.
        assert!(spark_points(&[Some(2.0), Some(2.0)], 10.0, 10.0).iter().flatten().all(|(_, y)| *y == 9.0));
    }
}
