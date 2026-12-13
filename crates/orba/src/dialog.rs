//! Asking before doing something that cannot be undone, and asking for
//! one value ([`Prompt`]).
//!
//! An action that destroys the user's work (deleting a record, discarding
//! edits, overwriting a file) asks first, in a dialog whose title names
//! the thing and whose button names the action. Anything that can be
//! undone should offer undo instead of asking.
//!
//! ```no_run
//! # use orba::kit::*;
//! # fn delete(window: &mut Window, cx: &mut App) {
//! orba::dialog::confirm_delete("Quarterly report", window, cx, |_window, _cx| {
//!     // Delete it.
//! });
//! # }
//! ```

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::rc::Rc;

use crate::locale::t;

/// A question with two answers: go ahead, or cancel.
pub struct Confirm {
    title: SharedString,
    body: Option<SharedString>,
    confirm: SharedString,
    cancel: SharedString,
    destructive: bool,
}

impl Confirm {
    /// `title` asks the question and names the thing: "Delete Quarterly
    /// report?", not "Are you sure?".
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), body: None, confirm: t("orba.action.ok"), cancel: t("orba.action.cancel"), destructive: false }
    }

    /// What will happen, in a sentence: what is lost and whether it can
    /// be got back.
    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The word on the button that goes ahead: the action's own verb,
    /// such as "Delete", never "Yes".
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// Marks the action as one that destroys something: its button is
    /// drawn in the danger colour.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Shows the dialog. `on_confirm` runs if the user goes ahead; nothing
    /// happens if they cancel, press Escape or click away.
    pub fn show(self, window: &mut Window, cx: &mut App, on_confirm: impl Fn(&mut Window, &mut App) + 'static) {
        let Self { title, body, confirm, cancel, destructive } = self;
        let on_confirm = Rc::new(on_confirm);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let on_confirm = on_confirm.clone();
            let mut dialog = dialog.confirm().title(title.clone()).ok_text(confirm.clone()).cancel_text(cancel.clone()).on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            });
            if let Some(body) = &body {
                dialog = dialog.description(body.clone());
            }
            if destructive { dialog.ok_variant(ButtonVariant::Danger) } else { dialog }
        });
    }
}

/// Asks before deleting the thing called `name`.
pub fn confirm_delete(name: impl std::fmt::Display, window: &mut Window, cx: &mut App, on_confirm: impl Fn(&mut Window, &mut App) + 'static) {
    Confirm::new(crate::t!("orba.confirm.delete_title", name = name))
        .body(t("orba.confirm.delete_body"))
        .confirm_label(t("orba.action.delete"))
        .destructive()
        .show(window, cx, on_confirm);
}

/// Asks before throwing away edits that were not saved.
pub fn confirm_discard(window: &mut Window, cx: &mut App, on_confirm: impl Fn(&mut Window, &mut App) + 'static) {
    Confirm::new(t("orba.confirm.discard_title"))
        .body(t("orba.confirm.discard_body"))
        .confirm_label(t("orba.confirm.discard"))
        .cancel_label(t("orba.confirm.keep_editing"))
        .destructive()
        .show(window, cx, on_confirm);
}

/// Checks what was typed into a [`Prompt`]: `None` lets it through, an
/// error message keeps the dialog open and shows the message.
type Check = Rc<dyn Fn(&str) -> Option<SharedString>>;

/// Asks for one value in a small dialog: a replica count, a name for a
/// copy. Enter or the confirm button submits it; Escape or Cancel drops it.
///
/// ```no_run
/// # use orba::kit::*;
/// # fn scale(window: &mut Window, cx: &mut App) {
/// orba::dialog::Prompt::new("Scale web")
///     .body("How many replicas?")
///     .value("2")
///     .confirm_label("Scale")
///     .check(|text| text.trim().parse::<u32>().is_err().then(|| "A whole number, 0 or more".into()))
///     .show(window, cx, |replicas, _window, _cx| {
///         // Scale to `replicas`.
///         let _ = replicas;
///     });
/// # }
/// ```
pub struct Prompt {
    title: SharedString,
    body: Option<SharedString>,
    value: SharedString,
    placeholder: Option<SharedString>,
    confirm: SharedString,
    cancel: SharedString,
    check: Option<Check>,
}

