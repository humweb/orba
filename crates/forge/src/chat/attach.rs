//! Getting a file ready to send to a model.

use std::io::Cursor;
use std::path::Path;

use anyhow::{Context as _, bail};
use forge_ai::Attachment;
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader};

/// The longest side, in pixels, an image is sent at. A model is billed for
/// an image by its area, and reads nothing more from one larger than this.
const MAX_IMAGE_SIDE: u32 = 1568;
/// The largest file accepted, after any shrinking. Providers refuse
/// requests much beyond this, and every later turn pays for the file again.
const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;

/// Reads a file to attach, shrinking a large PNG or JPEG first.
pub fn prepare(path: &Path) -> anyhow::Result<Attachment> {
    let file = shrink(Attachment::from_path(path)?);
    let size = file.bytes().len();
    if size > MAX_FILE_BYTES {
        let name = file.name.as_deref().unwrap_or("The file");
        bail!("{name} is {:.1} MB; the most that can be attached is {} MB", size as f64 / 1_048_576.0, MAX_FILE_BYTES / 1_048_576);
    }
    Ok(file)
}

/// Scales a PNG or JPEG down so its longest side is at most
/// [`MAX_IMAGE_SIDE`]. Other files, and images already small enough or
/// that cannot be decoded, are returned as they came.
pub fn shrink(file: Attachment) -> Attachment {
    let format = match file.media_type.as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        _ => return file,
    };
    let resized = (|| {
        let image = ImageReader::with_format(Cursor::new(file.bytes()), format).decode().context("not a readable image")?;
        if image.width().max(image.height()) <= MAX_IMAGE_SIDE {
            return Ok(None);
        }
        let smaller = image.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, FilterType::Triangle);
        let mut bytes = Vec::new();
        // JPEG has no transparency, so drop it rather than fail to encode.
        let encoded = if format == ImageFormat::Jpeg { smaller.to_rgb8().write_to(&mut Cursor::new(&mut bytes), format) } else { smaller.write_to(&mut Cursor::new(&mut bytes), format) };
        encoded.context("could not re-encode the image")?;
        anyhow::Ok(Some(bytes))
    })();
    match resized {
        Ok(Some(bytes)) => Attachment { name: file.name.clone(), ..Attachment::from_bytes(file.media_type.clone(), &bytes) },
        // Left alone, the provider can still judge it for itself.
        Ok(None) | Err(_) => file,
    }
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, RgbaImage};

    use super::*;

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255])));
        let mut bytes = Vec::new();
        let image = if format == ImageFormat::Jpeg { DynamicImage::ImageRgb8(image.to_rgb8()) } else { image };
        image.write_to(&mut Cursor::new(&mut bytes), format).unwrap();
        bytes
    }

    fn size_of(file: &Attachment, format: ImageFormat) -> (u32, u32) {
        let image = ImageReader::with_format(Cursor::new(file.bytes()), format).decode().unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn large_images_are_scaled_down_keeping_their_shape_and_type() {
        let png = shrink(Attachment::from_bytes("image/png", &encoded(4000, 1000, ImageFormat::Png)).named("wide.png"));
        assert_eq!(size_of(&png, ImageFormat::Png), (1568, 392));
        assert_eq!((png.media_type.as_str(), png.name.as_deref()), ("image/png", Some("wide.png")));

        let jpeg = shrink(Attachment::from_bytes("image/jpeg", &encoded(1000, 3136, ImageFormat::Jpeg)));
        assert_eq!(size_of(&jpeg, ImageFormat::Jpeg), (500, 1568));
    }

    #[test]
    fn small_images_and_other_files_are_left_exactly_as_they_were() {
        let small = Attachment::from_bytes("image/png", &encoded(800, 600, ImageFormat::Png));
        assert_eq!(shrink(small.clone()), small);
        let pdf = Attachment::from_bytes("application/pdf", b"%PDF-1.7");
        assert_eq!(shrink(pdf.clone()), pdf);
        // Called an image but not one: passed on untouched rather than lost.
        let broken = Attachment::from_bytes("image/png", b"not really a png");
        assert_eq!(shrink(broken.clone()), broken);
    }

    #[test]
    fn files_too_large_to_send_are_refused_with_their_size() {
        let dir = std::env::temp_dir().join(format!("forge-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.txt");
        std::fs::write(&big, vec![b'a'; MAX_FILE_BYTES + 1]).unwrap();
        let error = prepare(&big).unwrap_err().to_string();
        assert_eq!(error, "big.txt is 10.0 MB; the most that can be attached is 10 MB");

        let fine = dir.join("notes.txt");
        std::fs::write(&fine, "hello").unwrap();
        assert_eq!(prepare(&fine).unwrap().media_type, "text/plain");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
