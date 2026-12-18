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
mod code;
pub mod code_edits;
mod choice;
mod drawer;
mod editor_area;
mod fields;
pub mod chart;
pub mod figures;
pub mod rings;
pub mod time_chart;
pub mod layout;
pub mod panel_grid;
pub mod picker;
mod notice;
mod page;
mod pairs;
mod properties;
mod secret;
mod selection;
mod state;
mod tabs;
mod tool_windows;
mod tree_view;
pub mod typography;

pub use aspect_ratio::AspectRatio;
pub use code::{init as init_code, CODE_CONTEXT, CodeEvent, CodeOptions, options as code_options, set_options as set_code_options, CodeView, DiffView, Problem, SaveCode, Severity, changed_lines, unified_diff};
pub use card::{Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle};
pub use choice::{Choice, Select, segmented, select};
pub use drawer::{Drawer, SLIDE as DRAWER_SLIDE};
pub use editor_area::{EditorArea, GroupId};
pub use fields::{Entry, Fields, FieldsEvent};
pub use layout::{height, space, width};
pub use pairs::{Pair, Pairs, PairsChanged};
pub use properties::PropertyList;
pub use secret::{Hidden, SecretValue};
pub use selection::ReadingOrder;
pub use notice::Notice;
pub use page::{Page, Section};
pub use tool_windows::{Place, Side, ToolWindow, ToolWindows};
pub use tabs::{DraggedTab, TABS_CONTEXT, TabCommand, TabLabel, TabStrip, Tabs};
pub use tree_view::{DraggedRow, TreeItem, TreeRow, TreeState, TreeView};
pub use state::{EmptyState, Loading, Stat, Tone, chip, dot, error_text, pill};
pub use gpui_kit::component::*;