impl Prompt {
    /// `title` says what the value is for: "Scale web", "Rename report".
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), body: None, value: SharedString::default(), placeholder: None, confirm: t("orba.action.ok"), cancel: t("orba.action.cancel"), check: None }
    }

    /// A sentence above the text box saying what to type.
    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// What the text box starts with, all of it selected.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// The word on the button that submits: the action's verb, "Scale".
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// Refuses some values: `check` returns why, and the dialog stays
    /// open with the reason under the text box.
    pub fn check(mut self, check: impl Fn(&str) -> Option<SharedString> + 'static) -> Self {
        self.check = Some(Rc::new(check));
        self
    }

    /// Shows the dialog. `on_submit` is given the text (as typed, not
    /// trimmed) once it passes the check; nothing happens on cancel.
    pub fn show(self, window: &mut Window, cx: &mut App, on_submit: impl Fn(String, &mut Window, &mut App) + 'static) {
        let Self { title, body, value, placeholder, confirm, cancel, check } = self;
        let on_submit: Rc<dyn Fn(String, &mut Window, &mut App)> = Rc::new(on_submit);
        let field = cx.new(|cx| PromptField::new(value, placeholder, check, on_submit, window, cx));
        let focus = std::cell::Cell::new(true);
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if focus.replace(false) {
                field.read(cx).input.read(cx).focus_handle(cx).focus(window, cx);
            }
            let submit = field.clone();
            let mut dialog = dialog.confirm().title(title.clone()).ok_text(confirm.clone()).cancel_text(cancel.clone()).on_ok(move |_, window, cx| submit.update(cx, |field, cx| field.submit(window, cx)));
            if let Some(body) = &body {
                dialog = dialog.description(body.clone());
            }
            let field = field.clone();
            dialog.content(move |content, _, _| content.child(field.clone()))
        });
    }
}

/// The text box of a [`Prompt`], with the reason its value was refused.
struct PromptField {
    input: Entity<InputState>,
    error: Option<SharedString>,
    check: Option<Check>,
    on_submit: Rc<dyn Fn(String, &mut Window, &mut App)>,
    /// Set once the value is handed on: Enter reaches both the text box
    /// and the dialog, and the value goes only once.
    submitted: bool,
    _subscription: Subscription,
}

impl PromptField {
    fn new(
        value: SharedString,
        placeholder: Option<SharedString>,
        check: Option<Check>,
        on_submit: Rc<dyn Fn(String, &mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            if let Some(placeholder) = placeholder {
                input = input.placeholder(placeholder);
            }
            input.set_value(value, window, cx);
            input.select_all(window, cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            // Enter submits, and closes the dialog if the value passes.
            InputEvent::PressEnter { .. } => {
                if this.submit(window, cx) {
                    window.close_dialog(cx);
                }
            }
            InputEvent::Change if this.error.is_some() => {
                this.error = None;
                cx.notify();
            }
            _ => {}
        });
        Self { input, error: None, check, on_submit, submitted: false, _subscription: subscription }
    }

    /// Hands the value on if it passes the check; says whether it did.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.submitted {
            return true;
        }
        let text = self.input.read(cx).value().to_string();
        if let Some(error) = self.check.as_ref().and_then(|check| check(&text)) {
            self.error = Some(error);
            cx.notify();
            return false;
        }
        self.submitted = true;
        (self.on_submit)(text, window, cx);
        true
    }
}

impl Render for PromptField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("orba-prompt")
            .test_support()
            .v_flex()
            .gap_1()
            .w_full()
            .child(Input::new(&self.input))
            .children(self.error.clone().map(|error| div().id("orba-prompt-error").test_support().text_sm().text_color(cx.theme().danger).child(error)))
    }
}

/// What submitting a [`Form`] came to.
pub enum Submit {
    /// It is done: the dialog closes.
    Done,
    /// It cannot be done as it stands: the dialog stays open and says why.
    Invalid(SharedString),
    /// It is under way: the dialog waits, then closes if it worked or says
    /// why it did not. Make it with `cx.spawn(async move |cx| { .. })`.
    Later(Task<Result<(), SharedString>>),
}

