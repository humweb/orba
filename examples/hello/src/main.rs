use forge::kit::component::button::*;
use forge::kit::component::label::Label;
use forge::kit::component::*;
use forge::kit::*;

struct Hello;

impl Render for Hello {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .gap_2()
            .size_full()
            .items_center()
            .justify_center()
            .child(Label::new("Hello from Forge"))
            .child(
                Button::new("ok")
                    .primary()
                    .label("Let's go")
                    .on_click(|_, _, _| println!("clicked")),
            )
    }
}

fn main() {
    forge::run(|_, _| Hello);
}
