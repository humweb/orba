//! A secret shown read-only: hidden until asked for, and copyable either way.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::*;

use crate::icons::Lucide;
use crate::locale::t;

/// A value that must not end up in logs: `{:?}` prints `Hidden(••••)`. Read it with
/// [`Hidden::expose`] where it is meant to be seen or copied.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Hidden(Arc<str>);

impl Hidden {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }

    /// The value itself.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hidden(••••)")
    }
}

impl From<String> for Hidden {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for Hidden {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// A secret's value, read-only: dots (and, if given, how big it is) until revealed, then the value.
/// A button reveals and hides it, another copies it and says so. Whether it is revealed is the
/// view's to keep; [`Self::on_toggle`] says when the user asks.
///
/// The buttons' ids are the value's with `-reveal` and `-copy` after it.
#[derive(IntoElement)]
pub struct SecretValue {
    id: SharedString,
    name: SharedString,
    value: Hidden,
    size: Option<SharedString>,
    revealed: bool,
    shown: Option<Vec<AnyElement>>,
    on_toggle: Option<Box<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl SecretValue {
    /// `name` says what was copied (`password copied`).
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>, value: impl Into<Hidden>) -> Self {
        Self { id: id.into(), name: name.into(), value: value.into(), size: None, revealed: false, shown: None, on_toggle: None }
    }

    /// Shown beside the dots while hidden: `12 bytes`.
    pub fn size(mut self, size: impl Into<SharedString>) -> Self {
        self.size = Some(size.into());
        self
    }

    pub fn revealed(mut self, revealed: bool) -> Self {
        self.revealed = revealed;
        self
    }

    /// Draws the revealed value's lines as text that can be selected with the rest of the view.
    /// They are numbered when this is called, so call it where the secret comes in the view: after
    /// the text above it and before the text below.
    pub fn reading_order(mut self, order: &super::ReadingOrder) -> Self {
        if self.revealed {
            self.shown = Some(self.value.expose().lines().map(|line| order.text(line.to_owned()).into_any_element()).collect());
        }
        self
    }

    /// The user asked to reveal or hide it.
    pub fn on_toggle(mut self, on_toggle: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(on_toggle));
        self
    }
}

impl RenderOnce for SecretValue {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let text = if self.revealed {
            let lines = self.shown.unwrap_or_else(|| self.value.expose().lines().map(|line| line.to_owned().into_any_element()).collect());
            div().flex_1().min_w_0().font_family(mono).text_xs().whitespace_normal().children(lines.into_iter().map(|line| div().child(line)))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .gap_2()
                .child(div().font_family(mono).text_xs().child("••••••••"))
                .children(self.size.map(|size| div().text_xs().text_color(theme.muted_foreground).child(size)))
        };
        let reveal = Button::new(SharedString::from(format!("{}-reveal", self.id)))
            .ghost()
            .xsmall()
            .icon(if self.revealed { Lucide::EyeOff } else { Lucide::Eye })
            .tooltip(t(if self.revealed { "orba.secret.hide" } else { "orba.secret.reveal" }));
        let reveal = match self.on_toggle {
            Some(on_toggle) => reveal.on_click(move |_, window, cx| on_toggle(window, cx)),
            None => reveal,
        };
        let (value, copied) = (self.value.clone(), crate::t!("orba.secret.copied", name = self.name.to_string()));
        div().h_flex().items_start().gap_1().child(text).child(reveal).child(
            Button::new(SharedString::from(format!("{}-copy", self.id))).ghost().xsmall().icon(Lucide::Copy).tooltip(t("orba.secret.copy")).on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.expose().to_owned()));
                crate::notify::success(copied.clone(), window, cx);
            }),
        )
    }
}