/// A dialog holding a form the app makes (a view of text boxes, choices,
/// key/value rows), with a button to submit it and one to cancel.
///
/// ```no_run
/// # use orba::kit::*;
/// # struct NewNote { title: Entity<orba::ui::input::InputState> }
/// # impl Render for NewNote { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }
/// # fn ask(form: Entity<NewNote>, window: &mut Window, cx: &mut App) {
/// use orba::dialog::{Form, Submit};
///
/// Form::new("New note").confirm_label("Create").show(form, window, cx, |form, _window, cx| {
///     let title = form.read(cx).title.read(cx).value();
///     if title.is_empty() {
///         return Submit::Invalid("A note needs a title".into());
///     }
///     // Save it here, or return `Submit::Later(task)` for work that takes a while.
///     Submit::Done
/// });
/// # }
/// ```
pub struct Form {
    title: SharedString,
    confirm: SharedString,
    cancel: SharedString,
    width: Pixels,
}

impl Form {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), confirm: t("orba.action.ok"), cancel: t("orba.action.cancel"), width: px(520.) }
    }

    /// The word on the button that submits: the action's verb, "Create".
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// How wide the dialog is (520 by default).
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Shows the form. `on_submit` runs when the user submits it and says
    /// whether the dialog may close; nothing happens if they cancel.
    pub fn show<V: Render>(self, form: Entity<V>, window: &mut Window, cx: &mut App, on_submit: impl Fn(&Entity<V>, &mut Window, &mut App) -> Submit + 'static) {
        let Self { title, confirm, cancel, width } = self;
        let typed = form.clone();
        let frame = cx.new(|_| FormFrame { form: form.into(), error: None, busy: false });
        let on_submit = Rc::new(on_submit);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (frame_for_ok, typed, on_submit) = (frame.clone(), typed.clone(), on_submit.clone());
            let shown = frame.clone();
            dialog
                .confirm()
                .title(title.clone())
                .width(width)
                .ok_text(confirm.clone())
                .cancel_text(cancel.clone())
                .on_ok(move |_, window, cx| FormFrame::submit(&frame_for_ok, &typed, on_submit.as_ref(), window, cx))
                .content(move |content, _, _| content.child(shown.clone()))
        });
    }
}

/// A [`Form`]'s view inside its dialog, with the reason it was refused.
struct FormFrame {
    form: AnyView,
    error: Option<SharedString>,
    busy: bool,
}

impl FormFrame {
    /// Submits the form; says whether the dialog may close now.
    fn submit<V: 'static>(frame: &Entity<FormFrame>, form: &Entity<V>, on_submit: &dyn Fn(&Entity<V>, &mut Window, &mut App) -> Submit, window: &mut Window, cx: &mut App) -> bool {
        if frame.read(cx).busy {
            return false;
        }
        match on_submit(form, window, cx) {
            Submit::Done => true,
            Submit::Invalid(reason) => {
                frame.update(cx, |frame, cx| {
                    frame.error = Some(reason);
                    cx.notify();
                });
                false
            }
            Submit::Later(task) => {
                frame.update(cx, |frame, cx| {
                    frame.busy = true;
                    frame.error = None;
                    cx.notify();
                });
                let frame = frame.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        let result = task.await;
                        let _ = cx.update(|window, cx| {
                            let still_open = frame.update(cx, |frame, cx| {
                                frame.busy = false;
                                if let Err(reason) = &result {
                                    frame.error = Some(reason.clone());
                                }
                                cx.notify();
                            });
                            if still_open.is_ok() && result.is_ok() {
                                window.close_dialog(cx);
                            }
                        });
                    })
                    .detach();
                false
            }
        }
    }
}

impl Render for FormFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("orba-form")
            .test_support()
            .v_flex()
            .gap_2()
            .w_full()
            .child(self.form.clone())
            .children(self.error.clone().map(|error| div().id("orba-form-error").test_support().text_sm().text_color(cx.theme().danger).child(error)))
    }
}
