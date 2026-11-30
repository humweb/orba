//! How much room lists, trees and tables give each row: compact, comfortable
//! or relaxed.
//!
//! An app picks where it starts with [`Orba::density`](crate::Orba::density);
//! the user can change it on the settings page, and their choice is kept.
//! Orba's own parts (the shell's sidebar, the data grid) follow it, and an
//! app's views follow it by drawing rows with [`spacing`]:
//!
//! ```
//! use orba::kit::*;
//! use orba::ui::StyledExt as _;
//!
//! struct Files {
//!     names: Vec<String>,
//! }
//!
//! impl Render for Files {
//!     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
//!         let spacing = orba::density::spacing(cx);
//!         div().v_flex().gap(spacing.gap).children(self.names.iter().map(|name| {
//!             div().flex_none().h(spacing.row).px(spacing.pad_x).flex().items_center().text_size(spacing.text).child(name.clone())
//!         }))
//!     }
//! }
//! ```
//!
//! A row with a fixed height needs `flex_none()`: in a column with more
//! rows than fit, rows otherwise shrink to their text's height.
//!
//! A part that should always be dense, or always roomy, whatever the app's
//! setting, uses a [`Density`]'s own [`Density::spacing`] instead.

use gpui_kit::component::Size;
use gpui_kit::{App, Global, Pixels, px};
use serde::{Deserialize, Serialize};

use crate::models::AppSettings;

/// Where the user's choice of density is stored.
pub const DENSITY_SETTING: &str = "orba.density";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    /// The most rows on screen: for people who scan long lists.
    Compact,
    /// The default.
    #[default]
    Comfortable,
    /// More room and larger text in rows: easier to read and to click.
    Relaxed,
}

/// The measurements a density gives rows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Spacing {
    /// The height of one row of a list or tree.
    pub row: Pixels,
    /// Padding at a row's sides.
    pub pad_x: Pixels,
    /// Padding above and below content that is not a fixed-height row.
    pub pad_y: Pixels,
    /// Space between rows or items.
    pub gap: Pixels,
    /// Text size in rows.
    pub text: Pixels,
    /// Icon size in rows.
    pub icon: Pixels,
    /// How much a tree indents each level.
    pub indent: Pixels,
    /// The kit's size for tables, which sets their row height.
    pub table: Size,
}

impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Comfortable, Density::Relaxed];

    pub fn label(self) -> &'static str {
        match self {
            Density::Compact => "Compact",
            Density::Comfortable => "Comfortable",
            Density::Relaxed => "Relaxed",
        }
    }

    /// The density's name in the app's language, for showing to the user.
    pub fn name(self) -> gpui_kit::SharedString {
        crate::locale::t(match self {
            Density::Compact => "orba.density.compact",
            Density::Comfortable => "orba.density.comfortable",
            Density::Relaxed => "orba.density.relaxed",
        })
    }

    pub fn spacing(self) -> Spacing {
        match self {
            Density::Compact => Spacing { row: px(24.), pad_x: px(6.), pad_y: px(2.), gap: px(1.), text: px(12.), icon: px(13.), indent: px(12.), table: Size::XSmall },
            Density::Comfortable => Spacing { row: px(28.), pad_x: px(8.), pad_y: px(4.), gap: px(2.), text: px(13.), icon: px(14.), indent: px(14.), table: Size::Small },
            Density::Relaxed => Spacing { row: px(36.), pad_x: px(10.), pad_y: px(7.), gap: px(4.), text: px(14.), icon: px(16.), indent: px(18.), table: Size::Large },
        }
    }
}

/// The app's starting density, set with [`Orba::density`](crate::Orba::density).
pub(crate) struct DefaultDensity(pub Density);

impl Global for DefaultDensity {}

/// The density in use: the user's choice, else the theme's, else the
/// app's, else comfortable.
pub fn current(cx: &App) -> Density {
    let chosen = cx.try_global::<AppSettings>().and_then(|settings| settings.0.get::<Density>(DENSITY_SETTING).ok().flatten());
    chosen
        .or_else(|| crate::theme::extras(cx).and_then(|extras| extras.density))
        .or_else(|| cx.try_global::<DefaultDensity>().map(|default| default.0))
        .unwrap_or_default()
}

/// The measurements of the density in use.
/// They grow with the interface size ([`crate::scale`]).
pub fn spacing(cx: &App) -> Spacing {
    current(cx).spacing().scaled(crate::scale::factor(cx))
}

impl Spacing {
    /// Every measurement multiplied by `factor`; the table's size is kept.
    pub fn scaled(self, factor: f32) -> Self {
        Self { row: self.row * factor, pad_x: self.pad_x * factor, pad_y: self.pad_y * factor, gap: self.gap * factor, text: self.text * factor, icon: self.icon * factor, indent: self.indent * factor, table: self.table }
    }
}

/// Uses a density from now on, saving it as the user's choice, and redraws.
pub fn set(density: Density, cx: &mut App) -> anyhow::Result<()> {
    if let Some(settings) = cx.try_global::<AppSettings>() {
        settings.0.set(DENSITY_SETTING, &density)?;
    } else {
        cx.set_global(DefaultDensity(density));
    }
    cx.refresh_windows();
    Ok(())
}
