use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::{space, width};

/// A page of an app: a title, an optional line saying what it is for,
/// actions at the top right, and the content below, which scrolls.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::button::Button;
/// use orba::ui::{Page, Section};
///
/// fn page() -> impl IntoElement {
///     Page::new("Backups")
///         .description("Copies of your data, kept on this computer.")
///         .action(Button::new("backup-now").label("Back up now"))
///         .child(Section::new("Schedule").description("When copies are made.").child("Every night"))
/// }
/// ```
///
/// A page of fields or prose calls [`Page::narrow`], so lines stay short
/// enough to read; a page holding a table or an editor calls
/// [`Page::fill`], so its content gets the whole height and scrolls itself.
#[derive(IntoElement)]
pub struct Page {
    title: SharedString,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
    children: Vec<AnyElement>,
    max_width: Option<Pixels>,
    fill: bool,
}

impl Page {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), description: None, actions: Vec::new(), children: Vec::new(), max_width: None, fill: false }
    }

    /// One line under the title saying what the page is for.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Something to do with the whole page, at the top right. The main
    /// one goes last and is the only primary button.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Keeps the content to a readable width: for forms, settings and text.
    pub fn narrow(mut self) -> Self {
        self.max_width = Some(width::READING);
        self
    }

    /// Gives the content all the height left and does not scroll it: for
    /// a table, an editor or a split view, which scroll themselves.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

impl ParentElement for Page {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Page {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let header = div()
            .flex_none()
            .h_flex()
            .items_start()
            .justify_between()
            .gap(space::LG)
            .child(
                div()
                    .v_flex()
                    .gap(space::XS)
                    .min_w_0()
                    .child(div().text_xl().font_semibold().line_height(relative(1.2)).child(self.title))
                    .when_some(self.description, |this, description| this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(description))),
            )
            .when(!self.actions.is_empty(), |this| this.child(div().flex_none().h_flex().items_center().gap(space::SM).children(self.actions)));
        let column = |this: Div| this.v_flex().w_full().when_some(self.max_width, |this, max| this.max_w(max));
        if self.fill {
            div()
                .size_full()
                .v_flex()
                .child(column(div()).px(space::XL).pt(space::XL).pb(space::LG).child(header))
                .child(div().flex_1().min_h_0().v_flex().children(self.children))
                .into_any_element()
        } else {
            div()
                .id("orba-page")
                .size_full()
                .overflow_y_scroll()
                .child(column(div()).p(space::XL).gap(space::XL).child(header).children(self.children))
                .into_any_element()
        }
    }
}

/// A titled group of related things on a page.
#[derive(IntoElement)]
pub struct Section {
    title: SharedString,
    description: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl Section {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), description: None, children: Vec::new() }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
}

impl ParentElement for Section {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Section {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .v_flex()
            .gap(space::MD)
            .child(
                div()
                    .v_flex()
                    .gap(px(2.))
                    .child(div().text_sm().font_semibold().child(self.title))
                    .when_some(self.description, |this, description| this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(description))),
            )
            .children(self.children)
    }
}
