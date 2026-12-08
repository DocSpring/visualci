//! Image diffs.
//!
//! Two ways to count a pixel as changed:
//! - **Exact** (`threshold == 0`, anti-aliasing counted): any difference in any channel. The default for documents,
//!   which are rendered in one pinned environment, so any difference is real. A single checkbox on a 140 dpi page is
//!   about 0.00002 of its pixels.
//! - **Perceptual** (`threshold > 0`): the YIQ colour distance must pass the threshold, and pixels that look like
//!   anti-aliasing can be ignored. For browser screenshots. The algorithm is pixelmatch's (Mapbox, ISC licence),
//!   reimplemented here.
//!
//! The result lists changed regions (bounding boxes of 16 px tiles with changes, joined when they touch) and a diff
//! fingerprint (a hash of the changed-tile map) that ignore rules match on, so the same flaky change is recognised
//! from run to run.
//!
//! When the two images differ in width there are no regions: `size_changed` is the change. A page that went from
//! Letter to A4 was laid out again, so boxes from comparing it pixel for pixel at the same coordinates mean nothing,
//! and its right and bottom strips joined into one box over the whole page. When only the height changed (a
//! screenshot that grew taller), the regions box what differs in the rows both images have, never the strip only one
//! has. Those strips still count as changed pixels and show red in the overlay.
//!
//! Masked areas (an ignore rule's `region` and `rects`) are left out: a pixel there is never counted as changed, nor
//! part of a region or the fingerprint. The overlay hatches them, and the result lists them with the changed pixels
//! they hid.

use image::{Rgba, RgbaImage};

use crate::image_hash::{Rows, lock_whole_decodes};
use serde::{Deserialize, Serialize};

/// The diff's version, part of the diff cache key: a new one makes cached diffs compute again. 2: a width change has
/// no regions, and a height change none in the strip only one image has.
pub const ALGORITHM: &str = "vci-diff-2";
/// The version hashed into diff fingerprints, kept apart from [`ALGORITHM`] so a change that leaves the changed-tile
/// map alone doesn't make every ignored change (matched by fingerprint) show again.
const FINGERPRINT_VERSION: &str = "vci-diff-1";
const TILE: u32 = 16;
const MAX_REGIONS: usize = 200;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DiffOptions {
    /// 0 for exact; otherwise 0..1, pixelmatch's colour threshold (0.1 is its default).
    pub threshold: f64,
    /// Don't count pixels that look like anti-aliasing (perceptual mode only).
    pub ignore_anti_aliasing: bool,
}

impl DiffOptions {
    pub const EXACT: Self = Self { threshold: 0.0, ignore_anti_aliasing: false };
    pub const BROWSER: Self = Self { threshold: 0.1, ignore_anti_aliasing: true };
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self::EXACT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiffResult {
    pub algorithm: String,
    /// The canvas both images were compared on (the larger of each dimension).
    pub width: u32,
    pub height: u32,
    pub size_changed: bool,
    pub changed_pixels: u64,
    /// Changed pixels over the canvas's pixels.
    pub changed_fraction: f64,
    pub anti_aliased_pixels: u64,
    pub regions: Vec<Region>,
    /// Hash of the changed-tile map; `None` when nothing changed.
    pub fingerprint: Option<String>,
    /// The masked areas, in canvas pixels: left out of the counts, regions and fingerprint.
    #[serde(default)]
    pub masked: Vec<Region>,
    /// Pixels inside the masked areas that differ: changes the mask hid.
    #[serde(default)]
    pub masked_pixels: u64,
    /// The pattern that made each masked area, in `masked`'s order: `""` for an edge band or a rectangle. Empty when
    /// no area came from a pattern.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masked_labels: Vec<String>,
}

impl DiffResult {
    pub fn is_identical(&self) -> bool {
        self.changed_pixels == 0 && !self.size_changed
    }

