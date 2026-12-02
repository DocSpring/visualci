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

/// The largest image decoded: wide enough for any screen, tall enough for a long full-page screenshot.
pub const MAX_WIDTH: u32 = 20_000;
pub const MAX_HEIGHT: u32 = 60_000;
/// The most a decoder may allocate. A small file can declare a huge image, and decoding it would exhaust the server.
pub const MAX_ALLOC: u64 = 256 * 1024 * 1024;

/// Decode an image file (PNG, JPEG, WebP) within [`MAX_WIDTH`], [`MAX_HEIGHT`] and [`MAX_ALLOC`]: anything bigger is
/// refused from its header, before it's decompressed.
pub fn decode(bytes: &[u8]) -> Result<image::DynamicImage, image::ImageError> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_WIDTH);
    limits.max_image_height = Some(MAX_HEIGHT);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    reader.decode()
}

/// Decode an image file (PNG, JPEG, WebP) and fingerprint its pixels.
pub fn fingerprint_bytes(bytes: &[u8]) -> Result<String, image::ImageError> {
    Ok(fingerprint_rgba(&decode(bytes)?.to_rgba8()))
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
        assert!(decode(&png).is_err());
        let ok = image::RgbaImage::new(100, 100);
        let mut png = Vec::new();
        ok.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        assert_eq!(decode(&png).unwrap().width(), 100);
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
