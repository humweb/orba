//! The measurements of Orba's own parts that a theme does not hold: how
//! wide the shell's sidebar is, how wide a tab may grow, the strips of
//! tool-window buttons. Colours, fonts and corner rounding are the
//! theme's (`Orba::themes`); text size, icon size and row height follow
//! the interface size ([`scale`](crate::scale)) and the density.
//!
//! An app sets its own with [`Orba::look`](crate::Orba::look), and a theme
//! can set any of them in its `"orba"` part ([`crate::theme::Extras`]):
//!
//! ```
//! use orba::kit::px;
//! use orba::look::Look;
//!
//! let look = Look::default().sidebar_width(px(240.)).tab_max_width(px(220.));
//! # let _ = look;
//! ```
//!
//! Every size here is at 100% and grows with the interface size; read
//! them with [`look`], which does that.

use gpui_kit::{App, Global, Pixels, px};

/// See the [module](self).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Look {
    /// The shell's sidebar of pages, open.
    pub sidebar_width: Pixels,
    /// The shell's sidebar, collapsed to icons.
    pub sidebar_collapsed: Pixels,
    /// The longest a tab's title may be before it is cut short.
    pub tab_max_width: Pixels,
    /// The strips of buttons at the window's edges in [`ToolWindows`](crate::ui::ToolWindows).
    pub tool_strip: Pixels,
    /// How wide a side of tool windows starts.
    pub tool_side: Pixels,
    /// How tall the bottom or top of tool windows starts.
    pub tool_across: Pixels,
}

impl Default for Look {
    fn default() -> Self {
        Self { sidebar_width: px(210.), sidebar_collapsed: px(52.), tab_max_width: px(180.), tool_strip: px(40.), tool_side: px(280.), tool_across: px(240.) }
    }
}

impl Global for Look {}

impl Look {
    /// The shell's sidebar of pages, open.
    pub fn sidebar_width(mut self, width: Pixels) -> Self {
        self.sidebar_width = width;
        self
    }

    /// The shell's sidebar, collapsed to icons.
    pub fn sidebar_collapsed(mut self, width: Pixels) -> Self {
        self.sidebar_collapsed = width;
        self
    }

    /// The longest a tab's title may be before it is cut short.
    pub fn tab_max_width(mut self, width: Pixels) -> Self {
        self.tab_max_width = width;
        self
    }

    /// The strips of tool-window buttons at the window's edges.
    pub fn tool_strip(mut self, width: Pixels) -> Self {
        self.tool_strip = width;
        self
    }

    /// How wide a side of tool windows starts.
    pub fn tool_side(mut self, width: Pixels) -> Self {
        self.tool_side = width;
        self
    }

    /// How tall the bottom or top of tool windows starts.
    pub fn tool_across(mut self, height: Pixels) -> Self {
        self.tool_across = height;
        self
    }

    /// Every size multiplied by `factor`.
    pub fn scaled(self, factor: f32) -> Self {
        Self {
            sidebar_width: self.sidebar_width * factor,
            sidebar_collapsed: self.sidebar_collapsed * factor,
            tab_max_width: self.tab_max_width * factor,
            tool_strip: self.tool_strip * factor,
            tool_side: self.tool_side * factor,
            tool_across: self.tool_across * factor,
        }
    }
}

/// The app's look at 100%, for a size the user then sets themselves
/// (such as a side they drag), which must not grow again with the
/// interface size.
pub(crate) fn look_default() -> Look {
    Look::default()
}

/// The app's look, with the sizes the theme showing sets over it, at the
/// interface size in use.
pub fn look(cx: &App) -> Look {
    let own = cx.try_global::<Look>().copied().unwrap_or_default();
    let themed = crate::theme::extras(cx).map(|extras| extras.look.over(own)).unwrap_or(own);
    themed.scaled(crate::scale::factor(cx))
}