    /// Whether the change passes a tolerance given as a fraction of the canvas's pixels (0 = any change counts).
    pub fn exceeds(&self, max_changed_fraction: f64) -> bool {
        self.size_changed || (self.changed_pixels > 0 && self.changed_fraction > max_changed_fraction)
    }
}

/// Compare two images. Returns the result and an overlay image: the head image faded, changed pixels red,
/// anti-aliased pixels yellow.
pub fn diff(base: &RgbaImage, head: &RgbaImage, options: DiffOptions) -> (DiffResult, RgbaImage) {
    diff_masked(base, head, options, &[])
}

/// [`diff`], leaving out the masked areas (in canvas pixels): their pixels never count as changed, and the overlay
/// hatches them.
pub fn diff_masked(
    base: &RgbaImage,
    head: &RgbaImage,
    options: DiffOptions,
    masked: &[Region],
) -> (DiffResult, RgbaImage) {
    let (width, height) = (base.width().max(head.width()), base.height().max(head.height()));
    let mut overlay = Vec::with_capacity(width as usize * height as usize * 4);
    let result = diff_rows(&mut Whole(base), &mut Whole(head), options, masked, |row| {
        overlay.extend_from_slice(row);
        Ok(())
    });
    let Ok(result) = result else { unreachable!("an image in memory has every row") };
    let overlay = RgbaImage::from_raw(width, height, overlay).expect("a row for every line of the canvas");
    (result, overlay)
}

/// Decode two image files and diff them ([`diff_masked`], with `mask` resolved against their canvas). The overlay comes
/// as a PNG, unless the images are identical.
///
/// The images are read a row at a time ([`Rows`]) and the overlay written the same way, so a tall full-page screenshot
/// costs a few rows of memory, not three full-size images and a PNG encoder's copy (VISUALCI-PROD-SERVER-6: a
/// 2880x14000 pair took over 600 MB). Files that can't be read a row at a time are decoded whole, one comparison at a
/// time in the process ([`crate::image_hash::WHOLE_DECODES`]). The result and the overlay's pixels are exactly [`diff_masked`]'s.
///
/// # Errors
/// When a file isn't an image [`crate::image_hash::decode`] reads (its error), either is past its size limits or the
/// two together are past [`crate::image_hash::MAX_COMPARE_PIXELS`] (a message saying which), or the overlay can't be
/// encoded.
pub fn diff_files(
    base: &[u8],
    head: &[u8],
    options: DiffOptions,
    mask: &crate::config::ImageMask,
) -> Result<(DiffResult, Option<Vec<u8>>), image::ImageError> {
    type Pass = Result<(DiffResult, Option<Vec<u8>>), Failed>;
    use crate::image_hash::{MAX_COMPARE_PIXELS, dimensions, size_refusal};
    if let (Some((bw, bh)), Some((hw, hh))) = (dimensions(base), dimensions(head)) {
        let refused = |why: String| Err(image::ImageError::IoError(std::io::Error::other(why)));
        if let Some(why) = size_refusal(bw, bh) {
            return refused(format!("the baseline is {why}"));
        }
        if let Some(why) = size_refusal(hw, hh) {
            return refused(format!("the new image is {why}"));
        }
        let (w, h) = (bw.max(hw), bh.max(hh));
        if u64::from(w) * u64::from(h) > MAX_COMPARE_PIXELS {
            return refused(format!(
                "{bw}x{bh} and {hw}x{hh} pixels are compared on a {w}x{h} canvas, past the {} million pixels two \
                 images may be compared on",
                MAX_COMPARE_PIXELS / 1_000_000
            ));
        }
    }
    let streamed = |stored: bool| -> Result<Pass, image::ImageError> {
        let _whole = (!Rows::streams(base) || !Rows::streams(head)).then(lock_whole_decodes);
        Ok(diff_streams(Rows::open(base)?, Rows::open(head)?, options, mask, stored))
    };
    let whole = |stored: bool| -> Result<Pass, image::ImageError> {
        let _whole = lock_whole_decodes();
        Ok(diff_streams(Rows::decoded(base)?, Rows::decoded(head)?, options, mask, stored))
    };
    let (mut stored, mut decode_whole) = (false, false);
    loop {
        let pass = if decode_whole { whole(stored)? } else { streamed(stored)? };
        match pass {
            Ok(done) => return Ok(done),
            // The overlay compresses worse than storing it: written again stored, as the image crate's encoder does.
            Err(Failed::TooLarge) if !stored => stored = true,
            // The streaming decoder gave up part-way through a file: decode both whole, as before, for the image
            // crate's own answer (its pixels, or its error).
            Err(Failed::Rows) if !decode_whole => decode_whole = true,
            Err(Failed::Encode(e)) => return Err(image::ImageError::IoError(e)),
            Err(e) => return Err(image::ImageError::IoError(std::io::Error::other(format!("{e:?}")))),
        }
    }
}

#[derive(Debug)]
enum Failed {
    Rows,
    /// The overlay compresses worse than storing it ([`crate::overlay_png::TooLarge`]).
    TooLarge,
    Encode(std::io::Error),
}

/// One pass over both files: the diff, and the overlay written as it goes (stored uncompressed when `stored`).
fn diff_streams(
    base: Rows<'_>,
    head: Rows<'_>,
    options: DiffOptions,
    mask: &crate::config::ImageMask,
    stored: bool,
) -> Result<(DiffResult, Option<Vec<u8>>), Failed> {
    use crate::overlay_png::{OverlayPng, StoredOverlay};
    let (width, height) = (base.width().max(head.width()), base.height().max(head.height()));
    let (masked, labels): (Vec<_>, Vec<_>) = mask.resolve_labelled(width, height).into_iter().unzip();
    let (mut base, mut head) = (Window::new(base), Window::new(head));
    let (result, png) = if stored {
        let mut png = StoredOverlay::new(width, height).map_err(Failed::Encode)?;
        let result = diff_rows(&mut base, &mut head, options, &masked, |row| png.row(row).map_err(Failed::Encode))?;
        (result, png.finish().map_err(Failed::Encode)?)
    } else {
        let mut png = OverlayPng::new(width, height).map_err(Failed::Encode)?;
        let result = diff_rows(&mut base, &mut head, options, &masked, |row| png.row(row).map_err(Failed::Encode))?;
        (result, png.finish().map_err(Failed::Encode)?.map_err(|_| Failed::TooLarge)?)
    };
    let mut result = result;
    if labels.iter().any(|l| !l.is_empty()) {
        result.masked_labels = labels;
    }
    let identical = result.is_identical();
    Ok((result, (!identical).then_some(png)))
}

/// An image the diff reads pixels from: whole in memory, or a window of rows read from a file.
trait Pixels {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// The pixel at (x, y), inside the image, and within two rows of the row last [`Pixels::prepare`]d.
    fn get(&self, x: u32, y: u32) -> Rgba<u8>;
    /// Make the rows up to two below `y` readable (the anti-aliasing test looks two rows away).
    fn prepare(&mut self, y: u32) -> Result<(), Failed>;
}

struct Whole<'a>(&'a RgbaImage);

