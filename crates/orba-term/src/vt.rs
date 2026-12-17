//! Single-threaded wrapper around a libghostty-vt terminal.
//!
//! Everything in here is `!Send` and lives on one session's terminal thread.
//! It is kept free of PTY/thread concerns so it can be tested headlessly.

use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

use libghostty_vt::{
    RenderState, Terminal, TerminalOptions,
    key::{self, Mods, OptionAsAlt},
    mouse,
    selection::{
        FormatOptions,
        gesture::{DragEvent, Geometry as SelGeometry, Gesture, PressEvent, ReleaseEvent},
    },
    fmt::Format,
    render::{CellIterator, CursorVisualStyle, Dirty, RowIterator},
    screen::{CellWide, Screen},
    style::{StyleColor, Underline},
    terminal::{
        ConformanceLevel, DeviceAttributeFeature, DeviceAttributes, DeviceType, Mode,
        Point, PointCoordinate, PrimaryDeviceAttributes, ScrollViewport, SecondaryDeviceAttributes,
        SizeReportSize,
    },
};

use crate::{
    frame::{Cell, CellFlags, Cursor, CursorDefaults, CursorShape, Frame, Rgb, Scrollbar},
    input::{KeyInput, MouseAction, MouseButton, MouseInput},
};

pub type Result<T> = std::result::Result<T, libghostty_vt::Error>;

/// Things the terminal emitted during `write` that the host must act on.
#[derive(Debug, Default)]
pub struct Effects {
    /// Replies to queries (DA, DSR, ...) that must be written back to the PTY.
    pub pty_reply: Vec<u8>,
    pub bell: bool,
    pub title_changed: bool,
    pub pwd_changed: bool,
}

/// Theme-provided default colors.
#[derive(Clone, Debug, PartialEq)]
pub struct TermColors {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Option<Rgb>,
    /// Overrides for the first 16 (or more) palette entries.
    pub palette: Vec<Option<Rgb>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u32,
    pub cell_height: u32,
}

/// Measured cost of a scrollback row in libghostty: ~8.7 bytes per cell
/// (696 B at 80 columns, 1233 B at 142, 2085 B at 240); rounded up, plus
/// slack because history is allocated in whole pages.
const BYTES_PER_CELL: usize = 10;
const PAGE_SLACK: usize = 1 << 20;

/// Byte budget keeping about `lines` rows of scrollback. Rows are costed at
/// the larger of the current width and 160 columns so widening the window
/// later still keeps roughly the configured count.
pub fn scrollback_bytes(lines: usize, cols: u16) -> usize {
    lines.saturating_mul((cols as usize).max(160)).saturating_mul(BYTES_PER_CELL).saturating_add(PAGE_SLACK)
}

pub struct Vt {
    term: Terminal<'static, 'static>,
    render: RenderState<'static>,
    rows_it: RowIterator<'static>,
    cells_it: CellIterator<'static>,
    key_encoder: key::Encoder<'static>,
    key_event: key::Event<'static>,
    effects: Rc<RefCell<Effects>>,
    geometry: Rc<RefCell<Geometry>>,
    option_as_alt: OptionAsAlt,
    grapheme_buf: Vec<char>,
    mouse_encoder: mouse::Encoder<'static>,
    mouse_event: mouse::Event<'static>,
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    release: ReleaseEvent<'static>,
    drag: DragEvent<'static>,
    selecting: bool,
    epoch: Instant,
    graphics: crate::graphics::GraphicsState,
}

