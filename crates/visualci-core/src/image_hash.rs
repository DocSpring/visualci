//! Image fingerprints: a hash of the decoded pixels, not the file, so two encoders writing the same pixels (or the
//! same PNG with different compression) match.

use image::RgbaImage;

pub const ALGORITHM: &str = "vci-img-1";

/// Fingerprint decoded RGBA pixels.
pub fn fingerprint_rgba(image: &RgbaImage) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(ALGORITHM.as_bytes());
    h.update(image.width().to_le_bytes());
    h.update(image.height().to_le_bytes());
    h.update(image.as_raw());
    hex::encode(h.finalize())
}

/// The widest image decoded: JPEG's own limit. A row is read and held whole, so this bounds a row's memory (a PNG can
/// declare a billion pixels in one row). No height limit: [`MAX_PIXELS`] bounds an image's cost, so a phone's full-page
/// screenshot 375 x 71,067 (26.6 million pixels) is fine, and a one-line music score 24,000 wide and 500 tall. A JPEG
/// or WebP header can't declare more than its format's own limit (65,535 and 16,383 a side).
pub const MAX_WIDTH: u32 = 65_535;
/// The most a decoder may allocate. A small file can declare a huge image, and decoding it would exhaust the server.
pub const MAX_ALLOC: u64 = 256 * 1024 * 1024;
/// The most pixels decoded: [`MAX_ALLOC`] at 3 bytes a pixel, about 89.5 million, which is what the decoder's
/// allocation limit let through for an 8-bit RGB image before this limit existed (a 1440 x 55,000 full-page
/// screenshot is 79 million), so no colour image that was compared before is refused now. An 8-bit greyscale image
/// could go to about 268 million before; past 89.5 million it's refused now. What the comparisons and thumbnails cost
/// is bounded by this, not by either side. An RGBA, CMYK or 16-bit image past [`MAX_ALLOC`] decoded is still refused
/// by the decoder.
pub const MAX_PIXELS: u64 = MAX_ALLOC / 3;
/// The largest area two images are compared on (the larger of each side): what the old 20,000 x 60,000 sides allowed.
/// A comparison streams rows, so this bounds its time and its overlay's size, not its memory.
pub const MAX_COMPARE_PIXELS: u64 = 20_000 * 60_000;

/// Whether an image this size is decoded: within [`MAX_WIDTH`] and [`MAX_PIXELS`].
pub fn size_allowed(width: u32, height: u32) -> bool {
    width <= MAX_WIDTH && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

/// Why an image file was refused, for a person: the decoder's own error, or for one over the limits, its size and
/// the limit it passed (the decoder's "Image size exceeds limit" and "Memory limit exceeded" name neither).
pub fn describe_error(bytes: &[u8], error: &image::ImageError) -> String {
    match (error, dimensions(bytes)) {
        (image::ImageError::Limits(_), Some((w, h))) => size_refusal(w, h).unwrap_or_else(|| {
            format!(
                "{w}x{h} pixels takes more than {} MiB to decode at its colour depth (16-bit, transparency or CMYK)",
                MAX_ALLOC / 1024 / 1024
            )
        }),
        _ => error.to_string(),
    }
}

/// An image file's width and height, from its header.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()
}

/// Why an image this size isn't decoded, or `None` when it is ([`size_allowed`]).
pub fn size_refusal(width: u32, height: u32) -> Option<String> {
    let millions = |n: u64| format!("{:.1}", n as f64 / 1e6);
    if width > MAX_WIDTH {
        Some(format!("{width}x{height} pixels: an image may be at most {MAX_WIDTH} pixels wide"))
    } else if u64::from(width) * u64::from(height) > MAX_PIXELS {
        Some(format!(
            "{width}x{height} pixels ({} million): an image may have at most {} million",
            millions(u64::from(width) * u64::from(height)),
            millions(MAX_PIXELS)
        ))
    } else {
        None
    }
}