impl Pixels for Whole<'_> {
    fn width(&self) -> u32 {
        self.0.width()
    }
    fn height(&self) -> u32 {
        self.0.height()
    }
    fn get(&self, x: u32, y: u32) -> Rgba<u8> {
        *self.0.get_pixel(x, y)
    }
    fn prepare(&mut self, _: u32) -> Result<(), Failed> {
        Ok(())
    }
}

/// The rows a diff of row `y` reads: `y - 2` to `y + 2`, in a ring of five.
const WINDOW: u32 = 5;

struct Window<'a> {
    rows: Rows<'a>,
    buf: Vec<u8>,
    /// How many rows have been read.
    loaded: u32,
}

impl<'a> Window<'a> {
    fn new(rows: Rows<'a>) -> Self {
        let buf = vec![0; rows.width() as usize * 4 * WINDOW as usize];
        Self { rows, buf, loaded: 0 }
    }
}

impl Pixels for Window<'_> {
    fn width(&self) -> u32 {
        self.rows.width()
    }
    fn height(&self) -> u32 {
        self.rows.height()
    }
    fn get(&self, x: u32, y: u32) -> Rgba<u8> {
        debug_assert!(y < self.loaded && y + WINDOW >= self.loaded, "row {y} outside the window");
        let line = self.rows.width() as usize * 4;
        let at = (y % WINDOW) as usize * line + x as usize * 4;
        Rgba([self.buf[at], self.buf[at + 1], self.buf[at + 2], self.buf[at + 3]])
    }
    fn prepare(&mut self, y: u32) -> Result<(), Failed> {
        let through = y.saturating_add(3).min(self.rows.height());
        let line = self.rows.width() as usize * 4;
        while self.loaded < through {
            let row = self.rows.next_row().map_err(|_| Failed::Rows)?;
            let at = (self.loaded % WINDOW) as usize * line;
            self.buf[at..at + line].copy_from_slice(row);
            self.loaded += 1;
            if self.loaded == self.rows.height() {
                self.rows.finish().map_err(|_| Failed::Rows)?;
            }
        }
        Ok(())
    }
}

