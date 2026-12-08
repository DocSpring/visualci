use super::*;

fn r(x: u32, y: u32, width: u32, height: u32) -> Region {
    Region { x, y, width, height }
}

#[test]
fn a_big_region_is_cut_to_where_its_changes_begin() {
    // A page-wide region (content that moved) whose first change is a line of text in the middle
    let mut overlay = RgbaImage::from_pixel(1440, 2000, Rgba([240, 240, 240, 255]));
    for y in 300..316 {
        for x in 300..900 {
            overlay.put_pixel(x, y, CHANGED);
        }
    }
    for y in 600..1900 {
        overlay.put_pixel(100, y, CHANGED);
    }
    assert_eq!(changed_start(&overlay, r(0, 288, 1440, 1700)), r(300, 300, 600, 16));
    let area = closeup_area(changed_start(&overlay, r(0, 288, 1440, 1700)), 1440, 2000);
    assert_eq!((area.x, area.width), (300 - 32, 320), "from just before the first changed line");
    // A later line further left doesn't move the start away from the first change
    let mut later = RgbaImage::from_pixel(1440, 2000, Rgba([240, 240, 240, 255]));
    for (x0, x1, y0) in [(900, 1000, 300), (100, 400, 420)] {
        for y in y0..y0 + 16 {
            for x in x0..x1 {
                later.put_pixel(x, y, CHANGED);
            }
        }
    }
    let start = changed_start(&later, r(0, 288, 1440, 1700));
    assert_eq!((start.x, start.y), (900, 300));
    // A region that fits, or one with nothing marked, is kept
    assert_eq!(changed_start(&overlay, r(10, 10, 64, 32)), r(10, 10, 64, 32));
    assert_eq!(changed_start(&overlay, r(1000, 0, 400, 200)), r(1000, 0, 400, 200));
}

#[test]
fn near_regions_share_a_box_and_far_ones_dont() {
    let groups = clusters(&[r(0, 0, 16, 16), r(40, 0, 16, 16), r(500, 500, 64, 64)], 32);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0], r(500, 500, 64, 64), "largest first");
    assert_eq!(groups[1], r(0, 0, 56, 16));
    // A chain merges all the way along
    assert_eq!(clusters(&[r(0, 0, 16, 16), r(40, 0, 16, 16), r(80, 0, 16, 16)], 32), vec![r(0, 0, 96, 16)]);
}

#[test]
fn a_closeup_has_context_and_stays_on_the_page() {
    // A one-tile change gets the minimum area around it
    assert_eq!(closeup_area(r(304, 704, 16, 16), 1280, 1052), r(264, 680, 96, 64));
    // In a corner, it slides inward instead of running off the page
    let a = closeup_area(r(0, 0, 16, 16), 1280, 1052);
    assert_eq!((a.x, a.y), (0, 0));
    // A change as big as the page shows the whole page
    assert_eq!(closeup_area(r(0, 0, 200, 100), 200, 100), r(0, 0, 200, 100));
    // A region too big to enlarge is shown from just before where it starts, never reduced
    assert_eq!(closeup_area(r(144, 256, 1152, 2320), 1440, 2785), r(112, 224, 320, 160));
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn content_that_moved_gets_a_band_where_it_starts_and_a_closeup_at_1x_or_more() {
    let page = png(&RgbaImage::from_pixel(640, 2000, Rgba([255, 255, 255, 255])));
    // Everything from y=300 down changed: content that moved. The overlay is red there
    let mut red = RgbaImage::from_pixel(640, 2000, Rgba([240, 240, 240, 255]));
    for y in 300..2000 {
        for x in 0..640 {
            red.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
    }
    let i = render(&png(&red), Some(&page), Some(&page), &[r(0, 300, 640, 1700)]).unwrap();
    assert!(i.moved);
    let boxed = visualci_core::image_hash::decode(&i.boxed.0).unwrap().to_rgba8();
    assert_eq!(boxed.dimensions(), (640, BOXED_MAX_HEIGHT));
    // The band's box ends just below its start; further down the page isn't boxed
    let band_bottom = 300 + MOVED_BAND + 6; // centred near the top: the window starts at the page's top
    assert_eq!(*boxed.get_pixel(320, band_bottom - 1), BOX);
    assert!(
        (band_bottom + 20..BOXED_MAX_HEIGHT).all(|y| *boxed.get_pixel(320, y) != BOX && *boxed.get_pixel(2, y) != BOX)
    );
    // Red only in the band; below it, the faded after image
    assert_eq!(*boxed.get_pixel(320, 340), Rgba([255, 0, 0, 255]));
    assert_eq!(*boxed.get_pixel(320, 700), Rgba([255, 255, 255, 255]));
    let (before, _) = i.closeup.unwrap();
    let before = visualci_core::image_hash::decode(&before.0).unwrap();
    assert_eq!(before.dimensions(), (320, 160), "a window at 1x, not the region shrunk");
    // A small change isn't content that moved
    assert!(!render(&page, Some(&page), Some(&page), &[r(10, 10, 64, 32)]).unwrap().moved);
}

#[test]
fn only_a_big_change_from_below_the_top_to_the_bottom_of_a_tall_page_is_content_that_moved() {
    assert!(moved(&r(0, 300, 640, 1700), 640, 2000));
    assert!(!moved(&r(0, 0, 640, 2000), 640, 2000), "a new theme: changed from the top");
    assert!(!moved(&r(0, 10, 200, 38), 200, 48), "a component's screenshot");
    assert!(!moved(&r(0, 300, 640, 900), 640, 2000), "ends well above the bottom");
    assert!(!moved(&r(0, 1500, 640, 500), 640, 2000), "too small a share");
}

#[test]
fn the_boxed_page_is_scaled_and_boxed_outside_the_change() {
    let page = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1280, 800, Rgba([255, 255, 255, 255])));
    let img = boxed(&page, &[r(640, 400, 100, 50)]);
    assert_eq!(img.dimensions(), (640, 400));
    // Inside the change (scaled: 320,200 to 370,225) stays as it was; the box is just outside
    assert_eq!(*img.get_pixel(345, 212), Rgba([255, 255, 255, 255]));
    assert_eq!(*img.get_pixel(314, 212), BOX);
}

