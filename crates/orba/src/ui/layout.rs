//! The measurements every Orba app shares, so screens line up with each
//! other and with Orba's own. See the design guide for when to use which.

use gpui_kit::{Pixels, px};

/// Gaps and padding, on a 4-pixel grid. Use these instead of numbers.
pub mod space {
    use super::*;

    /// Between an icon and its label; inside a compact control.
    pub const XS: Pixels = px(4.);
    /// Between controls in a row; between a label and its field.
    pub const SM: Pixels = px(8.);
    /// Between fields in a form.
    pub const MD: Pixels = px(12.);
    /// Padding inside a panel or card.
    pub const LG: Pixels = px(16.);
    /// Padding around a page; between sections.
    pub const XL: Pixels = px(24.);
    /// Between the major parts of a page.
    pub const XXL: Pixels = px(32.);
}

/// Widths that keep text and forms readable on a wide window.
pub mod width {
    use super::*;

    /// A form: one column of fields.
    pub const FORM: Pixels = px(560.);
    /// A page of text or settings.
    pub const READING: Pixels = px(760.);
    /// A side panel beside the main content, such as a list of records.
    pub const SIDE_PANEL: Pixels = px(260.);
    /// The label column of a form with labels at the side.
    pub const LABEL: Pixels = px(140.);
}

/// Heights of bars. Rows of lists follow the user's density instead; see
/// [`density`](crate::density).
pub mod height {
    use super::*;

    /// A toolbar or a tab strip inside a page.
    pub const BAR: Pixels = px(36.);
    /// A status line at the foot of a page.
    pub const STATUS: Pixels = px(26.);
}
