//! The images in VisualCI's pull request comment (sc-8784): what changed should be plain at a glance, not a game of
//! spot the difference between two columns (Nathan, 2 Dec 2026). For each changed page:
//!
//! - **The page with its changes boxed:** the diff overlay (the head image faded, changed pixels red), scaled to the
//!   comment's width, with a strong box around each group of changes (in the web app's region colour). A very tall
//!   page is cut to a window around the largest change.
//! - **A close-up of the largest change** (its largest connected region): the same area of the before and the after
//!   image, enlarged so the difference is plain, never reduced. A region too big for that shows where it begins.
//!
//! One region over half the page is almost always content that moved (something above it grew or shrank): only the
//! band where it starts is boxed, and the comment says the content below moved.
//!
//! Everything here is pure and CPU-bound: the job runs it on the blocking pool, with only the bytes.

use image::{DynamicImage, GenericImageView, Rgba, RgbaImage, imageops::FilterType};
use visualci_core::diff::Region;
use visualci_core::image_hash::{Rows, RowsFailed};

/// The boxed page's width in pixels (shown at half that in the comment, so it's sharp on a high-density screen).
pub const BOXED_WIDTH: u32 = 640;
/// The boxed page's tallest, after scaling: a taller page is cut to a window around its largest change.
pub const BOXED_MAX_HEIGHT: u32 = 960;
/// Context kept above a group taller than the boxed page's window.
const WINDOW_MARGIN: u32 = 48;
/// Each close-up's largest side in pixels (shown at half).
pub const CLOSEUP_SIZE: u32 = 320;
/// A close-up enlarges a small change at most this much.
const CLOSEUP_MAX_ZOOM: f64 = 4.0;
/// The smallest area a close-up shows, in page pixels, so a one-tile change still has some context.
const CLOSEUP_MIN: (u32, u32) = (96, 64);
/// Changed regions closer than this (page pixels) get one box.
const CLUSTER_GAP: u32 = 32;
/// At most this many boxes on one page; the rest of the changes still show red in the overlay.
const MAX_BOXES: usize = 12;
/// The box colour: the web app's `--color-region`, oklch(60% 0.26 345).
const BOX: Rgba<u8> = Rgba([223, 0, 163, 255]);
/// The box's line width on the boxed image, in its own pixels.
const BOX_WIDTH: u32 = 4;
/// A region over this share of the page is content that moved ([`Images::moved`]).
const MOVED_SHARE: f64 = 0.5;
/// For content that moved, the band boxed where it starts, in page pixels.
const MOVED_BAND: u32 = 96;
/// A page shorter than this has no content that moves: its big change is a real one.
const MOVED_MIN_HEIGHT: u32 = 400;
/// The diff's tile size: a region's edges are on its grid, so one that runs to the bottom ends within a tile of it.
const TILE: u32 = 16;
/// A changed pixel in the overlay (`visualci_core::diff`).
const CHANGED: Rgba<u8> = Rgba([255, 0, 0, 255]);

