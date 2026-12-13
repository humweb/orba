//! A small sample of `orba::ui`: the added shadcn components next to kit ones.

use orba::kit::*;
use orba::ui::badge::Badge;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::input::{Input, InputState};
use orba::ui::progress::Progress;
use orba::ui::switch::Switch;
use orba::ui::typography::{h2, lead, muted};
use orba::ui::{
    ActiveTheme as _, AspectRatio, Card, CardContent, CardDescription, CardFooter, CardHeader,
    CardTitle, CodeView, DiffView, Problem, StyledExt as _,
};

struct Gallery {
    name: Entity<InputState>,
    notify: bool,
    code: Entity<CodeView>,
    diff: Entity<DiffView>,
}

const BEFORE: &str = "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\nspec:\n  replicas: 2\n  template:\n    spec:\n      containers:\n        - name: web\n          image: nginx:1.27\n";

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let after = BEFORE.replace("replicas: 2", "replicas: 3").replace("nginx:1.27", "nginx:1.29");
        let code = cx.new(|cx| {
            let mut code = CodeView::new("yaml", after.replace("replicas: 3", "replicas: three"), window, cx);
            code.set_problems(&[Problem::error(5, 12, "replicas must be a whole number")], cx);
            code
        });
        Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Project name")),
            notify: true,
            code,
            diff: cx.new(|cx| DiffView::new("deployment/web", BEFORE, &after, true, cx)),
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
            .child(div().v_flex().gap_1().child(h2("Orba UI")).child(lead("shadcn-style components for GPUI.", cx)))
            .child(div().h_flex().items_start().gap_6().child(form).child(media))
            .child(
                div()
                    .h_flex()
                    .gap_6()
                    .h(px(320.))
                    .child(Card::new().w(px(520.)).h_full().overflow_hidden().child(self.code.clone()))
                    .child(Card::new().w(px(620.)).h_full().overflow_hidden().child(self.diff.clone())),
            )
    }
}

fn main() {
    orba::Orba::new("Orba Gallery").run(Gallery::new);
}
