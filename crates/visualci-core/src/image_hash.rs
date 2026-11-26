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

/// Decode an image file (PNG, JPEG, WebP) and fingerprint its pixels.
pub fn fingerprint_bytes(bytes: &[u8]) -> Result<String, image::ImageError> {
    Ok(fingerprint_rgba(&image::load_from_memory(bytes)?.to_rgba8()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};
    use std::io::Cursor;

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
