use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

use super::layout::{height, space};
use crate::icons::Lucide;
use crate::locale::t;
use crate::memory::Split;

/// A panel that opens at the foot of a page under its main content, with
/// a divider the user can drag: a console, a log, the details of what is
/// selected. Its height is remembered through the [`Split`] it is given.
/// With [`Drawer::beside`] it opens to the right of the page instead, and
/// its width is what is remembered: the details of a row chosen in a list.
///
/// ```
/// use orba::kit::*;
/// use orba::memory::Split;
/// use orba::ui::Drawer;
///
/// struct Workbench {
///     split: Split,
///     console_open: bool,
/// }
///
/// impl Render for Workbench {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         Drawer::new("console", "Console", &self.split)
///             .open(self.console_open)
///             .on_close(cx.listener(|this, _, _, cx| {
///                 this.console_open = false;
///                 cx.notify();
///             }))
///             .main(div().child("The page"))
///             .child("What the console says")
///     }
/// }
/// ```
///
/// The close button's id is the drawer's with `-close` after it.
#[derive(IntoElement)]
pub struct Drawer {
    id: SharedString,
    title: SharedString,
    state: Entity<gpui_kit::component::resizable::ResizableState>,
    height: Pixels,
    /// Whether it opens to the right of the page rather than under it.
    beside: bool,
    /// The size the user last dragged it to, if they ever did.
    saved: Option<Pixels>,
    open: bool,
    main: Option<AnyElement>,
    actions: Vec<AnyElement>,
    children: Vec<AnyElement>,
    on_close: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Drawer {
    /// `split` keeps the drawer's height; make it once with
    /// `Split::new("page.drawer", cx)`.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, split: &Split) -> Self {
        Self { id: id.into(), title: title.into(), state: split.state().clone(), height: split.size(1, px(220.)), beside: false, saved: split.saved(1), open: true, main: None, actions: Vec::new(), children: Vec::new(), on_close: None }
    }

    /// Whether the drawer is showing. Closed, only the main content is drawn.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// How tall the drawer opens until the user drags it (then as tall as
    /// they left it); 220 pixels unless set.
    pub fn height(mut self, height: Pixels) -> Self {
        if !self.beside {
            self.height = self.saved.unwrap_or(height);
        }
        self
    }

    /// Opens the drawer to the right of the page, `width` wide until the
    /// user drags it (then as wide as they left it).
    pub fn beside(mut self, width: Pixels) -> Self {
        self.beside = true;
        self.height = self.saved.unwrap_or(width);
        self
    }

    /// What the drawer sits under (or beside).
    pub fn main(mut self, main: impl IntoElement) -> Self {
        self.main = Some(main.into_any_element());
        self
    }

    /// A button in the drawer's title bar, before its close button.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Adds a close button that calls this.
    pub fn on_close(mut self, on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Box::new(on_close));
        self
    }
}

impl ParentElement for Drawer {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Drawer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let main = div().size_full().children(self.main);
        if !self.open {
            return main.into_any_element();
        }
        let theme = cx.theme();
        let header = div()
            .flex_none()
            .h(height::BAR)
            .h_flex()
            .items_center()
            .justify_between()
            .px(space::MD)
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_sm().font_semibold().child(self.title))
            .child(div().h_flex().items_center().gap(space::XS).children(self.actions).when_some(self.on_close, |this, on_close| {
                this.child(Button::new(SharedString::from(format!("{}-close", self.id))).ghost().xsmall().icon(Lucide::X).tooltip(t("orba.action.close")).on_click(on_close))
            }));
        let drawer = div().size_full().v_flex().child(header).child(div().id(SharedString::from(format!("{}-body", self.id))).test_support().flex_1().min_h_0().overflow_y_scroll().children(self.children));
        let split = if self.beside { h_resizable(self.id.clone()) } else { v_resizable(self.id.clone()) };
        split.with_state(&self.state).child(resizable_panel().child(main)).child(resizable_panel().size(self.height).child(drawer)).into_any_element()
    }
}