/// An encoded image and its media type.
pub type Encoded = (Vec<u8>, &'static str);

/// A changed page's comment images, encoded (PNG, or JPEG when the PNG would be large), with their media types.
#[derive(Debug, Clone)]
pub struct Images {
    pub boxed: Encoded,
    /// The before and after close-ups; `None` when there's no change to zoom in on.
    pub closeup: Option<(Encoded, Encoded)>,
    /// One region covers most of the page: content that moved. Only the band where it starts is boxed, and the
    /// comment says the content below moved.
    pub moved: bool,
}

/// The comment images for one changed page: its diff `overlay` (or the head image, when the overlay is gone), the
/// `base` and `head` images, and the diff's `regions` (canvas pixels). `None` when the overlay doesn't decode.
#[must_use]
pub fn render(overlay: &[u8], base: Option<&[u8]>, head: Option<&[u8]>, regions: &[Region]) -> Option<Images> {
    // The overlay is the one image decoded whole (it's scaled down whole); the before and after are read a row at a
    // time, for the rows they're needed in ([`Rows`]): a tall page's comment once decoded four full-size images
    // (VISUALCI-PROD-SERVER-6).
    let mut overlay = visualci_core::image_hash::decode(overlay).ok()?;
    // The close-up zooms in on the largest single region (a connected group of changes), not a merged box, so a
    // small change near others is still enlarged. Cut to where its changes begin before the moved-content step
    // below takes the red out
    let largest = regions
        .iter()
        .max_by_key(|r| (u64::from(r.width) * u64::from(r.height), std::cmp::Reverse((r.y, r.x))))
        .map(|r| match overlay.as_rgba8() {
            Some(marked) => changed_start(marked, *r),
            None => changed_start(&overlay.to_rgba8(), *r),
        });
    let mut groups = clusters(regions, CLUSTER_GAP);
    let moved = groups.first().is_some_and(|g| moved(g, overlay.width(), overlay.height()));
    if moved {
        // Red only in the band where it starts; below it, the faded after image, since a wall of red reads as
        // "everything broke" when the content only moved
        let below = Region {
            y: groups[0].y + MOVED_BAND.min(groups[0].height),
            height: groups[0].height.saturating_sub(MOVED_BAND),
            ..groups[0]
        };
        if let Some(head) = head.and_then(|h| Rows::open(h).ok()) {
            let mut marked = std::mem::replace(&mut overlay, DynamicImage::new_rgba8(0, 0)).into_rgba8();
            // A file the streaming decoder gives up on part-way leaves the rows before unmarked; the after image was
            // decoded whole for its diff already, so that doesn't happen.
            let _ = unmark(&mut marked, head, below);
            overlay = DynamicImage::ImageRgba8(marked);
        }
        groups[0].height = groups[0].height.min(MOVED_BAND);
    }
    let boxed = crate::mcp::images::encode(&DynamicImage::ImageRgba8(boxed(&overlay, &groups)));
    drop(overlay);
    let closeup = largest.and_then(|largest| {
        let (base, head) = (Rows::open(base?).ok()?, Rows::open(head?).ok()?);
        let canvas = (base.width().max(head.width()), base.height().max(head.height()));
        let area = closeup_area(largest, canvas.0, canvas.1);
        Some((
            crate::mcp::images::encode(&DynamicImage::ImageRgba8(closeup_of(crop(base, area).ok()?, area))),
            crate::mcp::images::encode(&DynamicImage::ImageRgba8(closeup_of(crop(head, area).ok()?, area))),
        ))
    });
    Some(Images { boxed, closeup, moved })
}

/// Whether a group is content that moved: over [`MOVED_SHARE`] of a page at least [`MOVED_MIN_HEIGHT`] tall,
/// starting below its top and running to its bottom. A change that starts at the top (a new theme, a component's
/// screenshot whose label changed) is a real change, not content that moved.
#[must_use]
pub fn moved(group: &Region, width: u32, height: u32) -> bool {
    let page = u64::from(width) * u64::from(height);
    let area = u64::from(group.width) * u64::from(group.height);
    height >= MOVED_MIN_HEIGHT
        && group.y > 0
        && group.y + group.height + TILE >= height
        && area as f64 > MOVED_SHARE * page as f64
}

/// The overlay's changed (red) pixels in `area` shown as the faded head image again, as the overlay shows unchanged
/// pixels; masked areas keep their hatching. The head image is read a row at a time, down to the area's last row.
fn unmark(overlay: &mut RgbaImage, mut head: Rows<'_>, area: Region) -> Result<(), RowsFailed> {
    let (w, h) = overlay.dimensions();
    let (hw, hh) = (head.width(), head.height());
    let bottom = (area.y + area.height).min(h).min(hh);
    for y in 0..bottom {
        let row = head.next_row()?;
        if y < area.y {
            continue;
        }
        for x in area.x..(area.x + area.width).min(w).min(hw) {
            if *overlay.get_pixel(x, y) == CHANGED {
                let at = x as usize * 4;
                overlay.put_pixel(x, y, faded(Rgba([row[at], row[at + 1], row[at + 2], row[at + 3]])));
            }
        }
    }
    Ok(())
}

/// An unchanged pixel in the overlay: the same fade `visualci_core::diff` gives it (private there, and the CLI's crate
/// isn't changed for this).
fn faded(p: Rgba<u8>) -> Rgba<u8> {
    let [r, g, b, a] = p.0;
    let luma = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) * f64::from(a) / 255.0
        + 255.0 * (1.0 - f64::from(a) / 255.0);
    let v = (255.0 - (255.0 - luma) * 0.25) as u8;
    Rgba([v, v, v, 255])
}

/// Regions merged into groups: any two closer than `gap` become one box. Largest first.
#[must_use]
pub fn clusters(regions: &[Region], gap: u32) -> Vec<Region> {
    let mut out: Vec<Region> = regions.to_vec();
    loop {
        let mut merged = false;
        'scan: for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                if near(&out[i], &out[j], gap) {
                    out[i] = union(&out[i], &out[j]);
                    out.swap_remove(j);
                    merged = true;
                    break 'scan;
                }
            }
        }
        if !merged {
            break;
        }
    }
    out.sort_by_key(|r| (std::cmp::Reverse(u64::from(r.width) * u64::from(r.height)), r.y, r.x));
    out
}

