use image::{Rgba, RgbaImage};

use crate::diff::{DiffOptions, diff, diff_files};

/// A page of "text": on white, a grey bar per line, its width and indent from the line's number, so no two lines
/// match. `lines` are drawn in order, 12 px apart from y = 10; `None` leaves a line blank.
fn page(height: u32, lines: &[Option<u32>]) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(200, height, Rgba([255, 255, 255, 255]));
    for (i, line) in lines.iter().enumerate() {
        let Some(n) = *line else { continue };
        let y = 10 + u32::try_from(i).unwrap() * 12;
        let (x, w) = (8 + n % 7 * 3, 60 + n * 37 % 120);
        for yy in y..(y + 8).min(height) {
            for xx in x..(x + w).min(200) {
                img.put_pixel(xx, yy, Rgba([60, 60, 60 + u8::try_from(n % 50).unwrap(), 255]));
            }
        }
    }
    img
}

fn lines(range: std::ops::Range<u32>) -> Vec<Option<u32>> {
    range.map(Some).collect()
}

/// Lines 0-4, then 5-14: the head inserts line 99 after line 4, pushing the rest down a line (12 px).
fn inserted() -> (RgbaImage, RgbaImage) {
    let base = page(220, &lines(0..15));
    let mut head_lines = lines(0..5);
    head_lines.push(Some(99));
    head_lines.extend(lines(5..15));
    (base, page(220, &head_lines))
}

#[test]
fn an_inserted_line_moves_the_rest_down_and_only_the_line_is_changed() {
    let (base, head) = inserted();
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "{:?}", r.moved);
    let m = r.moved[0];
    assert_eq!((m.y, m.dy), (82, 12), "lines 5 onwards, now from y = 70 + 12: {m:?}");
    // What's changed is the new line, and the strip at the bottom the shift pushed off the page: never the moved lines
    assert!(r.regions.iter().all(|g| g.y + g.height <= m.y || g.y >= m.y + m.height), "{:?} {m:?}", r.regions);
    let (plain, _) = crate::diff::tests::reference::diff_masked(&base, &head, DiffOptions::EXACT, &[]);
    assert!(
        r.changed_pixels * 4 < plain.changed_pixels,
        "{} vs {} without moves",
        r.changed_pixels,
        plain.changed_pixels
    );
}

#[test]
fn a_block_that_moved_and_changed_still_shows_its_change() {
    let (base, mut head) = inserted();
    head.put_pixel(100, 150, Rgba([255, 0, 0, 255]));
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "one block, the changed row inside it: {:?}", r.moved);
    assert!(r.moved[0].y < 150 && r.moved[0].y + r.moved[0].height > 150, "{:?}", r.moved);
    assert!(r.regions.iter().any(|g| g.y <= 150 && g.y + g.height > 150), "the red pixel is boxed: {:?}", r.regions);
}

#[test]
fn of_two_swapped_blocks_one_moves_and_the_other_stays_changed() {
    // Lines 0-2, block A (3-8), block B (9-14); the head swaps A and B.
    let base = page(220, &lines(0..15));
    let mut head_lines = lines(0..3);
    head_lines.extend(lines(9..15));
    head_lines.extend(lines(3..9));
    let head = page(220, &head_lines);
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.moved.len(), 1, "one of the two lines up: {:?}", r.moved);
    let m = r.moved[0];
    // The other block's rows (between line 2 and the moved block) are boxed: never waved through with it
    let (top, bottom) = if m.dy > 0 { (10 + 3 * 12, m.y) } else { (m.y + m.height, 10 + 15 * 12) };
    let boxed = r.regions.iter().any(|g| g.y <= top + 4 && g.y + g.height >= bottom - 4);
    assert!(boxed, "rows {top}..{bottom} are boxed: {:?} {m:?}", r.regions);
    assert!(r.changed_pixels > 0);
}