#[test]
fn a_tall_page_is_cut_around_its_largest_change() {
    let page = DynamicImage::ImageRgba8(RgbaImage::from_pixel(640, 6000, Rgba([255, 255, 255, 255])));
    let img = boxed(&page, &[r(100, 5000, 40, 40)]);
    assert_eq!(img.dimensions(), (640, BOXED_MAX_HEIGHT));
    let box_top = 5000 - 6 - (5020 - BOXED_MAX_HEIGHT / 2);
    assert_eq!(*img.get_pixel(120, box_top), BOX, "the change's box is in the window");
    // A change taller than the window (content that moved) shows from just above its start
    let img = boxed(&page, &[r(100, 3000, 400, 2900)]);
    assert_eq!(*img.get_pixel(120, WINDOW_MARGIN - 6), BOX, "the top of its box");
}

#[test]
fn a_small_change_is_enlarged_with_crisp_pixels() {
    let mut page = RgbaImage::from_pixel(200, 200, Rgba([255, 255, 255, 255]));
    page.put_pixel(50, 50, Rgba([0, 0, 0, 255]));
    let img = closeup(&DynamicImage::ImageRgba8(page), r(0, 0, 96, 64));
    assert_eq!(img.dimensions(), (320, 213));
    let black = img.pixels().filter(|p| **p == Rgba([0, 0, 0, 255])).count();
    assert!(black >= 9, "one pixel became a block, not a blur: {black}");
}

#[test]
fn a_closeup_past_the_page_is_transparent_there() {
    let page = DynamicImage::ImageRgba8(RgbaImage::from_pixel(100, 50, Rgba([255, 255, 255, 255])));
    let img = closeup(&page, r(0, 0, 100, 100));
    assert_eq!(img.get_pixel(10, 300)[3], 0);
    assert_eq!(img.get_pixel(10, 10)[3], 255);
}

/// A page too big to decode whole is read only in the window around its largest change, and the regions follow.
#[test]
fn a_tall_page_is_read_in_the_window_around_its_change() {
    let (w, h) = (100, 20_000);
    let img =
        RgbaImage::from_fn(
            w,
            h,
            |_, y| if (15_000..15_040).contains(&y) { CHANGED } else { Rgba([235, 235, 235, 255]) },
        );
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    let regions = [Region { x: 0, y: 15_000, width: w, height: 40 }, Region { x: 0, y: 100, width: 10, height: 10 }];
    let (window, top) = tall_window(&bytes, (w, h), &regions).expect("a window");
    // 100 wide is never enlarged: BOXED_MAX_HEIGHT rows, centred on the change
    assert_eq!(window.dimensions(), (w, BOXED_MAX_HEIGHT));
    assert_eq!(top, 15_020 - BOXED_MAX_HEIGHT / 2);
    assert_eq!(*window.as_rgba8().unwrap().get_pixel(5, 15_000 - top), CHANGED);
    // Only the change inside it, in its rows
    assert_eq!(within(&regions, top, BOXED_MAX_HEIGHT), vec![Region { x: 0, y: 15_000 - top, width: w, height: 40 }]);
    // A region the window cuts keeps the part inside
    let cut = within(&[Region { x: 0, y: top - 5, width: 3, height: 10 }], top, BOXED_MAX_HEIGHT);
    assert_eq!(cut, vec![Region { x: 0, y: 0, width: 3, height: 5 }]);
    // Near the bottom, the window ends at the page's last row
    let low = [Region { x: 0, y: h - 10, width: w, height: 10 }];
    assert_eq!(tall_window(&bytes, (w, h), &low).expect("a window").1, h - BOXED_MAX_HEIGHT);
}