fn near(a: &Region, b: &Region, gap: u32) -> bool {
    let (ax1, ay1, bx1, by1) = (a.x + a.width, a.y + a.height, b.x + b.width, b.y + b.height);
    a.x <= bx1 + gap && b.x <= ax1 + gap && a.y <= by1 + gap && b.y <= ay1 + gap
}

fn union(a: &Region, b: &Region) -> Region {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.width).max(b.x + b.width), (a.y + a.height).max(b.y + b.height));
    Region { x, y, width: x1 - x, height: y1 - y }
}

/// The page scaled to [`BOXED_WIDTH`] (never enlarged), cut to [`BOXED_MAX_HEIGHT`] around its largest group, with a
/// box around each group.
#[must_use]
pub fn boxed(page: &DynamicImage, groups: &[Region]) -> RgbaImage {
    let (w, h) = page.dimensions();
    let scale = (f64::from(BOXED_WIDTH) / f64::from(w.max(1))).min(1.0);
    let sw = (f64::from(w) * scale).round().max(1.0) as u32;
    let sh = (f64::from(h) * scale).round().max(1.0) as u32;
    let mut img = page.resize_exact(sw, sh, FilterType::Triangle).to_rgba8();
    let s = |v: u32| (f64::from(v) * scale).round() as u32;
    for g in groups.iter().take(MAX_BOXES) {
        // The box sits just outside the change, so it never covers what changed
        let pad = BOX_WIDTH + 2;
        let x0 = s(g.x).saturating_sub(pad);
        let y0 = s(g.y).saturating_sub(pad);
        let x1 = (s(g.x + g.width) + pad).min(sw.saturating_sub(1));
        let y1 = (s(g.y + g.height) + pad).min(sh.saturating_sub(1));
        draw_box(&mut img, x0, y0, x1, y1);
    }
    if sh <= BOXED_MAX_HEIGHT {
        return img;
    }
    // Centred on the largest group, or, when that's taller than the window (content that moved down the page), from
    // just above where it starts: that's where the change is
    let top = groups.first().map_or(0, |g| {
        if s(g.height) + 2 * WINDOW_MARGIN > BOXED_MAX_HEIGHT {
            s(g.y).saturating_sub(WINDOW_MARGIN)
        } else {
            (s(g.y) + s(g.height) / 2).saturating_sub(BOXED_MAX_HEIGHT / 2)
        }
    });
    let top = top.min(sh - BOXED_MAX_HEIGHT);
    image::imageops::crop_imm(&img, 0, top, sw, BOXED_MAX_HEIGHT).to_image()
}

fn draw_box(img: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) {
    let (w, h) = img.dimensions();
    for t in 0..BOX_WIDTH {
        for x in x0..=x1 {
            for y in [y0 + t, y1.saturating_sub(t)] {
                if x < w && y < h {
                    img.put_pixel(x, y, BOX);
                }
            }
        }
        for y in y0..=y1 {
            for x in [x0 + t, x1.saturating_sub(t)] {
                if x < w && y < h {
                    img.put_pixel(x, y, BOX);
                }
            }
        }
    }
}

/// A region too big for a close-up, cut to where its changed pixels begin: from the leftmost changed pixel of its
/// first changed row, down and right over the changed pixels in the rows the close-up shows. A region as wide as the
/// page (content that moved) would otherwise be shown from its left edge, often an empty margin. A region that fits
/// is kept, and so is one with no changed pixels (when the head image stands in for a missing overlay, its own pure
/// red pixels count as changes: only the crop differs).
#[must_use]
pub fn changed_start(overlay: &RgbaImage, region: Region) -> Region {
    let margin = closeup_margin(region);
    if region.width + 2 * margin <= CLOSEUP_SIZE && region.height + 2 * margin <= CLOSEUP_SIZE / 2 {
        return region;
    }
    let (w, h) = overlay.dimensions();
    let (x0, x1) = (region.x.min(w), (region.x + region.width).min(w));
    let (y0, y1) = (region.y.min(h), (region.y + region.height).min(h));
    let row_changed = |y: u32| (x0..x1).any(|x| *overlay.get_pixel(x, y) == CHANGED);
    let Some(top) = (y0..y1).find(|&y| row_changed(y)) else {
        return region;
    };
    // The first changed row decides where the close-up starts, so a later line further left can't push it out of view
    let left = (x0..x1).find(|&x| *overlay.get_pixel(x, top) == CHANGED).unwrap_or(x0);
    let (mut right, mut bottom) = (left + 1, top + 1);
    for y in top..(top + CLOSEUP_SIZE / 2 - margin).min(y1) {
        for x in x0..x1 {
            if x >= left && *overlay.get_pixel(x, y) == CHANGED {
                right = right.max(x + 1);
                bottom = y + 1;
            }
        }
    }
    Region { x: left, y: top, width: right - left, height: bottom - top }
}

