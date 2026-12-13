//! [`TimeSeriesChart`]: values over time, one line or filled area per
//! series, with a legend, the times along the bottom and the values up the
//! side written the way the app writes them (cores, bytes, requests per
//! second).

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::chart::AreaChart;
use gpui_kit::*;

/// One series: what it is called, its colour, whether the area under it is
/// filled, and its points as (seconds since 1970, value).
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub label: SharedString,
    pub color: Hsla,
    pub filled: bool,
    pub points: Vec<(f64, f64)>,
}

impl Series {
    pub fn new(label: impl Into<SharedString>, color: Hsla, points: Vec<(f64, f64)>) -> Self {
        Self { label: label.into(), color, filled: false, points }
    }

    /// Fills the area under the line, for the series that matters most
    /// (usage, beside its requests and limits).
    pub fn filled(mut self) -> Self {
        self.filled = true;
        self
    }
}

/// One moment of the chart: its time and each series' value then.
#[derive(Clone, Debug)]
struct Moment {
    label: SharedString,
    values: Vec<f64>,
}

/// Lines up the series on one set of times, oldest first. A series with no
/// point at a time takes its last value before it (or 0 before its first).
fn moments(series: &[Series], time_label: &dyn Fn(f64) -> String) -> Vec<Moment> {
    let mut times: BTreeMap<i64, ()> = BTreeMap::new();
    for s in series {
        for (time, _) in &s.points {
            times.insert(time.round() as i64, ());
        }
    }
    let mut last = vec![0.0; series.len()];
    let lookups: Vec<BTreeMap<i64, f64>> = series.iter().map(|s| s.points.iter().map(|(t, v)| (t.round() as i64, *v)).collect()).collect();
    times
        .keys()
        .map(|time| {
            for (index, lookup) in lookups.iter().enumerate() {
                if let Some(value) = lookup.get(time).filter(|v| v.is_finite()) {
                    last[index] = *value;
                }
            }
            Moment { label: time_label(*time as f64).into(), values: last.clone() }
        })
        .collect()
}

/// Values over time. Give it the series and how to write a value:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::chart::{Series, TimeSeriesChart};
///
/// fn cpu(cx: &App) -> TimeSeriesChart {
///     let usage = vec![(1_700_000_000.0, 0.2), (1_700_000_060.0, 0.35)];
///     TimeSeriesChart::new("cpu", vec![Series::new("Usage", cx.theme().chart_1, usage).filled()]).format(|cores| format!("{cores:.2}"))
/// }
/// # use gpui_kit::component::ActiveTheme as _;
/// ```
#[derive(IntoElement)]
pub struct TimeSeriesChart {
    id: SharedString,
    series: Vec<Series>,
    format: Rc<dyn Fn(f64) -> String>,
    time_label: Rc<dyn Fn(f64) -> String>,
    height: Pixels,
}

impl TimeSeriesChart {
    pub fn new(id: impl Into<SharedString>, series: Vec<Series>) -> Self {
        Self { id: id.into(), series, format: Rc::new(|value| format!("{value}")), time_label: Rc::new(clock_time), height: px(180.) }
    }

    /// How a value is written on the axis and in the tooltip.
    pub fn format(mut self, format: impl Fn(f64) -> String + 'static) -> Self {
        self.format = Rc::new(format);
        self
    }

    /// How a time (seconds since 1970) is written along the bottom; the
    /// hour and minute in UTC unless given.
    pub fn time_label(mut self, label: impl Fn(f64) -> String + 'static) -> Self {
        self.time_label = Rc::new(label);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        self.series.iter().all(|s| s.points.is_empty())
    }
}

/// `14:05`, for a time in seconds since 1970 (UTC).
pub fn clock_time(seconds: f64) -> String {
    let minutes = (seconds / 60.0).floor() as i64;
    format!("{:02}:{:02}", minutes.div_euclid(60).rem_euclid(24), minutes.rem_euclid(60))
}

impl RenderOnce for TimeSeriesChart {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, series, format, time_label, height } = self;
        let data = moments(&series, time_label.as_ref());
        let mut chart = AreaChart::new(data).id(SharedString::from(format!("{id}-chart"))).x(|m: &Moment| m.label.clone()).linear().tick_margin(10);
        for (index, s) in series.iter().enumerate() {
            let fill = if s.filled { s.color.opacity(0.18) } else { s.color.opacity(0.0) };
            chart = chart.y(move |m: &Moment| m.values.get(index).copied().unwrap_or(0.0)).stroke(s.color).fill(fill).name(s.label.clone());
        }
        let axis_format = format.clone();
        let chart = chart.y_tick_format(move |value| axis_format(value)).tooltip_value(move |_, _, value| format(value).into());
        let muted = cx.theme().muted_foreground;
        let legend = div().h_flex().flex_wrap().gap_3().text_xs().text_color(muted).children(series.iter().map(|s| {
            div().h_flex().gap_1().items_center().child(div().size_2().rounded_full().bg(s.color)).child(s.label.clone())
        }));
        div().id(id).v_flex().gap_2().w_full().child(div().h(height).w_full().child(chart)).child(legend)
    }
}

#[cfg(test)]
mod tests {
    // Named, not `super::*`: the glob of `gpui_kit` brings a `test` that clashes with `#[test]`.
    use super::{Series, clock_time, moments};

    #[test]
    fn series_are_lined_up_on_one_set_of_times() {
        let red = gpui_kit::red();
        let a = Series::new("a", red, vec![(60.0, 1.0), (120.0, 2.0), (180.0, 3.0)]);
        let b = Series::new("b", red, vec![(120.0, 10.0)]);
        let lined = moments(&[a, b], &clock_time);
        let rows: Vec<(String, Vec<f64>)> = lined.into_iter().map(|m| (m.label.to_string(), m.values)).collect();
        // b is 0 before its first point and keeps its last value after.
        assert_eq!(rows, [("00:01".into(), vec![1.0, 0.0]), ("00:02".into(), vec![2.0, 10.0]), ("00:03".into(), vec![3.0, 10.0])]);
    }

    #[test]
    fn times_are_written_as_hours_and_minutes() {
        assert_eq!(clock_time(1_700_000_000.0), "22:13");
        assert_eq!(clock_time(0.0), "00:00");
    }
}