impl Vt {
    /// `scrollback_lines` is converted to libghostty's limit, which is in
    /// bytes (not lines, despite its docs): see [`scrollback_bytes`].
    pub fn new(geom: Geometry, scrollback_lines: usize) -> Result<Self> {
        let max_scrollback = scrollback_bytes(scrollback_lines, geom.cols);
        let mut term = Terminal::new(TerminalOptions {
            cols: geom.cols.max(1),
            rows: geom.rows.max(1),
            max_scrollback,
        })?;
        term.resize(geom.cols.max(1), geom.rows.max(1), geom.cell_width, geom.cell_height)?;
        crate::graphics::install_decoder();
        crate::graphics::configure(&mut term);

        let effects = Rc::new(RefCell::new(Effects::default()));
        let geometry = Rc::new(RefCell::new(geom));

        term.on_pty_write({
            let fx = effects.clone();
            move |_t, data| fx.borrow_mut().pty_reply.extend_from_slice(data)
        })?
        .on_bell({
            let fx = effects.clone();
            move |_t| fx.borrow_mut().bell = true
        })?
        .on_title_changed({
            let fx = effects.clone();
            move |_t| fx.borrow_mut().title_changed = true
        })?
        .on_pwd_changed({
            let fx = effects.clone();
            move |_t| fx.borrow_mut().pwd_changed = true
        })?
        .on_size({
            let g = geometry.clone();
            move |_t| {
                let g = *g.borrow();
                Some(SizeReportSize {
                    rows: g.rows,
                    columns: g.cols,
                    cell_width: g.cell_width,
                    cell_height: g.cell_height,
                })
            }
        })?
        .on_device_attributes(|_t| {
            Some(DeviceAttributes {
                primary: PrimaryDeviceAttributes::new(
                    ConformanceLevel::VT220,
                    &[
                        DeviceAttributeFeature::COLUMNS_132,
                        DeviceAttributeFeature::SELECTIVE_ERASE,
                        DeviceAttributeFeature::ANSI_COLOR,
                    ],
                ),
                secondary: SecondaryDeviceAttributes {
                    device_type: DeviceType::VT220,
                    firmware_version: 1,
                    rom_cartridge: 0,
                },
                tertiary: Default::default(),
            })
        })?
        .on_xtversion(|_t| Some(concat!("orba-term ", env!("CARGO_PKG_VERSION"))))?
        .on_color_scheme(|_t| None)?;

        Ok(Self {
            term,
            render: RenderState::new()?,
            rows_it: RowIterator::new()?,
            cells_it: CellIterator::new()?,
            key_encoder: key::Encoder::new()?,
            key_event: key::Event::new()?,
            effects,
            geometry,
            option_as_alt: OptionAsAlt::False,
            grapheme_buf: Vec::with_capacity(8),
            mouse_encoder: mouse::Encoder::new()?,
            mouse_event: mouse::Event::new()?,
            gesture: Gesture::new()?,
            press: {
                let mut p = PressEvent::new()?;
                p.set_repeat_interval(Duration::from_millis(500))?;
                p
            },
            release: ReleaseEvent::new()?,
            drag: DragEvent::new()?,
            selecting: false,
            epoch: Instant::now(),
            graphics: crate::graphics::GraphicsState::new()?,
        })
    }

    pub fn terminal(&self) -> &Terminal<'static, 'static> {
        &self.term
    }

    pub fn terminal_mut(&mut self) -> &mut Terminal<'static, 'static> {
        &mut self.term
    }

    /// Apply theme colors as the terminal defaults (programs may still
    /// override them via OSC 4/10/11/12).
    /// Set the cursor used until a program chooses one (and after it resets
    /// with `CSI 0 q`), and apply it now.
    pub fn set_cursor_defaults(&mut self, d: CursorDefaults) -> Result<()> {
        use libghostty_vt::terminal::CursorStyle;
        let style = match d.shape {
            CursorShape::Block => CursorStyle::Block,
            CursorShape::BlockHollow => CursorStyle::BlockHollow,
            CursorShape::Bar => CursorStyle::Bar,
            CursorShape::Underline => CursorStyle::Underline,
        };
        self.term.set_default_cursor_style(Some(style))?.set_default_cursor_blink(Some(d.blink))?;
        self.write(b"\x1b[0 q");
        Ok(())
    }

    pub fn set_colors(&mut self, c: &TermColors) -> Result<()> {
        let rgb = |c: Rgb| libghostty_vt::style::RgbColor { r: c.r, g: c.g, b: c.b };
        self.term
            .set_default_fg_color(Some(rgb(c.foreground)))?
            .set_default_bg_color(Some(rgb(c.background)))?
            .set_default_cursor_color(c.cursor.map(rgb))?;
        let mut pal = self.term.default_color_palette()?;
        for (i, col) in c.palette.iter().enumerate() {
            if let Some(col) = col {
                pal.set(libghostty_vt::style::PaletteIndex(i as u8), rgb(*col));
            }
        }
        self.term.set_default_color_palette(Some(pal))?;
        Ok(())
    }

