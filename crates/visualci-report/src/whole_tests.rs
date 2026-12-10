use super::*;

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A white image with a shape filled by `inside`.
fn shape(w: u32, h: u32, colour: [u8; 3], inside: impl Fn(u32, u32) -> bool) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        if inside(x, y) { Rgba([colour[0], colour[1], colour[2], 255]) } else { Rgba([255, 255, 255, 255]) }
    })
}

fn r(x: u32, y: u32, width: u32, height: u32) -> Region {
    Region { x, y, width, height }
}

#[test]
fn a_change_to_the_whole_image_shows_before_and_after_side_by_side() {
    // The story's case: a blue square that became a red circle, filling most of a small screenshot
    let square = png(&shape(200, 200, [0, 0, 255], |x, y| (20..180).contains(&x) && (20..180).contains(&y)));
    let circle = png(&shape(200, 200, [255, 0, 0], |x, y| {
        let (dx, dy) = (f64::from(x) - 100.0, f64::from(y) - 100.0);
        dx * dx + dy * dy < 85.0 * 85.0
    }));
    let (bytes, _) = render(Some(&square), Some(&circle), &[r(16, 16, 176, 176)]).expect("side by side");
    let img = visualci_core::image_hash::decode(&bytes).unwrap().to_rgba8();
    // Each half is the canvas at one scale: 312 wide, 312 tall, with the gap between
    assert_eq!(img.dimensions(), (312 * 2 + GAP, 312));
    let blue = Rgba([0, 0, 255, 255]);
    let red = Rgba([255, 0, 0, 255]);
    assert_eq!(*img.get_pixel(156, 156), blue, "the before on the left");
    assert_eq!(*img.get_pixel(312 + GAP + 156, 156), red, "the after on the right");
    assert_eq!(img.get_pixel(312 + GAP / 2, 156).0[3], 0, "a clear gap between them");
    assert!(img.pixels().all(|p| p.0 != [223, 0, 163, 255]), "no box");
    // A half-opacity grey border on each half's edge, over the white page: mid grey between them
    assert_eq!(*img.get_pixel(0, 156), Rgba([192, 192, 192, 255]));
    assert_eq!(*img.get_pixel(312 + GAP, 156), Rgba([192, 192, 192, 255]));
    assert_eq!(*img.get_pixel(311, 0), Rgba([192, 192, 192, 255]));
}

#[test]
fn only_a_change_over_half_the_image_that_did_not_move_is_a_whole_change() {
    let page = png(&RgbaImage::from_pixel(640, 2000, Rgba([255, 255, 255, 255])));
    let small = png(&RgbaImage::from_pixel(200, 200, Rgba([255, 255, 255, 255])));
    assert!(render(Some(&small), Some(&small), &[r(10, 10, 64, 32)]).is_none(), "a small change");
    assert!(render(Some(&small), Some(&small), &[r(0, 0, 200, 99)]).is_none(), "under half");
    assert!(render(Some(&page), Some(&page), &[r(0, 300, 640, 1700)]).is_none(), "content that moved");
    assert!(render(None, Some(&small), &[r(0, 0, 200, 200)]).is_none(), "no before");
    // A page so tall that, at the height allowed, it would be a sliver
    let tall = png(&RgbaImage::from_pixel(640, 20_000, Rgba([255, 255, 255, 255])));
    assert!(render(Some(&tall), Some(&tall), &[r(0, 0, 640, 20_000)]).is_none(), "too tall to show whole");
    // A new theme on a tall page changes it from the top: a whole change, not content that moved
    let (bytes, _) = render(Some(&page), Some(&page), &[r(0, 0, 640, 2000)]).expect("a new theme");
    let img = visualci_core::image_hash::decode(&bytes).unwrap();
    assert_eq!(img.height(), BOXED_MAX_HEIGHT);
}

#[test]
fn a_small_image_is_enlarged_at_most_four_times_and_a_page_that_grew_shows_bigger() {
    let tiny = png(&RgbaImage::from_pixel(40, 30, Rgba([255, 255, 255, 255])));
    let (bytes, _) = render(Some(&tiny), Some(&tiny), &[r(0, 0, 40, 30)]).unwrap();
    assert_eq!(visualci_core::image_hash::decode(&bytes).unwrap().width(), 160 * 2 + GAP);
    // The after is twice as tall: both share one scale, so the before fills half the height
    let short = png(&RgbaImage::from_pixel(300, 150, Rgba([0, 0, 255, 255])));
    let long = png(&RgbaImage::from_pixel(300, 300, Rgba([255, 0, 0, 255])));
    let (bytes, _) = render(Some(&short), Some(&long), &[r(0, 0, 300, 300)]).unwrap();
    let img = visualci_core::image_hash::decode(&bytes).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (312 * 2 + GAP, 312));
    assert_eq!(*img.get_pixel(10, 100), Rgba([0, 0, 255, 255]));
    assert_eq!(img.get_pixel(10, 200).0[3], 0, "the before ends halfway down");
}

#[test]
fn a_page_whose_width_changed_is_a_whole_change_with_no_regions() {
    // Letter to A4 at 72 dpi: laid out again, so its diff has no regions, and the comment shows both pages.
    let letter = png(&RgbaImage::from_pixel(612, 792, Rgba([255, 255, 255, 255])));
    let a4 = png(&RgbaImage::from_pixel(595, 842, Rgba([255, 255, 255, 255])));
    assert!(render(Some(&letter), Some(&a4), &[]).is_some());
    // Only taller, with no regions (none can come of it): not whole.
    let taller = png(&RgbaImage::from_pixel(612, 842, Rgba([255, 255, 255, 255])));
    assert!(render(Some(&letter), Some(&taller), &[]).is_none());
}
