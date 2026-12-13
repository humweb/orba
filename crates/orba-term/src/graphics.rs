//! Kitty graphics protocol support: PNG decoding and placement snapshots.

use std::{collections::HashMap, io::Cursor, sync::Arc};

use libghostty_vt::{
    Terminal,
    alloc::{Allocator, Bytes},
    kitty::graphics::{self, Compression, DecodePng, DecodedImage, ImageFormat, Layer, PlacementIterator},
};

use crate::frame::{Frame, ImageLayer, ImagePlacement, KittyImage};

/// PNG decoder for `f=100` transmissions. libghostty stores decoders
/// thread-locally, so this must be installed on every terminal thread.
struct PngDecoder;

impl DecodePng for PngDecoder {
    fn decode_png<'alloc>(&mut self, alloc: &'alloc Allocator<'_>, data: &[u8]) -> Option<DecodedImage<'alloc>> {
        let mut dec = png::Decoder::new(Cursor::new(data));
        // Expand palette/gray/16-bit into 8-bit channels with alpha.
        dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let rgba = to_rgba(&buf[..info.buffer_size()], info.color_type, info.width, info.height)?;
        let mut bytes = Bytes::new_with_alloc(alloc, rgba.len()).ok()?;
        bytes.copy_from_slice(&rgba);
        Some(DecodedImage { width: info.width, height: info.height, data: bytes })
    }
}

fn to_rgba(buf: &[u8], ct: png::ColorType, w: u32, h: u32) -> Option<Vec<u8>> {
    let n = (w * h) as usize;
    let out = match ct {
        png::ColorType::Rgba => buf.to_vec(),
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (out.len() == n * 4).then_some(out)
}

pub fn install_decoder() {
    if let Err(e) = graphics::set_png_decoder(Some(Box::new(PngDecoder))) {
        tracing::warn!("kitty graphics: PNG decoder unavailable: {e:?}");
    }
}

/// Enable the protocol on a terminal with sensible limits.
pub fn configure(term: &mut Terminal<'static, 'static>) {
    let r = term
        .set_kitty_image_storage_limit(320 * 1024 * 1024)
        .and_then(|t| t.set_kitty_image_from_file_allowed(true))
        .and_then(|t| t.set_kitty_image_from_temp_file_allowed(true))
        .and_then(|t| t.set_kitty_image_from_shared_mem_allowed(true));
    if let Err(e) = r {
        tracing::warn!("kitty graphics: configuration failed: {e:?}");
    }
}

/// Convert stored image data to straight-alpha RGBA8.
fn image_rgba(format: ImageFormat, data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let n = (w as usize) * (h as usize);
    let out: Vec<u8> = match format {
        ImageFormat::Rgba => data.get(..n * 4)?.to_vec(),
        ImageFormat::Rgb => data.get(..n * 3)?.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        ImageFormat::GrayAlpha => data.get(..n * 2)?.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        ImageFormat::Gray => data.get(..n)?.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        // PNG is decoded to RGBA on load; anything else is unexpected.
        _ => return None,
    };
    Some(out)
}

impl GraphicsState {
    /// Whether image storage changed since the last snapshot.
    pub fn storage_changed(&self, term: &Terminal<'static, 'static>) -> bool {
        term.kitty_graphics().ok().and_then(|g| g.generation().ok()) != self.last_storage_gen
    }
}

pub struct GraphicsState {
    placements: PlacementIterator<'static>,
    /// Last storage generation we snapshotted, to skip work when unchanged.
    last_storage_gen: Option<u64>,
    /// Converted pixels, reused across frames.
    cache: HashMap<u64, KittyImage>,
}

impl GraphicsState {
    pub fn new() -> Result<Self, libghostty_vt::Error> {
        Ok(Self { placements: PlacementIterator::new()?, last_storage_gen: None, cache: HashMap::new() })
    }

    /// Refresh `frame.placements` / `frame.images`. Returns true if anything changed.
    pub fn snapshot(
        &mut self,
        term: &Terminal<'static, 'static>,
        frame: &mut Frame,
        cell_w: f32,
        cell_h: f32,
        viewport_changed: bool,
    ) -> bool {
        let Ok(g) = term.kitty_graphics() else { return false };
        let storage_gen = g.generation().ok();
        // Placements move with scrolled text, so a changed grid matters only
        // while images are on screen.
        let moved = viewport_changed && !frame.placements.is_empty();
        if storage_gen == self.last_storage_gen && !moved {
            return false;
        }
        self.last_storage_gen = storage_gen;

        let mut placements = Vec::new();
        let Ok(mut it) = self.placements.update(&g) else { return false };
        if it.set_layer(Layer::All).is_err() {
            return false;
        }
        while let Some(p) = it.next() {
            let Ok(id) = p.image_id() else { continue };
            let Some(img) = g.image(id) else { continue };
            let Ok(info) = p.placement_render_info(&img, term) else { continue };
            if !info.viewport_visible || info.pixel_width == 0 || info.pixel_height == 0 || info.source_width == 0 {
                continue;
            }
            let Ok(stamp) = img.generation() else { continue };
            if !self.cache.contains_key(&stamp) {
                let (Ok(w), Ok(h), Ok(fmt), Ok(data)) = (img.width(), img.height(), img.format(), img.data()) else { continue };
                if img.compression().is_ok_and(|c| c != Compression::None) {
                    continue;
                }
                let Some(rgba) = image_rgba(fmt, data, w, h) else { continue };
                self.cache.insert(stamp, KittyImage { generation: stamp, width: w, height: h, rgba: Arc::from(rgba) });
            }
            let z = p.z().unwrap_or(0);
            let layer = if z < i32::MIN / 2 {
                ImageLayer::BelowBg
            } else if z < 0 {
                ImageLayer::BelowText
            } else {
                ImageLayer::AboveText
            };
            placements.push(ImagePlacement {
                generation: stamp,
                layer,
                z,
                x: info.viewport_col as f32 * cell_w + p.x_offset().unwrap_or(0) as f32,
                y: info.viewport_row as f32 * cell_h + p.y_offset().unwrap_or(0) as f32,
                w: info.pixel_width as f32,
                h: info.pixel_height as f32,
                src: [info.source_x as f32, info.source_y as f32, info.source_width as f32, info.source_height as f32],
            });
        }
        placements.sort_by_key(|p| p.z);

        // Keep only images that are still placed.
        self.cache.retain(|stamp, _| placements.iter().any(|p| p.generation == *stamp));
        let changed = placements != frame.placements || frame.images.len() != self.cache.len();
        frame.images = self.cache.clone();
        frame.placements = placements;
        changed
    }
}