    pub fn set_option_as_alt(&mut self, v: OptionAsAlt) {
        self.option_as_alt = v;
    }

    /// Feed PTY output into the parser. Returns effects raised while parsing.
    pub fn write(&mut self, bytes: &[u8]) -> Effects {
        self.term.vt_write(bytes);
        std::mem::take(&mut *self.effects.borrow_mut())
    }

    pub fn resize(&mut self, geom: Geometry) -> Result<()> {
        *self.geometry.borrow_mut() = geom;
        self.term
            .resize(geom.cols.max(1), geom.rows.max(1), geom.cell_width, geom.cell_height)
    }

    pub fn geometry(&self) -> Geometry {
        *self.geometry.borrow()
    }

    pub fn scroll(&mut self, s: ScrollViewport) {
        self.term.scroll_viewport(s);
    }

    pub fn title(&self) -> String {
        self.term.title().unwrap_or_default().to_owned()
    }

    pub fn pwd(&self) -> String {
        self.term.pwd().unwrap_or_default().to_owned()
    }

    pub fn mode(&self, m: Mode) -> bool {
        self.term.mode(m).unwrap_or(false)
    }

    /// Encode a key event using the terminal's current modes (DECCKM, Kitty
    /// keyboard flags, ...). Appends to `out`.
    pub fn encode_key(&mut self, k: &KeyInput, out: &mut Vec<u8>) -> Result<()> {
        self.key_event
            .set_action(k.action)
            .set_key(k.key)
            .set_mods(k.mods)
            .set_consumed_mods(k.consumed_mods)
            .set_composing(k.composing)
            .set_unshifted_codepoint(k.unshifted)
            .set_utf8(k.text.as_deref());
        let before = out.len();
        out.reserve(64);
        self.key_encoder
            .set_options_from_terminal(&self.term)
            .set_macos_option_as_alt(self.option_as_alt)
            .encode_to_vec(&self.key_event, out)?;
        // Encoder produced nothing for a text-bearing press (e.g. dead keys
        // resolved by the IME): fall back to sending the text verbatim.
        if out.len() == before && k.action != key::Action::Release {
            if let Some(t) = &k.text {
                out.extend_from_slice(t.as_bytes());
            }
        }
        Ok(())
    }

    fn viewport_point(&self, x: f32, y: f32) -> Point {
        let g = self.geometry();
        let cx = (x / g.cell_width.max(1) as f32).clamp(0.0, g.cols.saturating_sub(1) as f32) as u16;
        let cy = (y / g.cell_height.max(1) as f32).clamp(0.0, g.rows.saturating_sub(1) as f32) as u32;
        Point::Viewport(PointCoordinate { x: cx, y: cy })
    }

    pub fn clear_selection(&mut self) {
        let _ = self.term.set_selection(None);
        self.selecting = false;
    }