#[test]
fn blank_rows_alone_never_make_a_block() {
    // The head only moves blank space: a gap opens between lines 4 and 5, and the page's end is blank anyway
    let base = page(220, &lines(0..3));
    let mut head_lines = vec![None];
    head_lines.extend(lines(0..3));
    let head = page(220, &head_lines);
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    // Lines 0-2 moved down a line together (30 rows of them): one block; the blank rows around it aren't in it
    assert!(r.moved.iter().all(|m| m.height <= 3 * 12), "{:?}", r.moved);
}

#[test]
fn a_change_in_place_keeps_the_fingerprint_and_names_no_moves() {
    let base = page(220, &lines(0..15));
    let mut head_lines = lines(0..15);
    head_lines[7] = Some(77);
    let head = page(220, &head_lines);
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert!(r.moved.is_empty());
    let (plain, _) = crate::diff::tests::reference::diff_masked(&base, &head, DiffOptions::EXACT, &[]);
    assert_eq!(r.fingerprint, plain.fingerprint, "unchanged for a diff without moves");
    assert!(!serde_json::to_string(&r).unwrap().contains("moved"));
}

#[test]
fn files_read_a_row_at_a_time_find_the_same_blocks() {
    let (base, head) = inserted();
    let encode = |img: &RgbaImage| {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let (whole, overlay) = diff(&base, &head, DiffOptions::BROWSER);
    let files =
        || diff_files(&encode(&base), &encode(&head), DiffOptions::BROWSER, &crate::config::ImageMask::default());
    let (streamed, png) = crate::diff::tests::stream_only(files).unwrap();
    let json = |r: &crate::diff::DiffResult| serde_json::to_string(r).unwrap();
    assert_eq!(json(&files().unwrap().0), json(&streamed), "decoded whole, the same result");
    assert_eq!(streamed.moved, whole.moved);
    assert_eq!((streamed.changed_pixels, &streamed.regions), (whole.changed_pixels, &whole.regions));
    let decoded = image::load_from_memory(&png.unwrap()).unwrap().to_rgba8();
    assert_eq!(decoded.as_raw(), overlay.as_raw(), "the same overlay");
}

#[test]
fn the_summary_clause_says_how_far_when_the_blocks_agree() {
    use super::{Moved, describe};
    let at = |dy| Moved { x: 0, y: 0, width: 10, height: 10, dy, fraction: None };
    assert_eq!(describe(&[]), None);
    assert_eq!(describe(&[at(20)]).as_deref(), Some("1 block moved down 20 px"));
    assert_eq!(describe(&[at(-8), at(-8)]).as_deref(), Some("2 blocks moved up 8 px"));
    assert_eq!(describe(&[at(4), at(-4)]).as_deref(), Some("2 blocks moved"));
}

/// The alignment's budget counts edits, not time: the same rows give the same answer on any machine.
#[test]
fn edits_are_counted_up_to_the_budget() {
    use crate::moves::edits_within;
    let rows: Vec<u64> = (0..100).collect();
    assert_eq!(edits_within(&rows, &rows, 0), Some(0));
    // A row inserted and another deleted: two edits
    let mut moved = rows.clone();
    moved.insert(10, 1_000);
    moved.remove(51);
    assert_eq!(edits_within(&rows, &moved, 10), Some(2));
    assert_eq!(edits_within(&rows, &moved, 1), None);
    // Nothing in common: every row deleted and inserted
    let other: Vec<u64> = (1_000..1_100).collect();
    assert_eq!(edits_within(&rows, &other, 1_000), Some(200));
    assert_eq!(edits_within(&rows, &other, 199), None);
    assert_eq!(edits_within(&[], &other, 100), Some(100));
}

/// Two unrelated pages too tall to align within the budget have no moved blocks, and come back quickly.
#[test]
fn pages_too_different_to_align_have_no_blocks() {
    let old: Vec<u64> = (0..20_000).collect();
    let new: Vec<u64> = (100_000..120_000).collect();
    assert_eq!(crate::moves::edits_within(&old, &new, 300_000_000 / 40_000), None);
}
