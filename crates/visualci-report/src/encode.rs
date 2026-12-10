//! Encoding the images VisualCI shows (the pull request comment's, the MCP server's): PNG, or JPEG when the PNG
//! would be large.

use image::{DynamicImage, ImageFormat};

/// A PNG bigger than this goes out as JPEG instead.
const PNG_LIMIT: usize = 300_000;

/// An image as PNG, or as JPEG (quality 80) when the PNG would be large. Also the pull request comment's images.
pub fn encode(img: &DynamicImage) -> (Vec<u8>, &'static str) {
    if let Some(png) = png_within(img, PNG_LIMIT) {
        return (png, "image/png");
    }
    let mut png = std::io::Cursor::new(Vec::new());
    let png_ok = !streamable_png(img) && img.write_to(&mut png, ImageFormat::Png).is_ok();
    if png_ok && png.get_ref().len() <= PNG_LIMIT {
        return (png.into_inner(), "image/png");
    }
    let mut jpeg = std::io::Cursor::new(Vec::new());
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80);
    if rgb.write_with_encoder(encoder).is_ok() {
        return (jpeg.into_inner(), "image/jpeg");
    }
    if png.get_ref().is_empty() {
        let _ = img.write_to(&mut png, ImageFormat::Png);
    }
    (png.into_inner(), "image/png")
}

/// Whether [`png_within`] writes this image (8 bits a channel): others take the image crate's own encoder.
fn streamable_png(img: &DynamicImage) -> bool {
    matches!(
        img,
        DynamicImage::ImageRgba8(_)
            | DynamicImage::ImageRgb8(_)
            | DynamicImage::ImageLuma8(_)
            | DynamicImage::ImageLumaA8(_)
    )
}

/// The image as a PNG of at most `limit` bytes, or `None` when it's bigger (or not 8 bits a channel). Written a block
/// at a time into a buffer that refuses to pass `limit`, so a sheet that won't fit stops early instead of first
/// compressing all of itself in memory (a 1200 x 10000 sheet of busy pages is 40 MB or more as PNG).
fn png_within(img: &DynamicImage, limit: usize) -> Option<Vec<u8>> {
    use std::io::Write as _;

    struct Capped(Vec<u8>, usize);
    impl std::io::Write for Capped {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.len() + data.len() > self.1 {
                return Err(std::io::Error::other("past the PNG limit"));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let color = match img {
        DynamicImage::ImageRgba8(_) => png::ColorType::Rgba,
        DynamicImage::ImageRgb8(_) => png::ColorType::Rgb,
        DynamicImage::ImageLuma8(_) => png::ColorType::Grayscale,
        DynamicImage::ImageLumaA8(_) => png::ColorType::GrayscaleAlpha,
        _ => return None,
    };
    let mut out = Capped(Vec::new(), limit);
    {
        let mut encoder = png::Encoder::new(&mut out, img.width(), img.height());
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        let mut stream = writer.stream_writer().ok()?;
        stream.write_all(img.as_bytes()).ok()?;
        stream.finish().ok()?;
        writer.finish().ok()?;
    }
    Some(out.0)
}
