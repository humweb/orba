//! The Forge component library.
//!
//! Everything in GPUI Kit's styled catalog is available here under one path,
//! plus the shadcn components the kit does not ship: [`Card`], [`AspectRatio`]
//! and the [`typography`] helpers.
//!
//! shadcn's `Drawer` is [`sheet::Sheet`] with a bottom placement, `Sonner` is
//! the toast stack, and `Menubar` is [`menu::AppMenuBar`].

mod aspect_ratio;
mod card;
pub mod typography;

pub use aspect_ratio::AspectRatio;
pub use card::{Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle};
pub use gpui_kit::component::*;