/// The space a close-up leaves around its region.
fn closeup_margin(region: Region) -> u32 {
    (region.width.max(region.height) / 4).clamp(16, 32)
}

/// The area a close-up shows: the region with a margin, at least [`CLOSEUP_MIN`], inside the canvas. Never bigger than
/// [`CLOSEUP_SIZE`] wide or half that high, so a close-up is never reduced: a region too big for that is shown from its
/// top left corner, where the change begins (see [`changed_start`]).
#[must_use]
pub fn closeup_area(region: Region, width: u32, height: u32) -> Region {
    let margin = closeup_margin(region);
    let fit = |min: u32, max: u32, start: u32, len: u32, page: u32| {
        let want = (len + 2 * margin).max(min);
        let size = want.min(max).min(page.max(1));
        let pos = if want > max {
            // Too big: from just before where it starts
            start.saturating_sub(margin)
        } else {
            (start + len / 2).saturating_sub(size / 2)
        };
        (pos.min(page.saturating_sub(size)), size)
    };
    let (x, w) = fit(CLOSEUP_MIN.0, CLOSEUP_SIZE, region.x, region.width, width);
    let (y, h) = fit(CLOSEUP_MIN.1, CLOSEUP_SIZE / 2, region.y, region.height, height);
    Region { x, y, width: w, height: h }
}

/// One image's close-up of `area`: enlarged (crisp pixels, at most [`CLOSEUP_MAX_ZOOM`]) so its larger side is
/// [`CLOSEUP_SIZE`], never reduced. Where the area runs past this image (a page that grew or shrank), it's transparent.
#[must_use]
pub fn closeup(img: &DynamicImage, area: Region) -> RgbaImage {
    let (w, h) = img.dimensions();
    let part = (area.x < w && area.y < h)
        .then(|| img.crop_imm(area.x, area.y, area.width.min(w - area.x), area.height.min(h - area.y)).to_rgba8());
    closeup_of(part, area)
}

/// The part of an image inside `area` (cut to the image), read a row at a time down to the area's last row: `None`
/// when the area starts past the image.
fn crop(mut rows: Rows<'_>, area: Region) -> Result<Option<RgbaImage>, RowsFailed> {
    let (w, h) = (rows.width(), rows.height());
    if area.x >= w || area.y >= h {
        return Ok(None);
    }
    let (cw, ch) = (area.width.min(w - area.x), area.height.min(h - area.y));
    let mut part = RgbaImage::new(cw, ch);
    for y in 0..area.y + ch {
        let row = rows.next_row()?;
        if y >= area.y {
            let from = area.x as usize * 4;
            let line = cw as usize * 4;
            let to = (y - area.y) as usize * line;
            let raw: &mut [u8] = &mut part;
            raw[to..to + line].copy_from_slice(&row[from..from + line]);
        }
    }
    Ok(Some(part))
}

/// [`closeup`] of the part of the image inside `area` ([`crop`]).
fn closeup_of(part: Option<RgbaImage>, area: Region) -> RgbaImage {
    let mut cut = RgbaImage::from_pixel(area.width, area.height, Rgba([0, 0, 0, 0]));
    if let Some(part) = part {
        image::imageops::overlay(&mut cut, &part, 0, 0);
    }
    let zoom = (f64::from(CLOSEUP_SIZE) / f64::from(area.width.max(area.height))).clamp(1.0, CLOSEUP_MAX_ZOOM);
    let zw = (f64::from(area.width) * zoom).round().max(1.0) as u32;
    let zh = (f64::from(area.height) * zoom).round().max(1.0) as u32;
    let filter = if zoom > 1.0 { FilterType::Nearest } else { FilterType::Triangle };
    image::imageops::resize(&cut, zw, zh, filter)
}

#[cfg(test)]
mod tests {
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
            (band_bottom + 20..BOXED_MAX_HEIGHT)
                .all(|y| *boxed.get_pixel(320, y) != BOX && *boxed.get_pixel(2, y) != BOX)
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
}
