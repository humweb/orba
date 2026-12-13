//! Plain-data, `Send` snapshot of a terminal viewport.
//!
//! libghostty-vt handles are `!Send`, so the terminal thread copies what the
//! renderer needs into a [`Frame`] that the UI thread can read under a short
//! lock. Colors are fully resolved (palette, inverse) on the terminal thread.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn to_linear_f32(self) -> [f32; 4] {
        fn lin(c: u8) -> f32 {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        }
        [lin(self.r), lin(self.g), lin(self.b), 1.0]
    }
}

impl From<libghostty_vt::style::RgbColor> for Rgb {
    fn from(c: libghostty_vt::style::RgbColor) -> Self {
        Self { r: c.r, g: c.g, b: c.b }
    }
}

/// Per-cell attribute bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellFlags(pub u16);

impl CellFlags {
    pub const BOLD: u16 = 1 << 0;
    pub const ITALIC: u16 = 1 << 1;
    pub const FAINT: u16 = 1 << 2;
    pub const STRIKE: u16 = 1 << 3;
    pub const OVERLINE: u16 = 1 << 4;
    pub const UNDERLINE: u16 = 1 << 5;
    pub const UNDERLINE_DOUBLE: u16 = 1 << 6;
    pub const UNDERLINE_CURLY: u16 = 1 << 7;
    pub const UNDERLINE_DOTTED: u16 = 1 << 8;
    pub const UNDERLINE_DASHED: u16 = 1 << 9;
    /// First cell of a double-width glyph.
    pub const WIDE: u16 = 1 << 10;
    /// Second (empty) cell of a double-width glyph.
    pub const SPACER: u16 = 1 << 11;
    pub const SELECTED: u16 = 1 << 12;
    pub const INVISIBLE: u16 = 1 << 13;
    pub const BLINK: u16 = 1 << 14;
    /// Part of an OSC 8 hyperlink (resolve with `Session::hyperlink_at`).
    pub const LINK: u16 = 1 << 15;

    pub const UNDERLINE_ANY: u16 = Self::UNDERLINE
        | Self::UNDERLINE_DOUBLE
        | Self::UNDERLINE_CURLY
        | Self::UNDERLINE_DOTTED
        | Self::UNDERLINE_DASHED;

    #[inline]
    pub fn has(self, bit: u16) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    /// Base codepoint, `'\0'` (or `' '`) for empty cells.
    pub ch: char,
    /// Extra codepoints of a grapheme cluster (combining marks, ZWJ emoji).
    pub extra: Option<Box<[char]>>,
    pub fg: Rgb,
    /// `None` means the default background (not drawn per-cell).
    pub bg: Option<Rgb>,
    pub underline_color: Option<Rgb>,
    pub flags: CellFlags,
}

impl Cell {
    #[inline]
    pub fn is_blank(&self) -> bool {
        (self.ch == '\0' || self.ch == ' ') && self.extra.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    BlockHollow,
    Bar,
    Underline,
}

/// Cursor used until a program picks its own with DECSCUSR (and again
/// after `CSI 0 q` resets it). Ghostty's defaults: a blinking block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorDefaults {
    pub shape: CursorShape,
    pub blink: bool,
}

impl Default for CursorDefaults {
    fn default() -> Self {
        Self { shape: CursorShape::Block, blink: true }
    }
}

impl CursorShape {
    /// Parse a config name: `block`, `bar`, `underline`, `block_hollow`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "block" => Self::Block,
            "bar" | "line" | "beam" => Self::Bar,
            "underline" => Self::Underline,
            "block_hollow" | "hollow" => Self::BlockHollow,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub shape: CursorShape,
    pub blinking: bool,
    pub color: Option<Rgb>,
    /// Cursor sits on a double-width glyph.
    pub wide: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

/// Decoded Kitty graphics image (straight-alpha RGBA8).
#[derive(Clone, Debug)]
pub struct KittyImage {
    /// libghostty generation stamp; unique process-wide, so it is a safe
    /// texture cache key across sessions.
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: std::sync::Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImageLayer {
    /// Below cell backgrounds (z < i32::MIN / 2).
    BelowBg,
    /// Above backgrounds, below text (z < 0).
    BelowText,
    /// Above text (z >= 0).
    AboveText,
}

/// A visible image placement, in pixels relative to the grid origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImagePlacement {
    pub generation: u64,
    pub layer: ImageLayer,
    pub z: i32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Source rect in image pixels: x, y, w, h.
    pub src: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub cols: u16,
    pub rows: u16,
    /// Row-major, `cols * rows` cells.
    pub cells: Vec<Cell>,
    /// Rows changed since the renderer last cleared them.
    pub row_dirty: Vec<bool>,
    /// Row soft-wraps into the next one (a long line continues).
    pub row_wrapped: Vec<bool>,
    /// Search matches in the visible rows.
    pub highlights: Vec<Highlight>,
    /// Active search (None when no search is open).
    pub search: Option<SearchStatus>,
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Option<Cursor>,
    pub scrollbar: Scrollbar,
    pub mouse_tracking: bool,
    pub alt_screen: bool,
    /// Incremented on every publish; lets consumers skip unchanged frames.
    pub generation: u64,
    /// Images referenced by `placements`, keyed by generation.
    pub images: std::collections::HashMap<u64, KittyImage>,
    /// Visible placements sorted by z.
    pub placements: Vec<ImagePlacement>,
}

impl Frame {
    pub fn row(&self, y: u16) -> &[Cell] {
        let start = y as usize * self.cols as usize;
        &self.cells[start..start + self.cols as usize]
    }

    pub fn any_dirty(&self) -> bool {
        self.row_dirty.iter().any(|d| *d)
    }

    pub fn clear_dirty(&mut self) {
        self.row_dirty.iter_mut().for_each(|d| *d = false);
    }

    /// Plain text of the viewport, rows trimmed of trailing blanks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.rows {
            let mut line = String::new();
            for c in self.row(y) {
                if c.flags.has(CellFlags::SPACER) {
                    continue;
                }
                line.push(if c.ch == '\0' { ' ' } else { c.ch });
                if let Some(extra) = &c.extra {
                    line.extend(extra.iter());
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        if self.cols != cols || self.rows != rows {
            self.cols = cols;
            self.rows = rows;
            self.cells = vec![Cell::default(); cols as usize * rows as usize];
            self.row_dirty = vec![true; rows as usize];
            self.row_wrapped = vec![false; rows as usize];
        }
    }
}

/// A search match in viewport coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub row: u16,
    pub col: u16,
    pub len: u16,
    /// The selected match (Enter / ⌘G moves it).
    pub current: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchStatus {
    pub total: usize,
    /// Index of the selected match.
    pub current: Option<usize>,
}
