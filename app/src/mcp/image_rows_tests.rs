use super::*;
use image::{DynamicImage, ImageFormat, Rgba};

/// An RGB PNG `width` x `height`: a gradient, so a misplaced row or column shows.
fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 7) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_tall_screenshot_is_read_a_row_at_a_time() {
    // 1000 x 20,000 is 20 million pixels, past the whole-decode limit: build 6490's screenshot was 2880 x 30,366
    let bytes = png(1000, 20_000);
    let Opened::Rows(mut rows) = open(&bytes) else { panic!("decoded whole") };
    let cut = Region { x: 100, y: 15_000, width: 300, height: 200 };
    let img = scaled(&mut rows, cut, 300, 200).unwrap();
    let whole = image::load_from_memory(&bytes).unwrap().to_rgba8();
    let expected = image::imageops::crop_imm(&whole, 100, 15_000, 300, 200).to_image();
    assert_eq!(img, expected, "at full size, the cut's own pixels");
}

#[test]
fn scaling_averages_each_output_pixels_area() {
    let bytes = png(1000, 20_000);
    let Opened::Rows(mut rows) = open(&bytes) else { panic!("decoded whole") };
    let img = scaled(&mut rows, Region { x: 0, y: 0, width: 1000, height: 20_000 }, 100, 2000).unwrap();
    assert_eq!(img.dimensions(), (100, 2000));
    // Output (3, 7) averages x 30..40 and y 70..80: red is x % 251, green y % 241
    let Rgba([r, g, _, a]) = *img.get_pixel(3, 7);
    assert_eq!((r, g, a), (35, 75, 255));
}

#[test]
fn a_full_size_crop_is_written_a_row_at_a_time() {
    let bytes = png(1000, 20_000);
    let Opened::Rows(mut rows) = open(&bytes) else { panic!("decoded whole") };
    let cut = Region { x: 10, y: 19_900, width: 50, height: 100 };
    let out = image::load_from_memory(&cut_png(&mut rows, cut).unwrap()).unwrap();
    let whole = image::load_from_memory(&bytes).unwrap();
    assert_eq!(out.to_rgba8(), whole.crop_imm(10, 19_900, 50, 100).to_rgba8());
}

#[test]
fn a_large_image_that_cant_stream_is_refused_and_a_small_one_decodes_whole() {
    // A JPEG can't be read a row at a time
    let img = DynamicImage::ImageRgb8(image::RgbImage::new(1000, 17_000));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    img.write_to(&mut jpeg, ImageFormat::Jpeg).unwrap();
    assert!(matches!(open(jpeg.get_ref()), Opened::TooLarge(1000, 17_000)));
    assert!(matches!(open(&png(100, 100)), Opened::Whole(_)));
    assert!(matches!(open(b"not an image"), Opened::NotImage));
}