    /// Handle a mouse event: selection gestures, or encoded reports when the
    /// program has enabled mouse tracking (Shift forces selection).
    /// Returns true if the visible state may have changed.
    pub fn mouse(&mut self, m: &MouseInput, out: &mut Vec<u8>) -> Result<bool> {
        let tracking = self.term.is_mouse_tracking().unwrap_or(false);
        let select_ok = !tracking || m.mods.contains(Mods::SHIFT);
        let left = m.button == Some(MouseButton::Left);
        let g = self.geometry();

        if self.selecting {
            match m.action {
                MouseAction::Motion => {
                    let gref = self.term.grid_ref(self.viewport_point(m.x, m.y))?;
                    let rect = if cfg!(target_os = "macos") {
                        m.mods.contains(Mods::ALT)
                    } else {
                        m.mods.contains(Mods::ALT) && m.mods.contains(Mods::CTRL)
                    };
                    let sel = self
                        .drag
                        .set_rectangle(rect)?
                        .set_position(m.x as f64, m.y as f64)?
                        .apply(
                            &mut self.gesture,
                            &self.term,
                            gref,
                            SelGeometry {
                                columns: g.cols as u32,
                                cell_width: g.cell_width,
                                padding_left: 0,
                                screen_height: g.rows as u32 * g.cell_height,
                            },
                        )?;
                    self.term.set_selection(sel.as_ref())?;
                    return Ok(true);
                }
                MouseAction::Release if left => {
                    let gref = self.term.grid_ref(self.viewport_point(m.x, m.y)).ok();
                    self.release.apply(&mut self.gesture, &self.term, gref)?;
                    self.selecting = false;
                    return Ok(true);
                }
                _ => {}
            }
        }

        if left && m.action == MouseAction::Press && select_ok {
            let gref = self.term.grid_ref(self.viewport_point(m.x, m.y))?;
            let sel = self
                .press
                .set_repeat_distance(g.cell_width as f64)?
                .set_time(self.epoch.elapsed())?
                .set_position(m.x as f64, m.y as f64)?
                .apply(&mut self.gesture, &self.term, gref)?;
            self.term.set_selection(sel.as_ref())?;
            self.selecting = true;
            return Ok(true);
        }

        if tracking {
            self.mouse_event
                .set_action(m.action)
                .set_button(m.button)
                .set_mods(m.mods)
                .set_position(mouse::Position { x: m.x, y: m.y });
            self.mouse_encoder
                .set_options_from_terminal(&self.term)
                .set_size(mouse::EncoderSize {
                    screen_width: g.cols as u32 * g.cell_width,
                    screen_height: g.rows as u32 * g.cell_height,
                    cell_width: g.cell_width.max(1),
                    cell_height: g.cell_height.max(1),
                    padding_top: 0,
                    padding_bottom: 0,
                    padding_left: 0,
                    padding_right: 0,
                })
                .set_any_button_pressed(m.any_pressed)
                .set_track_last_cell(true);
            // libghostty-vt 0.2.2's encode_to_vec retry path is unreliable on
            // an empty Vec; guarantee headroom up front.
            out.reserve(64);
            self.mouse_encoder.encode_to_vec(&self.mouse_event, out)?;
        }
        Ok(false)
    }

