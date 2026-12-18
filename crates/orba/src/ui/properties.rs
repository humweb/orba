//! Read-only facts about something, a label and a value per row: an object's details, a file's
//! information, a connection's settings as they are.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Rows of a label and its value, with a line between rows and an optional title over them.
///
/// The value can be anything: text (selectable with [`super::ReadingOrder`]), chips, a link, a
/// [`super::SecretValue`]. Labels line up at one width, 130 pixels unless set.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::PropertyList;
///
/// let details = PropertyList::new("details").title("Metadata").row("Name", "web-1").row("Namespace", "shop");
/// ```
#[derive(IntoElement)]
pub struct PropertyList {
    id: ElementId,
    title: Option<SharedString>,
    label_width: Pixels,
    rows: Vec<(SharedString, AnyElement)>,
}

impl PropertyList {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), title: None, label_width: px(130.), rows: Vec::new() }
    }

    /// A heading over the rows.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// How wide the labels are.
    pub fn label_width(mut self, width: Pixels) -> Self {
        self.label_width = width;
        self
    }

    /// A row: what it is, and its value.
    pub fn row(mut self, label: impl Into<SharedString>, value: impl IntoElement) -> Self {
        self.rows.push((label.into(), value.into_any_element()));
        self
    }

    /// Whether it has no rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl RenderOnce for PropertyList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        div()
            .id(self.id)
            .test_support()
            .v_flex()
            .when_some(self.title, |list, title| list.child(div().pb_1p5().text_xs().font_semibold().text_color(muted).child(title)))
            .children(self.rows.into_iter().map(|(label, value)| {
                div()
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .child(div().w(self.label_width).flex_none().text_color(muted).child(label))
                    .child(div().flex_1().min_w_0().child(value))
            }))
    }
}
