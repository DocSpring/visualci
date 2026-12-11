use image::{Rgba, RgbaImage};

use crate::diff::{DiffOptions, Region, diff, diff_files};

/// visualcihq/visualci-feature-sheet page 2 at 140 dpi (PDFBox). Build 5 (`sheet-base`, `sheet-head`) drops the
/// divider above the first heading, so everything below it moved up about 23.3 px. Build 6 (`sheet-head`,
/// `reworded-head`) lengthens the first paragraph by a line, so everything below it moved down.
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/moves/{name}.png", env!("CARGO_MANIFEST_DIR"))).expect("the fixture")
}

fn sheet() -> (RgbaImage, RgbaImage) {
    let open = |n| image::load_from_memory(&fixture(n)).expect("a PNG").to_rgba8();
    (open("sheet-base"), open("sheet-head"))
}

/// The divider build 5 removed: a grey rule across the base's row 121 or so, above the moved block.
const DIVIDER_BOTTOM: u32 = 128;

fn overlaps(r: &Region, x: u32, y: u32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

#[test]
fn a_page_moved_by_a_fraction_of_a_pixel_is_one_moved_block_and_only_the_removed_divider_changed() {
    let (r, _) = diff_files(&fixture("sheet-base"), &fixture("sheet-head"), DiffOptions::EXACT, &Default::default())
        .expect("a diff");
    assert_eq!(r.moved.len(), 1, "{:?}", r.moved);
    let m = r.moved[0];
    assert_eq!(m.dy, -23, "{m:?}");
    let shift = f64::from(m.dy) + f64::from(m.fraction.expect("a fraction")) / 8.0;
    assert!((-23.5..=-23.125).contains(&shift), "about 23.3 px up: {shift}");
    assert!(m.y >= DIVIDER_BOTTOM && m.y + m.height > 450, "the content below the divider: {m:?}");
    assert!(r.regions.iter().all(|g| g.y < DIVIDER_BOTTOM), "only the divider: {:?}", r.regions);
    assert!(r.changed_pixels > 0 && r.changed_pixels < 3_000, "{} changed pixels", r.changed_pixels);
    let (plain, _) = crate::diff::tests::reference::diff_masked(&sheet().0, &sheet().1, DiffOptions::EXACT, &[]);
    assert!(plain.changed_pixels > 40_000, "every line, compared where it is: {}", plain.changed_pixels);
}

#[test]
fn the_same_page_in_memory_finds_the_same_block() {
    let (base, head) = sheet();
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "{:?}", r.moved);
    assert!(r.regions.iter().all(|g| g.y < DIVIDER_BOTTOM), "{:?}", r.regions);
}

#[test]
fn a_mark_added_inside_the_moved_block_still_shows() {
    let (base, mut head) = sheet();
    for y in 300..312 {
        for x in 700..712 {
            head.put_pixel(x, y, Rgba([20, 20, 20, 255]));
        }
    }
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "the block, the mark inside it: {:?}", r.moved);
    assert!(r.regions.iter().any(|g| overlaps(g, 705, 305)), "the mark is boxed: {:?}", r.regions);
    assert!(r.regions.iter().all(|g| g.y < DIVIDER_BOTTOM || overlaps(g, 705, 305)), "{:?}", r.regions);
}

#[test]
fn a_recoloured_line_inside_the_moved_block_still_shows() {
    let (base, mut head) = sheet();
    // The first heading's line ("Works with your CI"), its ink a little lighter: the same glyphs in another colour
    let rows = 128..153;
    for y in rows.clone() {
        for x in 0..head.width() {
            let p = head.get_pixel_mut(x, y);
            if p.0[0] < 200 {
                p.0 = [p.0[0].saturating_add(45), p.0[1].saturating_add(45), p.0[2].saturating_add(45), 255];
            }
        }
    }
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "the block, the recoloured line in it: {:?}", r.moved);
    assert!(r.regions.iter().any(|g| g.y < rows.end && g.y + g.height > rows.start), "{:?}", r.regions);
}

#[test]
fn a_page_that_changed_in_place_has_no_fractional_blocks() {
    let (base, _) = sheet();
    let mut head = base.clone();
    for y in 200..215 {
        for x in 150..400 {
            head.put_pixel(x, y, Rgba([255, 255, 255, 255]));
        }
    }
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert!(r.moved.is_empty(), "{:?}", r.moved);
    assert!(r.regions.iter().any(|g| overlaps(g, 200, 205)), "{:?}", r.regions);
}

#[test]
fn a_diff_with_a_threshold_leaves_fractional_moves_alone() {
    let (base, head) = sheet();
    let (r, _) = diff(&base, &head, DiffOptions::SCREENSHOT);
    assert!(r.moved.iter().all(|m| m.fraction.is_none()), "{:?}", r.moved);
}

#[test]
fn a_paragraph_a_line_longer_is_boxed_and_the_rest_one_moved_block() {
    let (r, _) = diff_files(&fixture("sheet-head"), &fixture("reworded-head"), DiffOptions::EXACT, &Default::default())
        .expect("a diff");
    assert_eq!(r.moved.len(), 1, "{:?}", r.moved);
    let m = r.moved[0];
    let shift = f64::from(m.dy) + f64::from(m.fraction.expect("a fraction")) / 8.0;
    assert!((61.0..=61.5).contains(&shift), "two lines down, about 61.25 px: {shift}");
    // The paragraph's lines from the one that changed (row 268 or so) are above the block, and boxed
    assert!(m.y > 300 && m.y + m.height > 1000, "the content below the paragraph: {m:?}");
    assert!(r.regions.iter().any(|g| overlaps(g, 300, 270)), "the reworded line: {:?}", r.regions);
    assert!(r.regions.iter().all(|g| g.y < m.y), "nothing in the block: {:?}", r.regions);
}