/// Decode an image file (PNG, JPEG, WebP) within [`MAX_WIDTH`], [`MAX_PIXELS`] and [`MAX_ALLOC`]:
/// anything bigger is refused from its header, before it's decompressed.
pub fn decode(bytes: &[u8]) -> Result<image::DynamicImage, image::ImageError> {
    let reader = || image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format();
    let (width, height) = reader()?.into_dimensions()?;
    if !size_allowed(width, height) {
        return Err(too_big());
    }
    let mut reader = reader()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_WIDTH);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    reader.decode()
}

/// The decoder's own error for an image over its limits, so callers see one kind of error for both.
fn too_big() -> image::ImageError {
    image::ImageError::Limits(image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError))
}

/// Decode an image file (PNG, JPEG, WebP) and fingerprint its pixels.
pub fn fingerprint_bytes(bytes: &[u8]) -> Result<String, image::ImageError> {
    Ok(info(bytes)?.fingerprint)
}

/// What [`info`] reads from an image file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// The same as [`fingerprint_rgba`] of its decoded pixels.
    pub fingerprint: String,
    pub width: u32,
    pub height: u32,
    /// Its average colour and small copy, for what shows before it loads.
    pub preview: crate::image_preview::Preview,
}

/// An image file's pixel fingerprint, size and preview, read a row at a time ([`Rows`]): a tall screenshot costs a few
/// rows of memory, not the whole image.
pub fn info(bytes: &[u8]) -> Result<Info, image::ImageError> {
    use crate::image_preview::{Preview, Previewer};
    use sha2::{Digest, Sha256};
    let read = |rows: &mut Rows<'_>| -> Result<(String, Preview), RowsFailed> {
        let mut h = Sha256::new();
        let mut preview = Previewer::new(rows.width(), rows.height());
        h.update(ALGORITHM.as_bytes());
        h.update(rows.width().to_le_bytes());
        h.update(rows.height().to_le_bytes());
        for _ in 0..rows.height() {
            let row = rows.next_row()?;
            h.update(row);
            preview.row(row);
        }
        rows.finish()?;
        Ok((hex::encode(h.finalize()), preview.finish()))
    };
    // A file that won't stream is decoded whole by `Rows::open`.
    let whole = (!Rows::streams(bytes)).then(lock_whole_decodes);
    let mut rows = Rows::open(bytes)?;
    let (width, height) = (rows.width(), rows.height());
    let (fingerprint, preview) = match read(&mut rows) {
        Ok(read) => read,
        // A file the streaming decoder gave up on part-way: decoded whole, as before, for the decoder's own answer.
        Err(RowsFailed) => {
            drop(rows);
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            read(&mut Rows::decoded(bytes)?).map_err(|_| unreachable_rows())?
        }
    };
    Ok(Info { fingerprint, width, height, preview })
}

/// One decode of a whole image at a time in the process: the files [`Rows`] can't read a row at a time (JPEG, WebP,
/// 16-bit or interlaced PNG) take their full size in memory (a 2880x14000 page is 160 MB as RGBA), and several at once
/// could pass the worker's memory limit (VISUALCI-PROD-SERVER-6). Its users take it, for the whole of their work on the
/// image, before opening a file that won't stream (`!`[`Rows::streams`]), before decoding whole a file the streaming
/// decoder gave up on, and before decoding an image whole on purpose (the PR comment's overlay). Not reentrant: take it
/// once.
pub static WHOLE_DECODES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Take [`WHOLE_DECODES`] (a panic while holding it doesn't stop the next decode).
pub fn lock_whole_decodes() -> std::sync::MutexGuard<'static, ()> {
    WHOLE_DECODES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The streaming decoder failed part-way through a file: decode it whole instead ([`Rows::decoded`]), which gives the
/// image crate's own answer (its pixels, or its error).
#[derive(Debug)]
pub struct RowsFailed;

fn unreachable_rows() -> image::ImageError {
    image::ImageError::IoError(std::io::Error::other("a decoded image's rows failed"))
}

/// An image file's pixels as RGBA rows, top to bottom. A PNG of 8 bits a channel, not interlaced (any screenshot a
/// browser takes) is decoded a row at a time, holding one row; anything else is decoded whole ([`decode`]) and handed
/// out a row at a time. Either way the rows are exactly `decode(bytes)?.to_rgba8()`'s, and a file [`decode`] refuses
/// (too large, not an image) is refused with its error.
pub struct Rows<'a> {
    width: u32,
    height: u32,
    source: Source<'a>,
}

