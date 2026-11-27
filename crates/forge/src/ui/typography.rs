//! Text styles matching shadcn's typography scale.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

pub fn h1(text: impl Into<SharedString>) -> Div {
    div().text_3xl().font_weight(FontWeight::EXTRA_BOLD).line_height(relative(1.2)).child(text.into())
}

pub fn h2(text: impl Into<SharedString>) -> Div {
    div().text_2xl().font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25)).child(text.into())
}

pub fn h3(text: impl Into<SharedString>) -> Div {
    div().text_xl().font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).child(text.into())
}

pub fn h4(text: impl Into<SharedString>) -> Div {
    div().text_lg().font_weight(FontWeight::SEMIBOLD).line_height(relative(1.35)).child(text.into())
}

/// Body paragraph.
pub fn p(text: impl Into<SharedString>) -> Div {
    div().line_height(relative(1.6)).child(text.into())
}

/// Larger introductory paragraph in the muted colour.
pub fn lead(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_lg().text_color(cx.theme().muted_foreground).line_height(relative(1.5)).child(text.into())
}

/// Small secondary text.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}