    /// Scroll wheel: report to mouse-tracking programs, translate to arrow
    /// keys on the alternate screen (alternate scroll mode), else scroll the
    /// viewport. `lines` > 0 scrolls up (into history).
    pub fn wheel(&mut self, lines: i32, x: f32, y: f32, mods: Mods, out: &mut Vec<u8>) -> Result<bool> {
        if lines == 0 {
            return Ok(false);
        }
        let tracking = self.term.is_mouse_tracking().unwrap_or(false);
        if tracking && !mods.contains(Mods::SHIFT) {
            let btn = if lines > 0 { MouseButton::Four } else { MouseButton::Five };
            for _ in 0..lines.unsigned_abs().min(10) {
                for action in [MouseAction::Press, MouseAction::Release] {
                    self.mouse(&MouseInput { action, button: Some(btn), x, y, mods, any_pressed: false }, out)?;
                }
            }
            return Ok(false);
        }
        let alt = matches!(self.term.active_screen(), Ok(Screen::Alternate));
        if alt && self.mode(Mode::ALT_SCROLL) {
            let seq: &[u8] = match (lines > 0, self.mode(Mode::DECCKM)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            for _ in 0..lines.unsigned_abs() {
                out.extend_from_slice(seq);
            }
            return Ok(false);
        }
        self.term.scroll_viewport(ScrollViewport::Delta(-(lines as isize)));
        Ok(true)
    }

    /// While a selection is dragged past the top or bottom of the screen: scrolls `lines` (> 0 up,
    /// into history) and extends the selection to `m`'s position. Nothing happens when no
    /// selection is being made (a mouse-tracking program's drag, say).
    pub fn drag_scroll(&mut self, lines: i32, m: &MouseInput, out: &mut Vec<u8>) -> Result<bool> {
        if !self.selecting || lines == 0 {
            return Ok(false);
        }
        self.term.scroll_viewport(ScrollViewport::Delta(-(lines as isize)));
        self.mouse(&MouseInput { action: MouseAction::Motion, ..*m }, out)?;
        Ok(true)
    }

    /// Whether a selection is being dragged out.
    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    /// Scrollback position: (total rows, viewport top row, viewport rows).
    pub fn scrollbar(&self) -> Option<(u64, u64, u64)> {
        self.term.scrollbar().ok().map(|s| (s.total, s.offset, s.len))
    }

    /// URI of the OSC 8 hyperlink at viewport cell (`x`, `y`), if any.
    pub fn hyperlink_at(&self, x: u16, y: u16) -> Option<String> {
        use libghostty_vt::terminal::{Point, PointCoordinate};
        let r = self.term.grid_ref(Point::Viewport(PointCoordinate { x, y: y as u32 })).ok()?;
        let mut buf = vec![0u8; 4096];
        let n = r.hyperlink_uri(&mut buf).ok()?;
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n]).into_owned())
    }

    /// Plain text of the whole screen (scrollback + active), one line per
    /// row: soft-wrapped rows stay separate so line `i` is screen row `i`.
    pub fn screen_text(&self) -> Option<String> {
        use libghostty_vt::fmt::{Formatter, FormatterOptions};
        let opts = FormatterOptions::new().with_format(Format::Plain).with_unwrap(false).with_trim(true);
        let mut f = Formatter::new(&self.term, opts).ok()?;
        let bytes = f.format_alloc(None).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Plain text of the current selection.
    pub fn selection_text(&self) -> Option<String> {
        let opts = FormatOptions::new().with_emit_format(Format::Plain).with_unwrap(true).with_trim(true);
        let bytes = self.term.format_selection_alloc(None, opts).ok().flatten()?;
        let s = String::from_utf8_lossy(&bytes).into_owned();
        (!s.is_empty()).then_some(s)
    }

    /// Select everything (scrollback included).
    pub fn select_all(&mut self) -> Result<()> {
        let sel = self.term.select_all()?;
        self.term.set_selection(sel.as_ref())?;
        Ok(())
    }

    /// Encode pasted text, honoring bracketed paste mode.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) -> Result<()> {
        let bracketed = self.mode(Mode::BRACKETED_PASTE);
        let mut data = text.as_bytes().to_vec();
        let mut buf = vec![0u8; data.len() + 16];
        let n = libghostty_vt::paste::encode(&mut data, bracketed, &mut buf)?;
        out.extend_from_slice(&buf[..n]);
        Ok(())
    }

    /// Copy dirty rows of the viewport into `frame`. Returns `true` if
    /// anything changed.
    pub fn snapshot_into(&mut self, frame: &mut Frame) -> Result<bool> {
        let snapshot = self.render.update(&self.term)?;
        let dirty = snapshot.dirty()?;
        let cols = snapshot.cols()?;
        let rows = snapshot.rows()?;
        let size_changed = frame.cols != cols || frame.rows != rows;
        let cursor = if snapshot.cursor_visible()? {
            snapshot.cursor_viewport()?.map(|vp| Cursor {
                x: vp.x,
                y: vp.y,
                shape: match snapshot.cursor_visual_style() {
                    Ok(CursorVisualStyle::Bar) => CursorShape::Bar,
                    Ok(CursorVisualStyle::Underline) => CursorShape::Underline,
                    Ok(CursorVisualStyle::BlockHollow) => CursorShape::BlockHollow,
                    _ => CursorShape::Block,
                },
                blinking: snapshot.cursor_blinking().unwrap_or(false),
                color: snapshot.cursor_color().ok().flatten().map(Into::into),
                wide: vp.at_wide_tail,
            })
        } else {
            None
        };

        if dirty == Dirty::Clean && !size_changed && !self.graphics.storage_changed(&self.term) {
            // Moving the cursor (e.g. arrow keys on the command line) changes
            // no cells, so the render state stays clean.
            if cursor == frame.cursor {
                return Ok(false);
            }
            frame.cursor = cursor;
            return Ok(true);
        }
        frame.resize(cols, rows);
        let full = dirty == Dirty::Full || size_changed;

        let colors = snapshot.colors()?;
        let palette = colors.palette;
        let default_fg: Rgb = colors.foreground.into();
        let default_bg: Rgb = colors.background.into();
        frame.foreground = default_fg;
        frame.background = default_bg;

        frame.cursor = cursor;

        let resolve = |c: StyleColor| -> Option<Rgb> {
            match c {
                StyleColor::None => None,
                StyleColor::Palette(i) => Some(palette[i.0 as usize].into()),
                StyleColor::Rgb(rgb) => Some(rgb.into()),
            }
        };

        let cols_us = cols as usize;
        let mut row_iter = self.rows_it.update(&snapshot)?;
        let mut y = 0usize;
        while let Some(row) = row_iter.next() {
            if y >= rows as usize {
                break;
            }
            if full || row.dirty()? {
                let base = y * cols_us;
                let raw_row = row.raw_row()?;
                frame.row_wrapped[y] = raw_row.is_wrapped().unwrap_or(false);
                let row_links = raw_row.has_hyperlink().unwrap_or(false);
                let mut cell_iter = self.cells_it.update(row)?;
                let mut x = 0usize;
                while let Some(cell) = cell_iter.next() {
                    if x >= cols_us {
                        break;
                    }
                    let out = &mut frame.cells[base + x];
                    let mut flags = 0u16;

                    let raw = cell.raw_cell()?;
                    if row_links && raw.has_hyperlink().unwrap_or(false) {
                        flags |= CellFlags::LINK;
                    }
                    match raw.wide()? {
                        CellWide::Wide => flags |= CellFlags::WIDE,
                        CellWide::SpacerTail | CellWide::SpacerHead => flags |= CellFlags::SPACER,
                        _ => {}
                    }

                    let glen = cell.graphemes_len()?;
                    if glen == 0 {
                        out.ch = '\0';
                        out.extra = None;
                    } else {
                        self.grapheme_buf.resize(glen, '\0');
                        cell.graphemes_buf(&mut self.grapheme_buf)?;
                        out.ch = self.grapheme_buf[0];
                        out.extra = (glen > 1)
                            .then(|| self.grapheme_buf[1..].to_vec().into_boxed_slice());
                    }

                    let mut fg: Rgb = cell.fg_color()?.map(Into::into).unwrap_or(default_fg);
                    let mut bg: Option<Rgb> = cell.bg_color()?.map(Into::into);
                    let mut underline_color = None;

                    if cell.has_styling()? {
                        let st = cell.style()?;
                        if st.bold {
                            flags |= CellFlags::BOLD;
                        }
                        if st.italic {
                            flags |= CellFlags::ITALIC;
                        }
                        if st.faint {
                            flags |= CellFlags::FAINT;
                        }
                        if st.strikethrough {
                            flags |= CellFlags::STRIKE;
                        }
                        if st.overline {
                            flags |= CellFlags::OVERLINE;
                        }
                        if st.invisible {
                            flags |= CellFlags::INVISIBLE;
                        }
                        if st.blink {
                            flags |= CellFlags::BLINK;
                        }
                        flags |= match st.underline {
                            Underline::None => 0,
                            Underline::Single => CellFlags::UNDERLINE,
                            Underline::Double => CellFlags::UNDERLINE_DOUBLE,
                            Underline::Curly => CellFlags::UNDERLINE_CURLY,
                            Underline::Dotted => CellFlags::UNDERLINE_DOTTED,
                            Underline::Dashed => CellFlags::UNDERLINE_DASHED,
                            _ => CellFlags::UNDERLINE,
                        };
                        underline_color = resolve(st.underline_color);
                        if st.inverse {
                            let b = bg.unwrap_or(default_bg);
                            bg = Some(fg);
                            fg = b;
                        }
                    }
                    if cell.is_selected()? {
                        flags |= CellFlags::SELECTED;
                    }

                    out.fg = fg;
                    out.bg = bg;
                    out.underline_color = underline_color;
                    out.flags = CellFlags(flags);
                    x += 1;
                }
                for c in &mut frame.cells[base + x..base + cols_us] {
                    *c = Cell::default();
                }
                row.set_dirty(false)?;
                frame.row_dirty[y] = true;
            }
            y += 1;
        }
        drop(row_iter);
        snapshot.set_dirty(Dirty::Clean)?;
        drop(snapshot);

        if let Ok(sb) = self.term.scrollbar() {
            frame.scrollbar = Scrollbar { total: sb.total, offset: sb.offset, len: sb.len };
        }
        let g = self.geometry();
        let rows_changed = full || frame.row_dirty.iter().any(|d| *d);
        self.graphics.snapshot(&self.term, frame, g.cell_width as f32, g.cell_height as f32, rows_changed);
        frame.mouse_tracking = self.term.is_mouse_tracking().unwrap_or(false);
        frame.alt_screen = matches!(self.term.active_screen(), Ok(Screen::Alternate));
        frame.generation = frame.generation.wrapping_add(1);
        Ok(true)
    }
}
