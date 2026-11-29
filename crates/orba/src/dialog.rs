//! Asking before doing something that cannot be undone.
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
use gpui_kit::{App, SharedString, Window};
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
