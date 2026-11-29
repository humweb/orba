//! The Orba component library.
//!
//! Everything in GPUI Kit's styled catalog is available here under one path,
//! plus the shadcn components the kit does not ship: [`Card`], [`AspectRatio`]
//! and the [`typography`] helpers.
//!
//! shadcn's `Drawer` is [`sheet::Sheet`] with a bottom placement, `Sonner` is
//! the toast stack, and `Menubar` is [`menu::AppMenuBar`].

mod aspect_ratio;
mod card;
mod choice;
pub mod layout;
mod notice;
mod page;
mod state;
pub mod typography;

pub use aspect_ratio::AspectRatio;
pub use card::{Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle};
pub use choice::{Select, segmented, select};
pub use layout::{height, space, width};
pub use notice::Notice;
pub use page::{Page, Section};
pub use state::{EmptyState, Loading, Stat, Tone, dot, error_text};
pub use gpui_kit::component::*;
