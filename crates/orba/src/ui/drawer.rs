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
    on_close: Option<std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    /// What the drawer shows, when a click beside it should close it.
    showing: Option<std::rc::Rc<dyn Fn(&App) -> SharedString + 'static>>,
}

impl Drawer {
    /// `split` keeps the drawer's height; make it once with
    /// `Split::new("page.drawer", cx)`.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, split: &Split) -> Self {
        Self { id: id.into(), title: title.into(), state: split.state().clone(), height: split.size(1, px(220.)), beside: false, saved: split.saved(1), open: true, main: None, actions: Vec::new(), children: Vec::new(), on_close: None, showing: None }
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
        self.on_close = Some(std::rc::Rc::new(on_close));
        self
    }

    /// A click on the page beside the open drawer closes it (calls [`Self::on_close`]), unless the
    /// click changed what the drawer shows: a click on another row of a list opens that row in it.
    /// `showing` says what it shows (an id); it is read when the button goes down and again once
    /// the click has done what it does. A drag (selecting text) leaves it open, and so do clicks
    /// on menus and popups drawn over the page.
    pub fn close_on_click_outside(mut self, showing: impl Fn(&App) -> SharedString + 'static) -> Self {
        self.showing = Some(std::rc::Rc::new(showing));
        self
    }
}

/// How far the pointer may move between press and release for it to count as a click.
const CLICK_SLOP: f32 = 4.;

/// The page beside an open drawer, closing the drawer when clicked if asked to.
fn beside_page(id: &SharedString, main: Option<AnyElement>, showing: Option<std::rc::Rc<dyn Fn(&App) -> SharedString>>, on_close: Option<std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>, window: &mut Window, cx: &mut App) -> Div {
    let page = div().size_full().children(main);
    let (Some(showing), Some(on_close)) = (showing, on_close) else { return page };
    let press = window.use_keyed_state(SharedString::from(format!("{id}-outside-press")), cx, |_, _| None::<(Point<Pixels>, SharedString)>);
    let pressing = press.clone();
    let reading = showing.clone();
    // In the capture phase, so a control on the page that handles the click itself still counts;
    // a menu or popup drawn over the page hides it from these.
    page.capture_any_mouse_down(move |event, _, cx| {
        let shown = (event.button == MouseButton::Left).then(|| (event.position, reading(cx)));
        pressing.update(cx, |press, _| *press = shown);
    })
    .capture_any_mouse_up(move |event, window, cx| {
        let Some((at, shown)) = press.update(cx, |press, _| press.take()) else { return };
        let moved = (event.position.x - at.x).abs().max((event.position.y - at.y).abs());
        if event.button != MouseButton::Left || moved > px(CLICK_SLOP) {
            return;
        }
        let (showing, on_close) = (showing.clone(), on_close.clone());
        // Once the click and all it set off are done (a task runs after them): it may have opened
        // something else in the drawer.
        window
            .spawn(cx, async move |cx| {
                let _ = cx.update(|window, cx| {
                    if showing(cx) == shown {
                        on_close(&ClickEvent::default(), window, cx);
                    }
                });
            })
            .detach();
    })
}

impl ParentElement for Drawer {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// How long a drawer takes to slide open or closed.
pub const SLIDE: std::time::Duration = std::time::Duration::from_millis(200);

impl RenderOnce for Drawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::motion::{Presence, PresencePhase, Transition};
        // It slides open and closed (at once when the system asks for less motion).
        let presence = Presence::new(SharedString::from(format!("{}-presence", self.id)), self.open).transition(Transition::new(SLIDE)).sample(window, cx);
        if !presence.should_render() {
            return div().size_full().children(self.main).into_any_element();
        }
        let sliding = matches!(presence.phase, PresencePhase::Entering | PresencePhase::Exiting);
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
            .child(div().h_flex().items_center().gap(space::XS).children(self.actions).when_some(self.on_close.clone(), |this, on_close| {
                this.child(Button::new(SharedString::from(format!("{}-close", self.id))).ghost().xsmall().icon(Lucide::X).tooltip(t("orba.action.close")).on_click(move |event, window, cx| on_close(event, window, cx)))
            }));
        let drawer = div().size_full().v_flex().child(header).child(div().id(SharedString::from(format!("{}-body", self.id))).test_support().flex_1().min_h_0().overflow_y_scroll().children(self.children));
        if sliding {
            // While it moves, the page gives way to it a little more each frame; the divider comes
            // back once it has stopped. The drawer keeps its size and is uncovered as it comes in.
            let shown = self.height * presence.progress.clamp(0., 1.);
            let panel = div().flex_none().overflow_hidden().opacity(0.3 + 0.7 * presence.progress.clamp(0., 1.)).bg(theme.background);
            let panel = if self.beside { panel.h_full().w(shown).border_l_1().border_color(theme.border).child(div().h_full().w(self.height).child(drawer)) } else { panel.w_full().h(shown).border_t_1().border_color(theme.border).child(div().w_full().h(self.height).child(drawer)) };
            let main = div().flex_1().min_w_0().min_h_0().child(beside_page(&self.id, self.main, self.showing, self.on_close, window, cx));
            let row = div().size_full().flex();
            let row = if self.beside { row.flex_row() } else { row.flex_col() };
            return row.child(main).child(panel).into_any_element();
        }
        let main = beside_page(&self.id, self.main, self.showing, self.on_close, window, cx);
        let split = if self.beside { h_resizable(self.id.clone()) } else { v_resizable(self.id.clone()) };
        split.with_state(&self.state).child(resizable_panel().child(main)).child(resizable_panel().size(self.height).child(drawer)).into_any_element()
    }
}
