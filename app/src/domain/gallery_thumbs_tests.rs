//! Tests for `gallery_thumbs`, kept beside it to keep that file under its length cap.

use super::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_wide_screenshot_becomes_a_640_px_webp_with_its_aspect_ratio() {
    let (webp, w, h) = make(&png(1440, 999)).unwrap().unwrap();
    assert_eq!((w, h), (640, 444));
    assert_eq!(image::guess_format(&webp).unwrap(), image::ImageFormat::WebP);
    let decoded = image::load_from_memory(&webp).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (640, 444));
}

#[test]
fn a_very_wide_or_tall_image_is_cropped_from_its_top_left_to_4_to_1() {
    assert_eq!(shown_area(1440, 999), (1440, 999), "an ordinary shot is shown whole");
    assert_eq!(shown_area(24_000, 500), (2_000, 500));
    assert_eq!(shown_area(700, 18_000), (700, 2_800));
    assert_eq!(shown_area(1, 1_000), (1, 4));
    // A one-line music score (alphaTab), 24,000 x 500: its first 2,000 pixels, not a 640 x 13 sliver of all of it,
    // 400 px tall so a gallery card filled with it stays sharp.
    let (webp, w, h) = make(&png(24_000, 500)).unwrap().unwrap();
    assert_eq!((w, h), (1_600, 400));
    let decoded = image::load_from_memory(&webp).unwrap().to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (1_600, 400));
    // png() colours each pixel's red by its own x (mod 256). Thumbnail pixel 40 covers source x 50 to 51 of the first
    // 2,000 (red about 50), where all 24,000 squeezed in would put x 600 to 614 there (red about 95).
    let small = scale(&png(24_000, 500)).unwrap().unwrap();
    let red = small.rgba[40 * 4];
    assert!((49..=52).contains(&red), "red {red}");
    // A crop shorter than 400 px keeps its own height; one 640 px wide or narrower keeps its own size.
    let small = scale(&png(24_000, 300)).unwrap().unwrap();
    assert_eq!((small.width, small.height), (1_200, 300));
    let small = scale(&png(3_000, 100)).unwrap().unwrap();
    assert_eq!((small.width, small.height), (400, 100));
    // An image just wide enough to be shown whole isn't cropped, so it's 640 wide as before.
    let small = scale(&png(2_000, 500)).unwrap().unwrap();
    assert_eq!((small.width, small.height), (640, 160));
    // A page too tall for a whole-page WebP (WebP's limit is 16,383 high) gets one of its top.
    let small = scale(&png(700, 18_000)).unwrap().unwrap();
    assert_eq!((small.width, small.height, small.narrow), (640, 2_560, false));
}