enum Source<'a> {
    Png { reader: Box<png::Reader<std::io::Cursor<&'a [u8]>>>, color: png::ColorType, row: Vec<u8> },
    Whole { image: RgbaImage, next: u32 },
}

impl<'a> Rows<'a> {
    /// Read `bytes` a row at a time when it's a PNG that allows it, else decode it whole.
    pub fn open(bytes: &'a [u8]) -> Result<Self, image::ImageError> {
        match Self::png(bytes) {
            Some(rows) => Ok(rows),
            None => Self::decoded(bytes),
        }
    }

    /// Whether [`Rows::open`] reads `bytes` a row at a time (from its header): if not, it decodes the whole image.
    pub fn streams(bytes: &[u8]) -> bool {
        Rows::png(bytes).is_some()
    }

    /// Decode the whole image ([`decode`]) and hand it out a row at a time.
    pub fn decoded(bytes: &[u8]) -> Result<Rows<'static>, image::ImageError> {
        let image = decode(bytes)?.into_rgba8();
        Ok(Rows { width: image.width(), height: image.height(), source: Source::Whole { image, next: 0 } })
    }

    /// A PNG the streaming decoder reads exactly as [`decode`] would: 8 bits a channel once expanded (palettes, low bit
    /// depths and transparency chunks expand, as the image crate's decoder asks), not interlaced, not animated, and
    /// within [`decode`]'s limits. `None` for anything else, which [`Rows::decoded`] decodes (or refuses) as before.
    fn png(bytes: &'a [u8]) -> Option<Self> {
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        let limit = usize::try_from(MAX_ALLOC).unwrap_or(usize::MAX);
        let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: limit });
        decoder.set_transformations(png::Transformations::EXPAND);
        let reader = decoder.read_info().ok()?;
        let info = reader.info();
        let (width, height) = (info.width, info.height);
        if info.interlaced || info.animation_control.is_some() || !size_allowed(width, height) {
            return None;
        }
        let (color, depth) = reader.output_color_type();
        if depth != png::BitDepth::Eight {
            return None;
        }
        let channels: u64 = match color {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => return None,
        };
        // The image crate refuses an image whose decoded pixels pass its allocation limit: so does this.
        if u64::from(width) * u64::from(height) * channels > MAX_ALLOC {
            return None;
        }
        let row = vec![0; width as usize * 4];
        Some(Rows { width, height, source: Source::Png { reader: Box::new(reader), color, row } })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// After the last row: read the rest of the image data, as the whole-image decoder does, so a file it refuses
    /// (one cut short after its last row, say) fails here too.
    pub fn finish(&mut self) -> Result<(), RowsFailed> {
        match &mut self.source {
            Source::Whole { .. } => Ok(()),
            Source::Png { reader, .. } => match reader.next_row() {
                Ok(None) => Ok(()),
                _ => Err(RowsFailed),
            },
        }
    }

    /// The next row's RGBA pixels (`width * 4` bytes). Call it at most `height` times, then [`Rows::finish`].
    pub fn next_row(&mut self) -> Result<&[u8], RowsFailed> {
        let width = self.width as usize;
        match &mut self.source {
            Source::Whole { image, next } => {
                let start = *next as usize * width * 4;
                *next += 1;
                image.as_raw().get(start..start + width * 4).ok_or(RowsFailed)
            }
            Source::Png { reader, color, row } => {
                let data = reader.next_row().map_err(|_| RowsFailed)?.ok_or(RowsFailed)?.data();
                let out = row.as_chunks_mut::<4>().0.iter_mut();
                match color {
                    png::ColorType::Grayscale if data.len() >= width => {
                        for (o, &l) in out.zip(data) {
                            *o = [l, l, l, 255];
                        }
                    }
                    png::ColorType::GrayscaleAlpha if data.len() >= width * 2 => {
                        for (o, &[l, a]) in out.zip(data.as_chunks::<2>().0) {
                            *o = [l, l, l, a];
                        }
                    }
                    png::ColorType::Rgb if data.len() >= width * 3 => {
                        for (o, &[r, g, b]) in out.zip(data.as_chunks::<3>().0) {
                            *o = [r, g, b, 255];
                        }
                    }
                    png::ColorType::Rgba if data.len() >= width * 4 => row.copy_from_slice(&data[..width * 4]),
                    _ => return Err(RowsFailed),
                }
                Ok(row)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};
    use std::io::Cursor;

    #[test]
    fn an_image_too_large_to_decode_safely_is_refused() {
        let wide = image::RgbaImage::new(MAX_WIDTH + 1, 1);
        let mut png = Vec::new();
        wide.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        let e = info(&png).unwrap_err();
        assert_eq!(describe_error(&png, &e), "65536x1 pixels: an image may be at most 65535 pixels wide");
        let ok = image::RgbaImage::new(100, 100);
        let mut png = Vec::new();
        ok.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert_eq!(decode(&png).unwrap().width(), 100);
    }

    /// A one-colour 1-bit grey PNG this size, written a row at a time (small however many pixels it has).
    fn blank_png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(png::ColorType::Grayscale);
            e.set_depth(png::BitDepth::One);
            let mut writer = e.write_header().unwrap();
            let mut stream = writer.stream_writer().unwrap();
            let row = vec![0u8; w.div_ceil(8) as usize];
            for _ in 0..h {
                std::io::Write::write_all(&mut stream, &row).unwrap();
            }
            stream.finish().unwrap();
        }
        out
    }

    #[test]
    fn a_wide_image_is_decoded_within_the_pixel_limit_not_a_side_limit() {
        // A one-line music score (alphaTab): 24,000 x 500 is 12 million pixels, far inside MAX_PIXELS.
        let mut score = image::RgbaImage::from_pixel(24_000, 500, Rgba([255, 255, 255, 255]));
        for x in (0..24_000).step_by(97) {
            score.put_pixel(x, 250, Rgba([0, 0, 0, 255]));
        }
        let mut png = Vec::new();
        score.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert!(Rows::streams(&png), "read a row at a time");
        let Info { fingerprint, width: w, height: h, preview } = info(&png).unwrap();
        assert_eq!((w, h), (24_000, 500));
        assert_eq!((preview.width, preview.height), (100, 2), "a preview fits in 100 x 100");
        let whole = decode(&png).unwrap().into_rgba8();
        assert_eq!(fingerprint, fingerprint_rgba(&whole), "the same pixels streamed or decoded whole");

        // Past the pixel limit, however it's shaped: 10,000 x 10,000 is 100 million.
        let big = blank_png(10_000, 10_000);
        assert!(!Rows::streams(&big));
        let e = info(&big).unwrap_err();
        assert_eq!(
            describe_error(&big, &e),
            "10000x10000 pixels (100.0 million): an image may have at most 89.5 million"
        );
        assert!(!size_allowed(10_000, 10_000) && size_allowed(24_000, 500) && size_allowed(1_000, 65_535));
        // A tall RGB full-page screenshot that was compared before this limit still is: 1440 x 55,000 is 79 million.
        assert!(size_allowed(1_440, 55_000));
        // A phone's full-page screenshot: taller than JPEG allows, far inside the pixel limit (user:20's build 151).
        assert!(size_allowed(375, 71_067) && size_allowed(1, 89_000_000) && !size_allowed(65_536, 1));
        // Within the size limits, the decoder's own memory refusal (an RGBA or 16-bit image past MAX_ALLOC) is said as
        // that, not blamed on the pixel count.
        let mut png = Vec::new();
        image::RgbaImage::new(30, 20).write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert_eq!(
            describe_error(&png, &too_big()),
            "30x20 pixels takes more than 256 MiB to decode at its colour depth (16-bit, transparency or CMYK)"
        );
    }

    /// A PNG written by the png crate itself, for the colour types and depths the image crate doesn't write.
    fn raw_png(
        w: u32,
        h: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        data: &[u8],
        extra: impl Fn(&mut png::Encoder<'_, &mut Vec<u8>>),
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(color);
            e.set_depth(depth);
            extra(&mut e);
            e.write_header().unwrap().write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn rows_are_the_decoded_pixels_for_every_kind_of_png() {
        use png::{BitDepth, ColorType};
        let (w, h) = (7u32, 5u32);
        let bytes = |n: usize| (0..w as usize * h as usize * n).map(|i| (i * 37 % 251) as u8).collect::<Vec<u8>>();
        let none = |_: &mut png::Encoder<'_, &mut Vec<u8>>| {};
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("gray", raw_png(w, h, ColorType::Grayscale, BitDepth::Eight, &bytes(1), none), true),
            ("gray+alpha", raw_png(w, h, ColorType::GrayscaleAlpha, BitDepth::Eight, &bytes(2), none), true),
            ("rgb", raw_png(w, h, ColorType::Rgb, BitDepth::Eight, &bytes(3), none), true),
            ("rgba", raw_png(w, h, ColorType::Rgba, BitDepth::Eight, &bytes(4), none), true),
            (
                "rgb+trns",
                raw_png(w, h, ColorType::Rgb, BitDepth::Eight, &bytes(3), |e| e.set_trns(vec![0, 37, 0, 74, 0, 111])),
                true,
            ),
            ("gray 1-bit", raw_png(w, h, ColorType::Grayscale, BitDepth::One, &[0b1010_1100; 5], none), true),
            (
                "palette+trns",
                raw_png(
                    w,
                    h,
                    ColorType::Indexed,
                    BitDepth::Eight,
                    &bytes(1).iter().map(|b| b % 4).collect::<Vec<_>>(),
                    |e| {
                        e.set_palette(vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 20, 30]);
                        e.set_trns(vec![255, 128, 0]);
                    },
                ),
                true,
            ),
            ("rgb 16-bit", raw_png(w, h, ColorType::Rgb, BitDepth::Sixteen, &bytes(6), none), false),
        ];
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba([10, 200, 30, 255])))
            .to_rgb8()
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();
        let cases = cases.into_iter().chain([("jpeg", jpeg, false)]);
        for (name, file, streams) in cases {
            let want = decode(&file).unwrap().to_rgba8();
            assert_eq!(Rows::streams(&file), streams, "{name}");
            let mut rows = Rows::open(&file).unwrap();
            assert_eq!((rows.width(), rows.height()), want.dimensions(), "{name}");
            let mut got = Vec::new();
            for _ in 0..rows.height() {
                got.extend_from_slice(rows.next_row().unwrap());
            }
            assert_eq!(got, want.as_raw().as_slice(), "{name}");
            let got = info(&file).unwrap();
            assert_eq!((got.fingerprint, got.width, got.height), (fingerprint_rgba(&want), w, h), "{name}");
        }
    }

    #[test]
    fn a_file_the_streaming_decoder_refuses_gets_the_decoders_answer() {
        let mut png = Vec::new();
        RgbaImage::from_pixel(40, 40, Rgba([1, 2, 3, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        // Cut short in its image data, and after it (no IEND): refused alike.
        for cut in [30, 12] {
            let cut = &png[..png.len() - cut];
            assert_eq!(info(cut).unwrap_err().to_string(), decode(cut).unwrap_err().to_string());
        }
        let wide = RgbaImage::new(MAX_WIDTH + 1, 1);
        let mut png = Vec::new();
        wide.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert!(!Rows::streams(&png));
        assert_eq!(info(&png).unwrap_err().to_string(), decode(&png).unwrap_err().to_string());
    }

    #[test]
    fn same_pixels_same_fingerprint_whatever_the_encoding() {
        let mut img = RgbaImage::from_pixel(10, 10, Rgba([255, 255, 255, 255]));
        img.put_pixel(3, 3, Rgba([0, 0, 0, 255]));
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert_eq!(fingerprint_bytes(&png).unwrap(), fingerprint_rgba(&img));

        let mut other = img.clone();
        other.put_pixel(4, 4, Rgba([0, 0, 0, 255]));
        assert_ne!(fingerprint_rgba(&other), fingerprint_rgba(&img));
    }
}
