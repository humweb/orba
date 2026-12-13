//! [`RingChart`]: concentric rings, each a share of a whole (CPU requested
//! of what a node can give, pods running of all pods), with a title, a
//! legend and a warning; or one ring of several parts with a number in it.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::chart::PieChart;
use gpui_kit::*;

/// One part of a ring: how much, in what colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub value: f64,
    pub color: Hsla,
}

/// One ring: its parts out of `total`; what is left of the total shows as
/// the empty track. With a total of zero the parts make the whole ring.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub parts: Vec<Part>,
    pub total: f64,
}

impl Ring {
    /// A share of a whole: `value` of `total`, in `color`.
    pub fn share(value: f64, total: f64, color: Hsla) -> Self {
        Self { parts: vec![Part { value, color }], total }
    }

    /// A whole split into parts (statuses), with no empty track.
    pub fn parts(parts: Vec<Part>) -> Self {
        Self { parts, total: 0.0 }
    }

    /// The arcs to draw, the track last: values never below zero, the
    /// track whatever the parts leave of the total.
    fn arcs(&self, track: Hsla) -> Vec<(f32, Hsla)> {
        let mut arcs: Vec<(f32, Hsla)> = self.parts.iter().map(|p| (p.value.max(0.0) as f32, p.color)).collect();
        let used: f64 = self.parts.iter().map(|p| p.value.max(0.0)).sum();
        let left = (self.total - used).max(0.0);
        if left > 0.0 || arcs.iter().all(|(v, _)| *v == 0.0) {
            arcs.push((left.max(if used == 0.0 { 1.0 } else { 0.0 }) as f32, track));
        }
        arcs
    }
}

/// Concentric rings, the first outermost, with what they mean beside them:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::rings::{Ring, RingChart};
/// # use gpui_kit::component::ActiveTheme as _;
///
/// fn cpu(cx: &App) -> RingChart {
///     let theme = cx.theme();
///     RingChart::new("cpu", vec![Ring::share(1.2, 4.0, theme.chart_1), Ring::share(0.8, 4.0, theme.chart_2)])
///         .title("CPU")
///         .legend("Usage: 1.2", theme.chart_1)
///         .legend("Requests: 0.8", theme.chart_2)
/// }
/// ```
#[derive(IntoElement)]
pub struct RingChart {
    id: SharedString,
    rings: Vec<Ring>,
    title: Option<SharedString>,
    center: Option<SharedString>,
    legend: Vec<(SharedString, Hsla)>,
    warning: Option<SharedString>,
    size: Pixels,
}

impl RingChart {
    pub fn new(id: impl Into<SharedString>, rings: Vec<Ring>) -> Self {
        Self { id: id.into(), rings, title: None, center: None, legend: Vec::new(), warning: None, size: px(110.) }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Text in the middle (a count).
    pub fn center(mut self, text: impl Into<SharedString>) -> Self {
        self.center = Some(text.into());
        self
    }

    /// A line of the legend, with its colour's swatch.
    pub fn legend(mut self, text: impl Into<SharedString>, color: Hsla) -> Self {
        self.legend.push((text.into(), color));
        self
    }

    /// Something wrong with these numbers (limits above capacity).
    pub fn warning(mut self, text: impl Into<SharedString>) -> Self {
        self.warning = Some(text.into());
        self
    }

    /// The rings' diameter (110px unless set).
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// Just the rings, for beside other things (a card's corner).
    fn rings_element(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let track = theme.muted;
        let radius = f32::from(self.size) / 2.0;
        let count = self.rings.len().max(1) as f32;
        // Each ring as thick as fits, the rings a little apart, the middle left open.
        let band = (radius * 0.55) / count;
        let thickness = (band * 0.8).max(3.0);
        let mut square = div().relative().size(self.size).flex_none();
        for (index, ring) in self.rings.iter().enumerate() {
            let outer = radius - band * index as f32;
            let arcs = ring.arcs(track);
            let chart = PieChart::new(arcs)
                .id(SharedString::from(format!("{}-ring-{index}", self.id)))
                .interactive(false)
                .value(|arc: &(f32, Hsla)| arc.0)
                .color(|arc: &(f32, Hsla)| arc.1)
                .outer_radius(outer)
                .inner_radius((outer - thickness).max(0.0));
            square = square.child(div().absolute().inset_0().child(chart));
        }
        if let Some(center) = &self.center {
            square = square.child(div().absolute().inset_0().flex().items_center().justify_center().text_lg().font_semibold().child(center.clone()));
        }
        square
    }
}

impl RenderOnce for RingChart {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let rings = self.rings_element(cx);
        // Lines too long for the room end in "…".
        let legend = div().v_flex().max_w_full().min_w_0().gap_0p5().text_xs().text_color(muted).children(self.legend.iter().map(|(text, color)| {
            div().h_flex().min_w_0().gap_1p5().items_center().child(div().size_2p5().flex_none().rounded_sm().bg(*color)).child(div().min_w_0().truncate().child(text.clone()))
        }));
        div()
            .id(self.id.clone())
            .v_flex()
            .max_w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .p_2()
            .children(self.title.clone().map(|title| div().text_sm().font_medium().child(title)))
            .child(rings)
            .child(legend)
            .children(self.warning.clone().map(|text| div().text_xs().text_color(warning).child(text)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Part, Ring};

    #[test]
    fn what_a_ring_leaves_of_its_total_is_the_empty_track() {
        let (red, track) = (gpui_kit::red(), gpui_kit::black());
        let arcs = Ring::share(1.0, 4.0, red).arcs(track);
        assert_eq!(arcs, [(1.0, red), (3.0, track)]);
        // More than the total: no track, and never a negative arc.
        assert_eq!(Ring::share(5.0, 4.0, red).arcs(track), [(5.0, red)]);
        assert_eq!(Ring::share(-1.0, 4.0, red).arcs(track), [(0.0, red), (4.0, track)]);
        // Nothing at all: an empty ring, still drawn.
        assert_eq!(Ring::share(0.0, 0.0, red).arcs(track), [(0.0, red), (1.0, track)]);
        // Parts of a whole fill it.
        assert_eq!(Ring::parts(vec![Part { value: 2.0, color: red }, Part { value: 1.0, color: track }]).arcs(track), [(2.0, red), (1.0, track)]);
    }
}
