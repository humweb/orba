//! The measurements every Orba app shares, so screens line up with each
//! other and with Orba's own. See the design guide for when to use which.

use gpui_kit::{Pixels, Rems, px};

/// Gaps and padding, in rems, so they grow with the interface size: at
/// GPUI Kit's own size 4, 8, 12, 16, 24 and 32 pixels. Use these instead
/// of numbers.
pub mod space {
    use super::*;

    /// Between an icon and its label; inside a compact control.
    pub const XS: Rems = Rems(0.25);
    /// Between controls in a row; between a label and its field.
    pub const SM: Rems = Rems(0.5);
    /// Between fields in a form.
    pub const MD: Rems = Rems(0.75);
    /// Padding inside a panel or card.
    pub const LG: Rems = Rems(1.0);
    /// Padding around a page; between sections.
    pub const XL: Rems = Rems(1.5);
    /// Between the major parts of a page.
    pub const XXL: Rems = Rems(2.0);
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

/// Heights of bars, in rems, so they grow with the interface size. Rows
/// of lists follow the user's density instead; see
/// [`density`](crate::density).
pub mod height {
    use super::*;

    /// A toolbar or a tab strip inside a page.
    pub const BAR: Rems = Rems(2.25);
    /// A status line at the foot of a page.
    pub const STATUS: Rems = Rems(1.625);
}
