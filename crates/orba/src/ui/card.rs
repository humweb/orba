use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Declares a container part: a styled `div` that accepts children and style overrides.
macro_rules! part {
    ($(#[$doc:meta])* $name:ident, |$this:ident, $cx:ident| $base:expr) => {
        $(#[$doc])*
        #[derive(IntoElement, Default)]
        pub struct $name {
            style: StyleRefinement,
            children: Vec<AnyElement>,
        }

        impl $name {
            pub fn new() -> Self {
                Self::default()
            }
        }

        impl ParentElement for $name {
            fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
                self.children.extend(elements);
            }
        }

        impl Styled for $name {
            fn style(&mut self) -> &mut StyleRefinement {
                &mut self.style
            }
        }

        impl RenderOnce for $name {
            fn render(self, _: &mut Window, $cx: &mut App) -> impl IntoElement {
                let $this = div();
                let mut element = $base;
                element.style().refine(&self.style);
                element.children(self.children)
            }
        }
    };
}

part!(
    /// A bordered surface that groups related content.
    Card,
    |this, cx| this
        .v_flex()
        .gap_4()
        .py_5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
        .when(cx.theme().shadow, |this| this.shadow_xs())
);

part!(
    /// Title and description at the top of a [`Card`].
    CardHeader,
    |this, _cx| this.v_flex().gap_1().px_5()
);

part!(
    /// The heading of a [`Card`].
    CardTitle,
    |this, _cx| this.font_semibold().line_height(relative(1.2))
);

part!(
    /// Supporting text under a [`CardTitle`].
    CardDescription,
    |this, cx| this.text_sm().text_color(cx.theme().muted_foreground)
);

part!(
    /// The body of a [`Card`].
    CardContent,
    |this, _cx| this.px_5()
);

part!(
    /// A row of actions at the bottom of a [`Card`].
    CardFooter,
    |this, _cx| this.h_flex().gap_2().px_5()
);
