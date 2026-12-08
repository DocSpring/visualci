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
pub(super) const CLOSEUP_MIN: (u32, u32) = (96, 64);
/// Changed regions closer than this (page pixels) get one box.
pub(super) const CLUSTER_GAP: u32 = 32;
/// At most this many boxes on one page; the rest of the changes still show red in the overlay.
const MAX_BOXES: usize = 12;
/// The most pixels a page's overlay may have to be decoded whole, 4 bytes a pixel: this keeps one under about 120 MB
/// (a 1440 x 20,000 page). A bigger page's overlay is read only in the window its comment shows ([`tall_window`]).
pub const MAX_PIXELS: u64 = 30_000_000;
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
    /// The page is too tall to show whole: the boxed image shows its rows from the first to past the last, of how
    /// many it has, and the comment says so.
    pub rows: Option<[u32; 3]>,
}

/// The comment images for one changed page: its diff `overlay` (or the head image, when the overlay is gone), the
/// `base` and `head` images, and the diff's `regions` (canvas pixels). An overlay of more than [`MAX_PIXELS`] (fewer
/// for one that isn't 8-bit RGBA, [`whole_decode`]) is read only in the window around its largest change
/// ([`tall_window`]). `None` when the overlay doesn't decode, or is past the budget and won't stream.
#[must_use]
pub fn render(overlay: &[u8], base: Option<&[u8]>, head: Option<&[u8]>, regions: &[Region]) -> Option<Images> {
    // The overlay is the one image decoded whole (only its window is scaled down, [`boxed`]); the before and after are
    // read a row at a time, for the rows they're needed in ([`Rows`]): a tall page's comment once decoded four
    // full-size images (VISUALCI-PROD-SERVER-6).
    // A page past the budget (MAX_PIXELS) is read only in the window its boxed image shows, a row at a time: decoded
    // whole, its overlay alone would be most of a worker's memory (sc-10986)
    let ((w, h), bytes) = whole_decode(overlay)?;
    let (mut overlay, top) = if bytes <= MAX_WHOLE_BYTES {
        (visualci_core::image_hash::decode(overlay).ok()?, 0)
    } else if let Some(window) = tall_window(overlay, (w, h), regions) {
        window
    } else {
        tracing::warn!(
            width = w,
            height = h,
            bytes,
            "a page too big for comment images; the comment goes without them"
        );
        return None;
    };
    // Whether a group is content that moved is the whole page's question, asked before any window cuts it
    let moved_page = clusters(regions, CLUSTER_GAP).first().is_some_and(|g| moved(g, w, h));
    let cut;
    let regions = if top > 0 || overlay.height() < h {
        cut = within(regions, top, overlay.height());
        &cut[..]
    } else {
        regions
    };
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
    let moved = moved_page && !groups.is_empty();
    if moved {
        // Red only in the band where it starts; below it, the faded after image, since a wall of red reads as
        // "everything broke" when the content only moved
        let below = Region {
            y: groups[0].y + MOVED_BAND.min(groups[0].height),
            height: groups[0].height.saturating_sub(MOVED_BAND),
            ..groups[0]
        };
        // A head image that won't stream is decoded whole beside the overlay: past the budget, the band below keeps
        // its red rather than the worker its memory (sc-10636)
        if let Some(head) = head.filter(|h| fits_beside(h)).and_then(|h| Rows::open(h).ok()) {
            let mut marked = std::mem::replace(&mut overlay, DynamicImage::new_rgba8(0, 0)).into_rgba8();
            // A file the streaming decoder gives up on part-way leaves the rows before unmarked; the after image was
            // decoded whole for its diff already, so that doesn't happen.
            let _ = unmark(&mut marked, head, below, top);
            overlay = DynamicImage::ImageRgba8(marked);
        }
        groups[0].height = groups[0].height.min(MOVED_BAND);
    }
    // The rows shown, in the page's own rows: a tall page's window, or the part of it the boxed image cuts to
    let rows = shown_rows(overlay.width(), overlay.height(), &groups)
        .map(|(a, b)| (a + top, b + top))
        .or_else(|| (top > 0 || overlay.height() < h).then(|| (top, top + overlay.height())))
        .map(|(a, b)| [a, b, h]);
    let boxed = crate::mcp::images::encode(&DynamicImage::ImageRgba8(boxed(&overlay, &groups)));
    drop(overlay);
    // The close-up reads the before and after in the page's own rows
    let closeup = largest.map(|r| Region { y: r.y + top, ..r }).and_then(|largest| {
        // One at a time, each cropped before the other is opened: a pair that won't stream (JPEG, 16-bit) is decoded
        // whole, and two at once doubled that (sc-10636). One past the budget: no close-up.
        let (base, head) = (base.filter(|b| fits_beside(b))?, head.filter(|h| fits_beside(h))?);
        let ((bw, bh), _) = whole_decode(base)?;
        let ((hw, hh), _) = whole_decode(head)?;
        let area = closeup_area(largest, bw.max(hw), bh.max(hh));
        let before = closeup_of(crop(Rows::open(base).ok()?, area).ok()?, area);
        let before = crate::mcp::images::encode(&DynamicImage::ImageRgba8(before));
        let after = closeup_of(crop(Rows::open(head).ok()?, area).ok()?, area);
        Some((before, crate::mcp::images::encode(&DynamicImage::ImageRgba8(after))))
    });
    Some(Images { boxed, closeup, moved, rows })
}

