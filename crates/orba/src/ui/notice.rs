use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::space;
use super::state::Tone;
use crate::icons::Lucide;

/// A message about the view that stays until it is put right: not
/// connected, out of date, could not load. It can carry the buttons that
/// put it right.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::button::Button;
/// use orba::ui::Notice;
///
/// fn not_connected() -> impl IntoElement {
///     Notice::error("offline", "Check the address in Settings, then try again.")
///         .title("Could not reach the server")
///         .action(Button::new("retry").label("Try again"))
/// }
/// ```
///
/// A test finds it by its id, and reads the message as its label:
/// `window.find("offline").label()`.
#[derive(IntoElement)]
#[non_exhaustive]
pub struct Notice {
    id: ElementId,
    tone: Tone,
    title: Option<SharedString>,
    message: SharedString,
    actions: Vec<AnyElement>,
    on_dismiss: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    banner: bool,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

/// Children go under the message: a list of what was skipped, say.
impl ParentElement for Notice {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for Notice {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Notice {
    pub fn new(id: impl Into<ElementId>, tone: Tone, message: impl Into<SharedString>) -> Self {
        Self { id: id.into(), tone, title: None, message: message.into(), actions: Vec::new(), on_dismiss: None, banner: false, style: StyleRefinement::default(), children: Vec::new() }
    }

    /// Something worth knowing.
    pub fn info(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self::new(id, Tone::Info, message)
    }

    /// It worked.
    pub fn success(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self::new(id, Tone::Success, message)
    }

    /// It works, but needs attention.
    pub fn warning(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self::new(id, Tone::Warning, message)
    }

    /// It failed. The message says what to do about it.
    pub fn error(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self::new(id, Tone::Danger, message)
    }

    /// What happened, in a few words, above the message.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// A button that puts it right, at the end of the notice.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Lets the user close the notice. The view decides what closing
    /// means, usually clearing the error it was showing. The close
    /// button's id is the notice's with `-dismiss` after it.
    pub fn on_dismiss(mut self, on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(on_dismiss));
        self
    }

    /// Draws it edge to edge with no rounded corners, for the top of a
    /// view or under a toolbar.
    pub fn banner(mut self) -> Self {
        self.banner = true;
        self
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.tone.color(cx);
        let icon = match self.tone {
            Tone::Danger => Lucide::CircleX,
            Tone::Warning => Lucide::TriangleAlert,
            Tone::Success => Lucide::CircleCheck,
            Tone::Info | Tone::Neutral => Lucide::Info,
        };
        let spoken: SharedString = match &self.title {
            Some(title) => format!("{title}. {}", self.message).into(),
            None => self.message.clone(),
        };
        // Each notice's close button has its own id, so a test can close
        // one of two on screen.
        let dismiss: SharedString = match &self.id {
            ElementId::Name(name) => format!("{name}-dismiss").into(),
            _ => "orba-notice-dismiss".into(),
        };
        let mut notice = div()
            .id(self.id)
            .test_support()
            .role(Role::Alert)
            .aria_label(spoken)
            .h_flex()
            .items_start()
            .gap(space::SM)
            .px(space::MD)
            .py(space::SM)
            .bg(self.tone.tint(cx))
            .text_sm()
            .map(|this| if self.banner { this.border_b_1() } else { this.rounded(cx.theme().radius).border_1() })
            .border_color(color.opacity(0.3))
            .child(div().flex_none().pt_0p5().child(Icon::new(icon).small().text_color(color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_0p5()
                    .when_some(self.title, |this, title| this.child(div().font_semibold().child(title)))
                    .child(div().child(self.message))
                    .children(self.children),
            )
            .when(!self.actions.is_empty(), |this| this.child(div().flex_none().h_flex().items_center().gap(space::SM).children(self.actions)))
            .when_some(self.on_dismiss, |this, on_dismiss| {
                this.child(Button::new(dismiss).ghost().xsmall().icon(Lucide::X).tooltip(crate::locale::t("orba.action.close")).on_click(on_dismiss))
            });
        notice.style().refine(&self.style);
        notice
    }
}