/// The diff, row by row: each row of the overlay goes to `out` as it's made, and only the changed-tile map (a bit for
/// each 16 px tile) is kept for the regions and fingerprint.
fn diff_rows<B: Pixels, H: Pixels>(
    base: &mut B,
    head: &mut H,
    options: DiffOptions,
    masked: &[Region],
    mut out: impl FnMut(&[u8]) -> Result<(), Failed>,
) -> Result<DiffResult, Failed> {
    let width = base.width().max(head.width());
    let height = base.height().max(head.height());
    let size_changed = (base.width(), base.height()) != (head.width(), head.height());
    let max_delta = 35215.0 * options.threshold * options.threshold;
    let exact = options.threshold <= 0.0;

    let tw = width.div_ceil(TILE);
    let mut tiles = vec![false; (tw * height.div_ceil(TILE)) as usize];
    // The changed tiles in the rows both images have, for the regions (the fingerprint takes them all).
    let shared_height = base.height().min(head.height());
    let mut shared = tiles.clone();
    let mut mask = vec![false; width as usize];
    let mut row = vec![0u8; width as usize * 4];
    let mut changed_pixels = 0u64;
    let mut anti_aliased_pixels = 0u64;
    let mut masked_pixels = 0u64;

    for y in 0..height {
        base.prepare(y)?;
        head.prepare(y)?;
        mask.fill(false);
        for r in masked {
            if y >= r.y && y < r.y.saturating_add(r.height) {
                mask[r.x.min(width) as usize..r.x.saturating_add(r.width).min(width) as usize].fill(true);
            }
        }
        for x in 0..width {
            let a = pixel(base, x, y);
            let b = pixel(head, x, y);
            let shown = b.or(a).unwrap_or(Rgba([255, 255, 255, 255]));
            let (is_changed, is_aa) = match (a, b) {
                (Some(a), Some(b)) if a == b => (false, false),
                (Some(a), Some(b)) => {
                    if exact {
                        (true, false)
                    } else {
                        let delta = color_delta(a, b, false);
                        if delta.abs() <= max_delta {
                            (false, false)
                        } else if options.ignore_anti_aliasing
                            && (antialiased(base, x, y, head) || antialiased(head, x, y, base))
                        {
                            (false, true)
                        } else {
                            (true, false)
                        }
                    }
                }
                // Outside one of the images: the canvas grew or shrank there.
                _ => (true, false),
            };
            let px = if mask[x as usize] {
                if is_changed || is_aa {
                    masked_pixels += 1;
                }
                hatched(shown, x, y)
            } else if is_changed {
                let tile = ((y / TILE) * tw + x / TILE) as usize;
                tiles[tile] = true;
                shared[tile] |= y < shared_height;
                changed_pixels += 1;
                Rgba([255, 0, 0, 255])
            } else if is_aa {
                anti_aliased_pixels += 1;
                Rgba([255, 200, 0, 255])
            } else {
                faded(shown)
            };
            row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&px.0);
        }
        out(&row)?;
    }

    let total = (width as u64 * height as u64).max(1);
    let (regions, fingerprint) = if changed_pixels == 0 {
        (Vec::new(), None)
    } else {
        let regions = if base.width() != head.width() { Vec::new() } else { regions(&shared, width, shared_height) };
        (regions, Some(tile_fingerprint(&tiles, width, height)))
    };

    Ok(DiffResult {
        algorithm: ALGORITHM.to_string(),
        width,
        height,
        size_changed,
        changed_pixels,
        changed_fraction: changed_pixels as f64 / total as f64,
        anti_aliased_pixels,
        regions,
        fingerprint,
        masked: masked.to_vec(),
        masked_pixels,
        masked_labels: Vec::new(),
    })
}