/// A page too big to decode whole, read only in the rows its boxed image shows ([`BOXED_MAX_HEIGHT`] scaled rows around
/// its largest group, as [`boxed`] picks them), a row at a time ([`Rows`]): never more than that window in memory. With
/// the window's first row. `None` when the overlay won't stream, or the window alone is past the budget (a page too
/// wide).
fn tall_window(overlay: &[u8], (w, h): (u32, u32), regions: &[Region]) -> Option<(DynamicImage, u32)> {
    if !Rows::streams(overlay) {
        return None;
    }
    let scale = (f64::from(BOXED_WIDTH) / f64::from(w.max(1))).min(1.0);
    let rows = ((f64::from(BOXED_MAX_HEIGHT) / scale).ceil() as u32).min(h);
    if u64::from(rows) * u64::from(w) * 4 > MAX_WHOLE_BYTES {
        return None;
    }
    let margin = (f64::from(WINDOW_MARGIN) / scale).ceil() as u32;
    let top = clusters(regions, CLUSTER_GAP).first().map_or(0, |g| {
        if g.height + 2 * margin > rows {
            g.y.saturating_sub(margin)
        } else {
            (g.y + g.height / 2).saturating_sub(rows / 2)
        }
    });
    let top = top.min(h - rows);
    let part = crop(Rows::open(overlay).ok()?, Region { x: 0, y: top, width: w, height: rows }).ok()??;
    Some((DynamicImage::ImageRgba8(part), top))
}

/// `regions` in a window of `rows` rows from `top`: those inside it, cut to it, in its rows.
fn within(regions: &[Region], top: u32, rows: u32) -> Vec<Region> {
    regions
        .iter()
        .filter_map(|r| {
            let (y0, y1) = (r.y.max(top), (r.y + r.height).min(top + rows));
            (y0 < y1).then(|| Region { y: y0 - top, height: y1 - y0, ..*r })
        })
        .collect()
}

/// The most bytes one image decoded whole may take: an overlay of [`MAX_PIXELS`] as 8-bit RGBA (120 MB).
pub(super) const MAX_WHOLE_BYTES: u64 = MAX_PIXELS * 4;

/// An image's size (from its header) and the bytes decoding it whole takes on its way to 8-bit RGBA: its own pixels
/// and, unless it's 8-bit RGBA already, the RGBA copy made while they're held. `None` when it isn't an image.
pub(super) fn whole_decode(bytes: &[u8]) -> Option<((u32, u32), u64)> {
    let decoder =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    let ((w, h), color) = (image::ImageDecoder::dimensions(&decoder), image::ImageDecoder::color_type(&decoder));
    let per_pixel = match color {
        image::ColorType::Rgba8 => 4,
        other => u64::from(other.bytes_per_pixel()) + 4,
    };
    Some(((w, h), u64::from(w) * u64::from(h) * per_pixel))
}

