//! What a view shows when it has nothing, is waiting, or has failed, and
//! the small marks that say what state a thing is in.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::space;

/// What a list or page shows when there is nothing in it yet: an icon,
/// what is missing, what to do about it, and a button that does it.
///
/// ```
/// use orba::icons::Lucide;
/// use orba::kit::*;
/// use orba::ui::button::{Button, ButtonVariants as _};
/// use orba::ui::EmptyState;
///
/// fn nothing_yet() -> impl IntoElement {
///     EmptyState::new(Lucide::Inbox, "No notes yet")
///         .description("Notes you write are kept on this computer.")
///         .action(Button::new("new-note").primary().label("New note"))
/// }
/// ```
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Icon,
    title: SharedString,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: impl Into<Icon>, title: impl Into<SharedString>) -> Self {
        Self { icon: icon.into(), title: title.into(), description: None, actions: Vec::new() }
    }

    /// Why it is empty, or what will appear here.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The way out: usually one primary button.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut header = EmptyHeader::new().media(EmptyMedia::new().with_variant(EmptyMediaVariant::Icon).child(self.icon)).title(EmptyTitle::new().child(self.title));
        if let Some(description) = self.description {
            header = header.description(EmptyDescription::new().child(description));
        }
        let empty = Empty::new().size_full().header(header);
        if self.actions.is_empty() { empty } else { empty.content(EmptyContent::new().child(div().h_flex().gap(space::SM).children(self.actions))) }
    }
}

/// What a view shows while it waits: a spinner, what it is waiting for,
/// and a way to stop if the wait can be long.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::Loading;
///
/// fn waiting() -> impl IntoElement {
///     Loading::new("Connecting to the server…").on_cancel(|_, _, _| {})
/// }
/// ```
#[derive(IntoElement)]
pub struct Loading {
    label: SharedString,
    on_cancel: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Loading {
    /// Says what is being waited for, such as "Connecting…".
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), on_cancel: None }
    }

    /// Adds a Cancel button. Give one whenever the wait can pass a few
    /// seconds, and make it really stop the work.
    pub fn on_cancel(mut self, on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Box::new(on_cancel));
        self
    }
}

impl Default for Loading {
    fn default() -> Self {
        Self::new(crate::locale::t("orba.state.loading"))
    }
}

impl RenderOnce for Loading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .size_full()
            .v_flex()
            .items_center()
            .justify_center()
            .gap(space::MD)
            .child(div().h_flex().items_center().gap(space::SM).text_sm().text_color(cx.theme().muted_foreground).child(Spinner::new().small()).child(self.label))
            .when_some(self.on_cancel, |this, on_cancel| this.child(Button::new("orba-loading-cancel").ghost().small().label(crate::locale::t("orba.action.cancel")).on_click(on_cancel)))
    }
}

/// What a state means, apart from its colour: use it to pick the colour,
/// so that "failed" is the same red everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing to remark on.
    Neutral,
    /// Something the user may want to know.
    Info,
    /// It worked, or is healthy.
    Success,
    /// It works but needs attention.
    Warning,
    /// It failed, or will destroy something.
    Danger,
}

impl Tone {
    /// The theme's colour for this tone.
    pub fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Neutral => theme.muted_foreground,
            Tone::Info => theme.info,
            Tone::Success => theme.success,
            Tone::Warning => theme.warning,
            Tone::Danger => theme.danger,
        }
    }

    /// A faint fill of the tone, for the background of a box or pill
    /// whose text is in [`Self::color`].
    pub fn tint(self, cx: &App) -> Hsla {
        self.color(cx).opacity(0.12)
    }
}

/// A small round mark of a tone's colour, for "connected", "failing" and
/// the like. Always beside words: colour alone does not reach everyone.
pub fn dot(tone: Tone, cx: &App) -> Div {
    div().flex_none().size_2().rounded_full().bg(tone.color(cx))
}

/// A short status in a rounded label tinted with its tone: "Running",
/// "2/3 ready", "Failed". The words carry the meaning; the colour helps.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::{Tone, pill};
///
/// fn status(cx: &App) -> Div {
///     pill("Running", Tone::Success, cx)
/// }
/// ```
pub fn pill(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    div().flex_none().px_2().rounded_full().text_xs().bg(tone.tint(cx)).text_color(tone.color(cx)).child(text.into())
}

/// A small neutral label, as a row of labels shows `key=value` pairs or
/// tags: quieter than a [`pill`], with no state to tell.
pub fn chip(text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div().flex_none().px_1p5().rounded_sm().text_xs().bg(theme.muted).text_color(theme.foreground).border_1().border_color(theme.border).child(text.into())
}

/// One number with a caption, for a row of figures at the top of a page.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::{Stat, Tone};
///
/// fn figures() -> impl IntoElement {
///     div().flex().gap_4().child(Stat::new("Passed", "128").tone(Tone::Success)).child(Stat::new("Failed", "3").tone(Tone::Danger))
/// }
/// ```
#[derive(IntoElement)]
pub struct Stat {
    label: SharedString,
    value: SharedString,
    tone: Tone,
}

impl Stat {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self { label: label.into(), value: value.into(), tone: Tone::Neutral }
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

impl RenderOnce for Stat {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = if self.tone == Tone::Neutral { cx.theme().foreground } else { self.tone.color(cx) };
        div()
            .v_flex()
            .gap_0p5()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(self.label))
            .child(div().text_2xl().font_semibold().line_height(relative(1.1)).text_color(color).child(self.value))
    }
}

/// An error as one line of text for the user: the message and what
/// caused it.
pub fn error_text(error: &anyhow::Error) -> SharedString {
    format!("{error:#}").into()
}
