//! Orba Term: a terminal for Orba apps.
//!
//! The terminal itself is Ghostty's core, libghostty-vt: escape sequences,
//! the screen and its scrollback, selection, the keyboard and mouse
//! protocols. A [`Session`] runs it on a thread of its own, over a program on
//! a local PTY ([`Session::spawn`]) or any other byte stream the app already
//! has, such as a shell in a container ([`Session::attach`] with a
//! [`Remote`]), and publishes what is on screen as a [`Frame`].
//! [`TerminalView`] draws frames with GPUI and sends it the keyboard and
//! mouse.
//!
//! The session code started as the terminal crate of Witty (the same
//! author's terminal workspace), with the PTY made one transport of several.
//!
//! Building needs Zig 0.15.2 on `PATH`: libghostty-vt builds Ghostty from
//! source.

pub mod frame;
pub mod graphics;
pub mod input;
pub mod osc;
pub mod process;
pub mod search;
pub mod session;
pub mod view;
pub mod vt;

pub use frame::{Cell, CellFlags, Cursor, CursorDefaults, CursorShape, Frame, Highlight, ImageLayer, ImagePlacement, KittyImage, Rgb, SearchStatus};
pub use libghostty_vt::terminal::ScrollViewport;
pub use session::{CommandSpec, InputFn, Notify, OutputReader, OutputSender, Remote, Session, SessionConfig, SessionEvent, SessionId, output_channel};
pub use view::{CONTEXT, Labels, Options, TerminalEvent, TerminalView, init, options, set_labels, set_options};
pub use vt::{Geometry, TermColors, Vt};

/// Terminal display width of a character (Ghostty's Unicode tables).
pub fn char_width(c: char) -> u8 {
    libghostty_vt::unicode::codepoint_width(c)
}
