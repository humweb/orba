//! Read-only text the user can select with the mouse and copy, across a whole view.
//!
//! GPUI Kit's window-wide text selection draws the selection and copies it when Cmd-C (Ctrl-C)
//! reaches the window. Two things get in the way, and this module handles both:
//!
//! - Text is copied in the order its pieces are numbered. [`ReadingOrder`] numbers them as a
//!   view draws them, so a selection over labels, values and lines copies top to bottom.
//! - Cmd-C goes to what has the focus, and with nothing focused it reaches no one. A press focuses
//!   the nearest element under it that tracks a focus handle (`track_focus`), so selectable text
//!   needs one above it. [`crate::shell::AppShell`] tracks one for its whole window; in a window
//!   of your own, give the content a focus handle. A list that answers Cmd-C itself should leave it
//!   to the window while there is a selection ([`TextSelection::has_selection`](gpui_kit::base::TextSelection::has_selection)), as
//!   [`crate::grid::DataGrid`] does.
//!
//! ```
//! use orba::kit::*;
//! use orba::ui::ReadingOrder;
//!
//! struct Details {
//!     order: ReadingOrder,
//! }
//!
//! impl Render for Details {
//!     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
//!         self.order.restart();
//!         div().child(self.order.text("web-1")).child(self.order.text("Running"))
//!     }
//! }
//! ```

use std::cell::Cell;

use gpui_kit::base::SelectableText;
use gpui_kit::*;

/// Numbers the pieces of selectable text a view draws, in the order it draws them.
///
/// Call [`Self::restart`] at the start of each render, then [`Self::text`] for each piece.
pub struct ReadingOrder {
    name: SharedString,
    next: Cell<u64>,
}

impl ReadingOrder {
    /// `name` keeps the pieces' element ids apart from another view's in the same window.
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), next: Cell::new(0) }
    }

    /// Starts numbering again, at the top of the view.
    pub fn restart(&self) {
        self.next.set(0);
    }

    /// A piece of text that can be selected and copied with the others, after those drawn so far.
    pub fn text(&self, text: impl Into<SharedString>) -> SelectableText {
        let n = self.next.get() + 1;
        self.next.set(n);
        SelectableText::new((self.name.clone(), n as usize), text).document_order(n)
    }

    /// How many pieces have been drawn since [`Self::restart`].
    pub fn len(&self) -> u64 {
        self.next.get()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
