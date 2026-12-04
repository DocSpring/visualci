//! The images in VisualCI's pull request comment (sc-8784): what changed should be plain at a glance, not a game of
//! spot the difference between two columns (Nathan, 2 Dec 2026). For each changed page:
//!
//! - **The page with its changes boxed:** the diff overlay (the head image faded, changed pixels red), scaled to the
//!   comment's width, with a strong box around each group of changes (in the web app's region colour). A very tall
//!   page is cut to a window around the largest change.
//! - **A close-up of the largest change** (its largest connected region): the same area of the before and the after
//!   image, enlarged so the difference is plain.
//!
//! Everything here is pure and CPU-bound: the job runs it on the blocking pool, with only the bytes.

use image::{DynamicImage, GenericImageView, Rgba, RgbaImage, imageops::FilterType};
use visualci_core::diff::Region;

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

/// An encoded image and its media type.
pub type Encoded = (Vec<u8>, &'static str);

/// A changed page's comment images, encoded (PNG, or JPEG when the PNG would be large), with their media types.
#[derive(Debug, Clone)]
pub struct Images {
    pub boxed: Encoded,
    /// The before and after close-ups; `None` when there's no change to zoom in on.
    pub closeup: Option<(Encoded, Encoded)>,
}

/// The comment images for one changed page: its diff `overlay` (or the head image, when the overlay is gone), the
/// `base` and `head` images, and the diff's `regions` (canvas pixels). `None` when the overlay doesn't decode.
#[must_use]
pub fn render(overlay: &[u8], base: Option<&[u8]>, head: Option<&[u8]>, regions: &[Region]) -> Option<Images> {
    let overlay = visualci_core::image_hash::decode(overlay).ok()?;
    let groups = clusters(regions, CLUSTER_GAP);
    let boxed = crate::mcp::images::encode(&DynamicImage::ImageRgba8(boxed(&overlay, &groups)));
    // The close-up zooms in on the largest single region (a connected group of changes), not a merged box, so a
    // small change near others is still enlarged
    let largest =
        regions.iter().max_by_key(|r| (u64::from(r.width) * u64::from(r.height), std::cmp::Reverse((r.y, r.x))));
    let closeup = largest.and_then(|largest| {
        let (base, head) =
            (visualci_core::image_hash::decode(base?).ok()?, visualci_core::image_hash::decode(head?).ok()?);
        let canvas = (base.width().max(head.width()), base.height().max(head.height()));
        let area = closeup_area(*largest, canvas.0, canvas.1);
        Some((
            crate::mcp::images::encode(&DynamicImage::ImageRgba8(closeup(&base, area))),
            crate::mcp::images::encode(&DynamicImage::ImageRgba8(closeup(&head, area))),
        ))
    });
    Some(Images { boxed, closeup })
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

/// The area a close-up shows: the group with a margin, at least [`CLOSEUP_MIN`], inside the canvas.
#[must_use]
pub fn closeup_area(group: Region, width: u32, height: u32) -> Region {
    let margin = (group.width.max(group.height) / 4).max(16);
    let want_w = (group.width + 2 * margin).max(CLOSEUP_MIN.0).min(width.max(1));
    let want_h = (group.height + 2 * margin).max(CLOSEUP_MIN.1).min(height.max(1));
    let (cx, cy) = (group.x + group.width / 2, group.y + group.height / 2);
    let x = cx.saturating_sub(want_w / 2).min(width.saturating_sub(want_w));
    let y = cy.saturating_sub(want_h / 2).min(height.saturating_sub(want_h));
    Region { x, y, width: want_w, height: want_h }
}

/// One image's close-up of `area`: enlarged (crisp pixels, at most [`CLOSEUP_MAX_ZOOM`]) or reduced so its larger
/// side is [`CLOSEUP_SIZE`]. Where the area runs past this image (a page that grew or shrank), it's transparent.
#[must_use]
pub fn closeup(img: &DynamicImage, area: Region) -> RgbaImage {
    let mut cut = RgbaImage::from_pixel(area.width, area.height, Rgba([0, 0, 0, 0]));
    let (w, h) = img.dimensions();
    if area.x < w && area.y < h {
        let part = img.crop_imm(area.x, area.y, area.width.min(w - area.x), area.height.min(h - area.y));
        image::imageops::overlay(&mut cut, &part.to_rgba8(), 0, 0);
    }
    let zoom = (f64::from(CLOSEUP_SIZE) / f64::from(area.width.max(area.height))).min(CLOSEUP_MAX_ZOOM);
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
