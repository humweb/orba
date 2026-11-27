//! A small sample of `forge::ui`: the added shadcn components next to kit ones.

use forge::kit::*;
use forge::ui::badge::Badge;
use forge::ui::button::{Button, ButtonVariants as _};
use forge::ui::input::{Input, InputState};
use forge::ui::progress::Progress;
use forge::ui::switch::Switch;
use forge::ui::typography::{h2, lead, muted};
use forge::ui::{
    ActiveTheme as _, AspectRatio, Card, CardContent, CardDescription, CardFooter, CardHeader,
    CardTitle, StyledExt as _,
};

struct Gallery {
    name: Entity<InputState>,
    notify: bool,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Project name")),
            notify: true,
        }
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = Card::new()
            .w(px(380.))
            .child(
                CardHeader::new()
                    .child(CardTitle::new().child("Create project"))
                    .child(CardDescription::new().child("Deploy a new agent in one step.")),
            )
            .child(
                CardContent::new().v_flex().gap_3().child(Input::new(&self.name)).child(
                    Switch::new("notify")
                        .label("Notify me when runs finish")
                        .checked(self.notify)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.notify = *checked;
                            cx.notify();
                        })),
                ),
            )
            .child(
                CardFooter::new()
                    .justify_end()
                    .child(Button::new("cancel").label("Cancel"))
                    .child(Button::new("create").primary().label("Create")),
            );

        let media = Card::new()
            .w(px(380.))
            .child(
                CardHeader::new()
                    .child(CardTitle::new().child("Usage"))
                    .child(CardDescription::new().child("Tokens used this month.")),
            )
            .child(
                CardContent::new()
                    .v_flex()
                    .gap_3()
                    .child(
                        AspectRatio::new(16. / 9.)
                            .rounded(cx.theme().radius)
                            .bg(cx.theme().muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(muted("16 : 9", cx)),
                    )
                    .child(Progress::new("usage").value(62.))
                    .child(div().h_flex().gap_2().child(Badge::new().count(3).child(muted("alerts", cx)))),
            );

        div()
            .v_flex()
            .size_full()
            .gap_6()
            .p_8()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().v_flex().gap_1().child(h2("Forge UI")).child(lead("shadcn-style components for GPUI.", cx)))
            .child(div().h_flex().items_start().gap_6().child(form).child(media))
    }
}

fn main() {
    forge::Forge::new("Forge Gallery").run(Gallery::new);
}