/// A masked pixel in the overlay: diagonal grey stripes over the faded image.
fn hatched(p: Rgba<u8>, x: u32, y: u32) -> Rgba<u8> {
    if (x + y) % 12 < 3 { Rgba([112, 120, 136, 255]) } else { faded(p) }
}

fn pixel(img: &impl Pixels, x: u32, y: u32) -> Option<Rgba<u8>> {
    (x < img.width() && y < img.height()).then(|| img.get(x, y))
}

fn faded(p: Rgba<u8>) -> Rgba<u8> {
    let [r, g, b, a] = p.0;
    let luma = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) * f64::from(a) / 255.0
        + 255.0 * (1.0 - f64::from(a) / 255.0);
    let v = (255.0 - (255.0 - luma) * 0.25) as u8;
    Rgba([v, v, v, 255])
}

fn tile_fingerprint(tiles: &[bool], width: u32, height: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(FINGERPRINT_VERSION.as_bytes());
    h.update(width.to_le_bytes());
    h.update(height.to_le_bytes());
    let bits: Vec<u8> =
        tiles.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |acc, (i, &t)| acc | (u8::from(t) << i))).collect();
    h.update(&bits);
    hex::encode(h.finalize())
}

/// Bounding boxes of connected groups of changed tiles (8-connected), largest first.
fn regions(tiles: &[bool], width: u32, height: u32) -> Vec<Region> {
    let tw = width.div_ceil(TILE) as i64;
    let th = height.div_ceil(TILE) as i64;
    let mut seen = vec![false; tiles.len()];
    let mut out = Vec::new();
    for start in 0..tiles.len() {
        if !tiles[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (tx, ty) = (i as i64 % tw, i as i64 / tw);
            x0 = x0.min(tx);
            y0 = y0.min(ty);
            x1 = x1.max(tx);
            y1 = y1.max(ty);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (tx + dx, ty + dy);
                    if nx < 0 || ny < 0 || nx >= tw || ny >= th {
                        continue;
                    }
                    let n = (ny * tw + nx) as usize;
                    if tiles[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        let x = (x0 as u32) * TILE;
        let y = (y0 as u32) * TILE;
        out.push(Region {
            x,
            y,
            width: (((x1 + 1) as u32) * TILE).min(width) - x,
            height: (((y1 + 1) as u32) * TILE).min(height) - y,
        });
    }
    out.sort_by_key(|r| std::cmp::Reverse(u64::from(r.width) * u64::from(r.height)));
    out.truncate(MAX_REGIONS);
    out
}

fn blend(c: f64, a: f64) -> f64 {
    255.0 + (c - 255.0) * a
}

fn rgb2y(r: f64, g: f64, b: f64) -> f64 {
    r * 0.298_895_31 + g * 0.586_622_47 + b * 0.114_482_23
}
fn rgb2i(r: f64, g: f64, b: f64) -> f64 {
    r * 0.595_977_99 - g * 0.274_176_10 - b * 0.321_801_89
}
fn rgb2q(r: f64, g: f64, b: f64) -> f64 {
    r * 0.211_470_17 - g * 0.522_617_11 + b * 0.311_146_94
}

/// pixelmatch's colour delta: squared YIQ distance, negative when the first pixel is brighter. With `y_only`, just
/// the brightness difference.
fn color_delta(p1: Rgba<u8>, p2: Rgba<u8>, y_only: bool) -> f64 {
    if p1 == p2 {
        return 0.0;
    }
    let [r1, g1, b1, a1] = p1.0.map(f64::from);
    let [r2, g2, b2, a2] = p2.0.map(f64::from);
    let (r1, g1, b1) = if a1 < 255.0 {
        let a = a1 / 255.0;
        (blend(r1, a), blend(g1, a), blend(b1, a))
    } else {
        (r1, g1, b1)
    };
    let (r2, g2, b2) = if a2 < 255.0 {
        let a = a2 / 255.0;
        (blend(r2, a), blend(g2, a), blend(b2, a))
    } else {
        (r2, g2, b2)
    };
    let y1 = rgb2y(r1, g1, b1);
    let y2 = rgb2y(r2, g2, b2);
    let y = y1 - y2;
    if y_only {
        return y;
    }
    let i = rgb2i(r1, g1, b1) - rgb2i(r2, g2, b2);
    let q = rgb2q(r1, g1, b1) - rgb2q(r2, g2, b2);
    let delta = 0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q;
    if y1 > y2 { -delta } else { delta }
}

fn neighbours(img: &impl Pixels, x: u32, y: u32) -> (u32, u32, u32, u32) {
    (x.saturating_sub(1), y.saturating_sub(1), (x + 1).min(img.width() - 1), (y + 1).min(img.height() - 1))
}

/// pixelmatch's anti-aliasing test: is (x, y) in `img` likely an anti-aliased edge pixel?
fn antialiased(img: &impl Pixels, x1: u32, y1: u32, other: &impl Pixels) -> bool {
    if x1 >= img.width() || y1 >= img.height() || x1 >= other.width() || y1 >= other.height() {
        return false;
    }
    let (x0, y0, x2, y2) = neighbours(img, x1, y1);
    let centre = img.get(x1, y1);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    let (mut min, mut max) = (0.0f64, 0.0f64);
    let (mut min_at, mut max_at) = ((0, 0), (0, 0));
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }
            let delta = color_delta(centre, img.get(x, y), true);
            if delta == 0.0 {
                zeroes += 1;
                if zeroes > 2 {
                    return false;
                }
            } else if delta < min {
                min = delta;
                min_at = (x, y);
            } else if delta > max {
                max = delta;
                max_at = (x, y);
            }
        }
    }
    if min == 0.0 || max == 0.0 {
        return false;
    }
    (has_many_siblings(img, min_at.0, min_at.1) && has_many_siblings(other, min_at.0, min_at.1))
        || (has_many_siblings(img, max_at.0, max_at.1) && has_many_siblings(other, max_at.0, max_at.1))
}

fn has_many_siblings(img: &impl Pixels, x1: u32, y1: u32) -> bool {
    if x1 >= img.width() || y1 >= img.height() {
        return false;
    }
    let (x0, y0, x2, y2) = neighbours(img, x1, y1);
    let centre = img.get(x1, y1);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }
            if img.get(x, y) == centre {
                zeroes += 1;
            }
            if zeroes > 2 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
