use image::{Rgba, RgbaImage};

use crate::diff::{DiffOptions, DiffResult, diff, diff_files};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/faint/{name}.png", env!("CARGO_MANIFEST_DIR"))).expect("the fixture")
}

/// The fixture pair diffed from its files, and the same pair read a row at a time, which must agree.
fn pair(name: &str, options: DiffOptions) -> DiffResult {
    let (base, head) = (fixture(&format!("{name}-base")), fixture(&format!("{name}-head")));
    let mask = crate::config::ImageMask::default();
    let (whole, overlay) = diff_files(&base, &head, options, &mask).expect("a diff");
    let (streamed, streamed_overlay) =
        crate::diff::tests::stream_only(|| diff_files(&base, &head, options, &mask).expect("a diff"));
    assert_eq!(serde_json::to_value(&whole).unwrap(), serde_json::to_value(&streamed).unwrap(), "{name}");
    assert!(overlay == streamed_overlay, "{name}: the overlays differ");
    whole
}

const OPTIONS: [DiffOptions; 2] = [DiffOptions::SCREENSHOT, DiffOptions::BROWSER];

#[test]
fn a_fill_that_changed_faintly_everywhere_is_a_change() {
    // docspring/fleetlayer build 2798, android/needs-you-question-dark: two text boxes' fills went from one dark grey
    // to a slightly different one, under both thresholds at every pixel
    for options in OPTIONS {
        let r = pair("fill", options);
        assert_eq!(r.faint.len(), 2, "{options:?}: {:?}", r.faint);
        let area = r.faint[0];
        assert!(r.faint.iter().all(|a| a.width >= 900 && a.height >= 96), "{:?}", r.faint);
        assert!(r.changed_pixels > 100_000, "{options:?}: {}", r.changed_pixels);
        assert!(r.regions.iter().any(|g| g.width >= 900), "a region around the box: {:?}", r.regions);
        assert!(r.fingerprint.is_some());
        assert_eq!(crate::faint::describe(&r.faint).as_deref(), Some("faint changes across 2 areas"));
        assert_eq!(
            crate::faint::describe(&[area]),
            Some(format!("a faint change across {} × {} px", area.width, area.height))
        );
    }
}

#[test]
fn anti_aliasing_and_thin_noise_still_pass() {
    // The I-9 page's glyph edges, and docspring/docspring's calendar: a 1 px line differing down 362 rows
    for name in ["glyph", "line"] {
        for options in OPTIONS {
            let r = pair(name, options);
            assert_eq!((r.changed_pixels, r.faint.len()), (0, 0), "{name} at {options:?}");
        }
    }
}

/// White, with a `w` × `h` block of grey `grey` at (16, 16), on the 16 px tile grid.
fn block(w: u32, h: u32, grey: u8) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(128, 128, Rgba([255, 255, 255, 255]));
    for y in 16..16 + h {
        for x in 16..16 + w {
            img.put_pixel(x, y, Rgba([grey, grey, grey, 255]));
        }
    }
    img
}

#[test]
fn only_a_solid_block_of_at_least_four_tiles_counts() {
    // 6 grey levels: under 0.05 (about 13), over the floor (about 4)
    let base = RgbaImage::from_pixel(128, 128, Rgba([255, 255, 255, 255]));
    let options = DiffOptions::SCREENSHOT;
    // Three tiles in a row are left to the threshold; four touching tiles are an area, and all its pixels count
    let (three, _) = diff(&base, &block(48, 16, 249), options);
    assert_eq!((three.changed_pixels, three.faint.len()), (0, 0));
    let (four, _) = diff(&base, &block(32, 32, 249), options);
    assert_eq!(four.faint, vec![crate::diff::Region { x: 16, y: 16, width: 32, height: 32 }]);
    assert_eq!(four.changed_pixels, 32 * 32);
    // Under the floor (2 levels), a solid block is dithering, not a change
    let (dither, _) = diff(&base, &block(96, 96, 253), options);
    assert_eq!((dither.changed_pixels, dither.faint.len()), (0, 0));
    // Exact comparison has no faint areas: every differing pixel already counts
    let (exact, _) = diff(&base, &block(32, 32, 249), DiffOptions::EXACT);
    assert!(exact.faint.is_empty() && exact.changed_pixels == 32 * 32);
}

/// White, `height` tall, with grey bars of different widths, 12 px apart from `top` (each bar 8 px), and the faint
/// block's square at (16, 16) in grey `grey`.
fn bars(height: u32, top: u32, grey: u8) -> RgbaImage {
    let mut img = block(32, 32, grey);
    img = image::imageops::crop_imm(&img, 0, 0, 128, 64).to_image();
    let mut page = RgbaImage::from_pixel(128, height, Rgba([255, 255, 255, 255]));
    image::imageops::replace(&mut page, &img, 0, 0);
    for n in 0..4u32 {
        let y = top + n * 12;
        for yy in y..y + 8 {
            for xx in 8..8 + 30 + n * 23 {
                page.put_pixel(xx, yy, Rgba([60, 60, 60 + u8::try_from(n * 20).unwrap(), 255]));
            }
        }
    }
    page
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("a PNG");
    out
}

#[test]
fn a_block_that_moved_past_the_baselines_end_beside_a_faint_area() {
    // VISUALCI-PROD-SERVER-M: the head grew and its lines moved down past the baseline's last row, compared with the
    // rows they came from, while a faint area was elsewhere: looking those rows up in the faint tiles (sized to the
    // rows both images have) ran off the end
    let base = bars(112, 64, 255);
    let head = bars(144, 96, 249);
    let options = DiffOptions::SCREENSHOT;
    let (r, _) = diff(&base, &head, options);
    assert!(!r.faint.is_empty(), "the faint square: {r:?}");
    assert!(r.moved.iter().any(|m| m.y + m.height > 112), "lines moved past the baseline's end: {:?}", r.moved);
    let mask = crate::config::ImageMask::default();
    let (streamed, _) =
        crate::diff::tests::stream_only(|| diff_files(&png(&base), &png(&head), options, &mask).expect("a diff"));
    assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::to_value(&streamed).unwrap());
}