/// Whether a before or after image may be read for a comment: one [`Rows`] reads a row at a time always may; one it
/// decodes whole (JPEG, WebP, 16-bit or interlaced PNG) only within [`MAX_WHOLE_BYTES`].
fn fits_beside(bytes: &[u8]) -> bool {
    Rows::streams(bytes) || whole_decode(bytes).is_some_and(|(_, b)| b <= MAX_WHOLE_BYTES)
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
/// pixels; masked areas keep their hatching. The head image is read a row at a time, down to the area's last row. The
/// overlay is the page from row `top` on (a tall page's window, [`tall_window`]).
fn unmark(overlay: &mut RgbaImage, mut head: Rows<'_>, area: Region, top: u32) -> Result<(), RowsFailed> {
    let (w, h) = overlay.dimensions();
    let (hw, hh) = (head.width(), head.height().saturating_sub(top));
    let bottom = (area.y + area.height).min(h).min(hh);
    for _ in 0..top {
        head.next_row()?;
    }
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
/// box around each group. Only the window's rows of the page are scaled: scaling a whole tall page first held a
/// floating-point copy of it (16 bytes a pixel, 560 MB for a 1440 x 55,000 page) and took a production worker past
/// its memory limit (7 Dec 2026).
#[must_use]
pub fn boxed(page: &DynamicImage, groups: &[Region]) -> RgbaImage {
    let (w, h) = page.dimensions();
    let Window { scale, sw, sh, top, out_h } = window(w, h, groups);
    let s = |v: u32| (f64::from(v) * scale).round() as u32;
    let mut img = match shown_rows(w, h, groups) {
        None => page.resize_exact(sw, sh, FilterType::Triangle).to_rgba8(),
        Some((src_top, src_bottom)) => {
            page.crop_imm(0, src_top, w, src_bottom - src_top).resize_exact(sw, out_h, FilterType::Triangle).to_rgba8()
        }
    };
    for g in groups.iter().take(MAX_BOXES) {
        // The box sits just outside the change, so it never covers what changed
        let pad = BOX_WIDTH + 2;
        let (y0, y1) = (s(g.y).saturating_sub(pad), (s(g.y + g.height) + pad).min(sh.saturating_sub(1)));
        if y1 < top || y0 >= top + out_h {
            continue;
        }
        let x0 = s(g.x).saturating_sub(pad);
        let x1 = (s(g.x + g.width) + pad).min(sw.saturating_sub(1));
        draw_box(&mut img, x0, y0.saturating_sub(top), x1, y1 - top, y0 < top);
    }
    img
}

/// Where a page's boxed image sits in it: the scale to [`BOXED_WIDTH`], the scaled page's size, and the window's first
/// row and height in the scaled page's rows.
struct Window {
    scale: f64,
    sw: u32,
    sh: u32,
    top: u32,
    out_h: u32,
}

/// The window [`boxed`] shows of a page `w` by `h`: all of it, or centred on the largest group, or, when that's taller
/// than the window (content that moved down the page), from just above where it starts: that's where the change is.
fn window(w: u32, h: u32, groups: &[Region]) -> Window {
    let scale = (f64::from(BOXED_WIDTH) / f64::from(w.max(1))).min(1.0);
    let sw = (f64::from(w) * scale).round().max(1.0) as u32;
    let sh = (f64::from(h) * scale).round().max(1.0) as u32;
    let s = |v: u32| (f64::from(v) * scale).round() as u32;
    let (top, out_h) = if sh <= BOXED_MAX_HEIGHT {
        (0, sh)
    } else {
        let top = groups.first().map_or(0, |g| {
            if s(g.height) + 2 * WINDOW_MARGIN > BOXED_MAX_HEIGHT {
                s(g.y).saturating_sub(WINDOW_MARGIN)
            } else {
                (s(g.y) + s(g.height) / 2).saturating_sub(BOXED_MAX_HEIGHT / 2)
            }
        });
        (top.min(sh - BOXED_MAX_HEIGHT), BOXED_MAX_HEIGHT)
    };
    Window { scale, sw, sh, top, out_h }
}

/// The page's rows [`boxed`] shows, first and past the last, when it shows only some of them.
fn shown_rows(w: u32, h: u32, groups: &[Region]) -> Option<(u32, u32)> {
    let Window { scale, sh, top, out_h, .. } = window(w, h, groups);
    (out_h < sh).then(|| {
        let src_top = ((f64::from(top) / scale).floor() as u32).min(h.saturating_sub(1));
        (src_top, ((f64::from(top + out_h) / scale).ceil() as u32).clamp(src_top + 1, h))
    })
}

/// A box from (x0, y0) to (x1, y1), its edges inside it; without its top edge when the window cut it off (`cut`).
fn draw_box(img: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, cut: bool) {
    let (w, h) = img.dimensions();
    for t in 0..BOX_WIDTH {
        for x in x0..=x1 {
            let rows = if cut { vec![y1.saturating_sub(t)] } else { vec![y0 + t, y1.saturating_sub(t)] };
            for y in rows {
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
#[path = "comment_images_tests.rs"]
mod tests;
