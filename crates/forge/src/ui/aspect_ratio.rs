use gpui_kit::*;

/// Keeps its content at a fixed width-to-height ratio, filling the available width.
#[derive(IntoElement)]
pub struct AspectRatio {
    ratio: f32,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl AspectRatio {
    /// `ratio` is width divided by height, e.g. `16.0 / 9.0`.
    pub fn new(ratio: f32) -> Self {
        Self { ratio, style: StyleRefinement::default(), children: Vec::new() }
    }
}

impl ParentElement for AspectRatio {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for AspectRatio {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for AspectRatio {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut element = div().w_full().overflow_hidden().aspect_ratio(self.ratio);
        element.style().refine(&self.style);
        element.children(self.children)
    }
}
