//! The smallest Forge app: one window, one view with a little state.

use forge::Forge;
use forge::kit::*;
use forge::ui::button::{Button, ButtonVariants as _};
use forge::ui::{ActiveTheme as _, StyledExt as _};

const APP_NAME: &str = "Template App";

/// A view holds its own state and redraws when told it has changed.
struct Home {
    clicks: usize,
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().text_2xl().font_semibold().child(APP_NAME))
            .child(div().text_color(cx.theme().muted_foreground).child(format!("Clicked {} times", self.clicks)))
            .child(Button::new("click").primary().label("Click me").on_click(cx.listener(|this, _, _, cx| {
                this.clicks += 1;
                cx.notify();
            })))
    }
}

fn main() {
    Forge::new(APP_NAME).run(|_, _| Home { clicks: 0 });
}