/// A phone-like shot: rows of text-like noise on a plain background, which PNG keeps losslessly and WebP doesn't.
fn busy_png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let ink = (y / 12) % 3 != 2 && (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 7 < 3;
        if ink { image::Rgb([30, 30, (x % 64) as u8]) } else { image::Rgb([250, 250, 250]) }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_narrow_screenshot_becomes_a_webp_at_its_own_size_when_that_saves_enough() {
    let png = busy_png(390, 2000);
    let (webp, w, h) = make(&png).unwrap().unwrap();
    assert_eq!((w, h), (390, 2000));
    assert_eq!(image::guess_format(&webp).unwrap(), image::ImageFormat::WebP);
    assert!(webp.len() * 4 <= png.len() * 3, "{} of {} bytes", webp.len(), png.len());
    let (_, w, h) = make(&busy_png(640, 900)).unwrap().unwrap();
    assert_eq!((w, h), (640, 900), "640 px wide is narrow: kept at its size");
}

#[test]
fn a_narrow_screenshot_a_webp_saves_little_on_has_none() {
    // A small PNG is small enough as it is, even when a WebP would be smaller.
    let small = png(390, 844);
    assert!(small.len() < MIN_BYTES, "{}", small.len());
    assert!(make(&small).unwrap().is_none());
    // One a WebP saves too little on: more than three quarters of the original's bytes.
    assert!(worth(75, 100) && !worth(76, 100));
    // Already a lossy WebP: a second lossy copy would only look worse.
    let (webp, _, _) = make(&busy_png(390, 1200)).unwrap().unwrap();
    assert!(make(&webp).unwrap().is_none());
    // A wide one still gets its 640 px thumbnail.
    let wide = image::load_from_memory(&busy_png(1440, 900)).unwrap().to_rgba8();
    let wide = webp::Encoder::from_rgba(wide.as_raw(), 1440, 900).encode_simple(false, QUALITY).unwrap().to_vec();
    assert_eq!(make(&wide).unwrap().map(|(_, w, h)| (w, h)), Some((640, 400)));
    assert!(make(b"not an image").is_err());
}

#[test]
fn each_thumbnail_pixel_is_the_average_of_the_area_it_covers() {
    // 1280 x 4 to 640 x 2: each thumbnail pixel averages a 2 x 2 block exactly.
    let img = image::RgbaImage::from_fn(1280, 4, |x, y| image::Rgba([(x % 2 * 100) as u8, (y % 2 * 50) as u8, 7, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let mut rows = visualci_core::image_hash::Rows::open(&png).unwrap();
    let out = area_scale(&mut rows, (1280, 4), 640, 2).unwrap();
    assert_eq!(out.len(), 640 * 2 * 4);
    assert!(out.chunks(4).all(|p| p == [50, 25, 7, 255]), "{:?}", &out[..8]);

    // A fractional scale (1440 to 640) keeps a gradient's values where they were, within a step.
    let img = image::RgbaImage::from_fn(1440, 900, |x, y| {
        image::Rgba([(x * 255 / 1439) as u8, (y * 255 / 899) as u8, 0, 255])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let mut rows = visualci_core::image_hash::Rows::open(&png).unwrap();
    let out = area_scale(&mut rows, (1440, 900), 640, 400).unwrap();
    let reference = image::imageops::thumbnail(&img, 640, 400);
    let worst = out.iter().zip(reference.as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst <= 2, "differs from the image crate's area average by {worst}");
}

#[test]
fn a_jpeg_is_decoded_whole_and_one_too_big_for_that_has_none() {
    let img = image::RgbImage::from_pixel(1440, 900, image::Rgb([10, 20, 30]));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    img.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let (_, w, h) = make(&jpeg.into_inner()).unwrap().unwrap();
    assert_eq!((w, h), (640, 400));

    let big = image::RgbImage::new(1600, 10_001);
    let mut jpeg = std::io::Cursor::new(Vec::new());
    big.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    assert!(u64::from(big.width()) * u64::from(big.height()) > MAX_WHOLE_PIXELS);
    assert!(make(&jpeg.into_inner()).unwrap().is_none());
}

#[test]
fn a_shot_too_tall_for_webp_gets_its_top_or_none_instead_of_panicking() {
    // 700 x 18,000: scaled whole it would be 640 x 16,457, past WebP's 16,383; cropped to 1:4 it's 640 x 2,560.
    let (_, w, h) = make(&png(700, 18_000)).unwrap().unwrap();
    assert_eq!((w, h), (640, 2_560));
    // A narrow one is copied whole or not at all: 390 x 17,000 is past WebP's height.
    assert!(make(&busy_png(390, 17_000)).unwrap().is_none());
}

/// A gallery thumbnail waits while MCP's image work holds the process's one permit ([`crate::image_work`]): it
/// doesn't even download its screenshot until the permit is free, so the two never hold whole decodes at once.
#[tokio::test]
async fn a_thumbnail_waits_for_other_image_work() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let held = crate::image_work::permit("scale an image").await.unwrap();
    let fetched = Arc::new(AtomicBool::new(false));
    let f = fetched.clone();
    let made = tokio::spawn(fetch_and_make(async move {
        f.store(true, Ordering::SeqCst);
        Ok(png(64, 64))
    }));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!fetched.load(Ordering::SeqCst), "it downloaded while other image work held the permit");
    drop(held);
    assert!(made.await.unwrap().unwrap().is_ok());
    assert!(fetched.load(Ordering::SeqCst));
}
