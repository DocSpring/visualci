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
//! Masked areas (an ignore rule's `region` and `rects`) are left out: a pixel there is never counted as changed, nor
//! part of a region or the fingerprint. The overlay hatches them, and the result lists them with the changed pixels
//! they hid.

use image::{Rgba, RgbaImage};

use crate::image_hash::{Rows, lock_whole_decodes};
use serde::{Deserialize, Serialize};

pub const ALGORITHM: &str = "vci-diff-1";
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
                tiles[((y / TILE) * tw + x / TILE) as usize] = true;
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
        (regions(&tiles, width, height), Some(tile_fingerprint(&tiles, width, height)))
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
    h.update(ALGORITHM.as_bytes());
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
mod tests {
    use super::*;

    /// The diff as it was before it read images a row at a time (VISUALCI-PROD-SERVER-6), kept as the oracle the
    /// streaming diff must match exactly.
    mod reference {
        use super::super::*;

        pub fn diff_masked(
            base: &RgbaImage,
            head: &RgbaImage,
            options: DiffOptions,
            masked: &[Region],
        ) -> (DiffResult, RgbaImage) {
            let width = base.width().max(head.width());
            let height = base.height().max(head.height());
            let mut mask = vec![false; (width as usize) * (height as usize)];
            for r in masked {
                for y in r.y..(r.y.saturating_add(r.height)).min(height) {
                    for x in r.x..(r.x.saturating_add(r.width)).min(width) {
                        mask[(y * width + x) as usize] = true;
                    }
                }
            }
            let size_changed = base.dimensions() != head.dimensions();
            let max_delta = 35215.0 * options.threshold * options.threshold;
            let exact = options.threshold <= 0.0;

            let mut overlay = RgbaImage::new(width, height);
            let mut changed = vec![false; (width as usize) * (height as usize)];
            let mut changed_pixels = 0u64;
            let mut anti_aliased_pixels = 0u64;
            let mut masked_pixels = 0u64;

            for y in 0..height {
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
                    let out = if mask[(y * width + x) as usize] {
                        if is_changed || is_aa {
                            masked_pixels += 1;
                        }
                        hatched(shown, x, y)
                    } else if is_changed {
                        changed[(y * width + x) as usize] = true;
                        changed_pixels += 1;
                        Rgba([255, 0, 0, 255])
                    } else if is_aa {
                        anti_aliased_pixels += 1;
                        Rgba([255, 200, 0, 255])
                    } else {
                        faded(shown)
                    };
                    overlay.put_pixel(x, y, out);
                }
            }

            let total = (width as u64 * height as u64).max(1);
            let (regions, fingerprint) = if changed_pixels == 0 {
                (Vec::new(), None)
            } else {
                let tiles = tile_map(&changed, width, height);
                (regions(&tiles, width, height), Some(tile_fingerprint(&tiles, width, height)))
            };

            let result = DiffResult {
                masked_labels: Vec::new(),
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
            };
            (result, overlay)
        }

        fn pixel(img: &RgbaImage, x: u32, y: u32) -> Option<Rgba<u8>> {
            (x < img.width() && y < img.height()).then(|| *img.get_pixel(x, y))
        }

        fn tile_map(changed: &[bool], width: u32, height: u32) -> Vec<bool> {
            let tw = width.div_ceil(TILE);
            let th = height.div_ceil(TILE);
            let mut tiles = vec![false; (tw * th) as usize];
            for y in 0..height {
                for x in 0..width {
                    if changed[(y * width + x) as usize] {
                        tiles[((y / TILE) * tw + x / TILE) as usize] = true;
                    }
                }
            }
            tiles
        }

        fn neighbours(img: &RgbaImage, x: u32, y: u32) -> (u32, u32, u32, u32) {
            (x.saturating_sub(1), y.saturating_sub(1), (x + 1).min(img.width() - 1), (y + 1).min(img.height() - 1))
        }

        fn antialiased(img: &RgbaImage, x1: u32, y1: u32, other: &RgbaImage) -> bool {
            if x1 >= img.width() || y1 >= img.height() || x1 >= other.width() || y1 >= other.height() {
                return false;
            }
            let (x0, y0, x2, y2) = neighbours(img, x1, y1);
            let centre = *img.get_pixel(x1, y1);
            let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
            let (mut min, mut max) = (0.0f64, 0.0f64);
            let (mut min_at, mut max_at) = ((0, 0), (0, 0));
            for x in x0..=x2 {
                for y in y0..=y2 {
                    if x == x1 && y == y1 {
                        continue;
                    }
                    let delta = color_delta(centre, *img.get_pixel(x, y), true);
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

        fn has_many_siblings(img: &RgbaImage, x1: u32, y1: u32) -> bool {
            if x1 >= img.width() || y1 >= img.height() {
                return false;
            }
            let (x0, y0, x2, y2) = neighbours(img, x1, y1);
            let centre = *img.get_pixel(x1, y1);
            let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
            for x in x0..=x2 {
                for y in y0..=y2 {
                    if x == x1 && y == y1 {
                        continue;
                    }
                    if *img.get_pixel(x, y) == centre {
                        zeroes += 1;
                    }
                    if zeroes > 2 {
                        return true;
                    }
                }
            }
            false
        }
    }

    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
    }

    /// A page-like image: flat blocks with soft (anti-aliased) edges, some see-through pixels, and noise.
    fn sample(w: u32, h: u32, seed: u64) -> RgbaImage {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut img = white(w, h);
        for _ in 0..(w * h / 40).max(3) {
            let (x0, y0) = ((rand() % u64::from(w)) as u32, (rand() % u64::from(h)) as u32);
            let (bw, bh) = (1 + (rand() % 9) as u32, 1 + (rand() % 5) as u32);
            let v = (rand() % 256) as u8;
            let colour = match rand() % 4 {
                0 => Rgba([v, v, v, 255]),
                1 => Rgba([v, 255 - v, 90, 255]),
                2 => Rgba([v, v, v, (rand() % 256) as u8]),
                _ => Rgba([0, 0, 0, 255]),
            };
            for y in y0..(y0 + bh).min(h) {
                for x in x0..(x0 + bw).min(w) {
                    let edge = x == x0 || y == y0 || x + 1 == x0 + bw || y + 1 == y0 + bh;
                    let c = if edge {
                        let [r, g, b, a] = colour.0;
                        Rgba([r / 2 + 127, g / 2 + 127, b / 2 + 127, a])
                    } else {
                        colour
                    };
                    img.put_pixel(x, y, c);
                }
            }
        }
        img
    }

    /// `base` changed: some pixels shifted by one (as anti-aliasing moves), some faintly, some blocks replaced, at the
    /// canvas size given.
    fn changed(base: &RgbaImage, w: u32, h: u32, seed: u64) -> RgbaImage {
        let other = sample(w, h, seed + 1000);
        let mut head = white(w, h);
        for y in 0..h {
            for x in 0..w {
                let p =
                    if x < base.width() && y < base.height() { *base.get_pixel(x, y) } else { *other.get_pixel(x, y) };
                let pick = (x * 7 + y * 13 + seed as u32) % 97;
                let p = match pick {
                    0..=2 if x + 1 < base.width() && y < base.height() => *base.get_pixel(x + 1, y),
                    3 => Rgba([p.0[0].saturating_sub(4), p.0[1], p.0[2], p.0[3]]),
                    4 => *other.get_pixel(x, y),
                    _ => p,
                };
                head.put_pixel(x, y, p);
            }
        }
        head
    }

    fn png_of(img: &RgbaImage, rgb: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if rgb {
            image::DynamicImage::ImageRgba8(img.clone())
                .to_rgb8()
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
        } else {
            img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        }
        out
    }

    #[test]
    fn the_row_by_row_diff_matches_the_whole_image_diff_exactly() {
        use crate::config::{Edges, ImageMask, Rect};
        let sizes =
            [((40, 30), (40, 30)), ((37, 52), (37, 49)), ((64, 64), (70, 60)), ((1, 9), (1, 9)), ((9, 1), (9, 2))];
        let options = [
            DiffOptions::EXACT,
            DiffOptions::BROWSER,
            DiffOptions { threshold: 0.05, ignore_anti_aliasing: false },
            DiffOptions { threshold: 0.3, ignore_anti_aliasing: true },
        ];
        let masks = [
            ImageMask::default(),
            ImageMask { rects: vec![Rect { x: 5, y: 3, width: 20, height: 8 }], ..Default::default() },
            ImageMask {
                edges: vec![Edges { top: Some(4), bottom: None, left: None, right: Some(6) }],
                rects: vec![Rect { x: 50, y: 50, width: 100, height: 100 }],
                text: vec![crate::pdf_text::TextMask { x: 10, y: 20, width: 30, height: 12, pattern: "\\d+".into() }],
            },
        ];
        let (mut cases, mut seen_aa, mut seen_masked, mut seen_changed) = (0, false, false, false);
        for (seed, &((bw, bh), (hw, hh))) in sizes.iter().enumerate() {
            let base = sample(bw, bh, seed as u64);
            let head = changed(&base, hw, hh, seed as u64);
            for rgb in [false, true] {
                let (base_png, head_png) = (png_of(&base, rgb), png_of(&head, rgb));
                let decode = |b: &[u8]| crate::image_hash::decode(b).unwrap().to_rgba8();
                let (base_px, head_px) = (decode(&base_png), decode(&head_png));
                for o in options {
                    for mask in &masks {
                        let masked = mask.resolve(bw.max(hw), bh.max(hh));
                        let (want, want_overlay) = reference::diff_masked(&base_px, &head_px, o, &masked);
                        let want_json = serde_json::to_string(&want).unwrap();
                        seen_aa |= want.anti_aliased_pixels > 0;
                        seen_masked |= want.masked_pixels > 0;
                        seen_changed |= want.changed_pixels > 0;

                        let (got, overlay) = diff_masked(&base_px, &head_px, o, &masked);
                        assert_eq!(serde_json::to_string(&got).unwrap(), want_json);
                        assert_eq!(overlay.as_raw(), want_overlay.as_raw());

                        let (mut got, png) = diff_files(&base_png, &head_png, o, mask).unwrap();
                        let labels = std::mem::take(&mut got.masked_labels);
                        let want_labels: Vec<String> =
                            mask.resolve_labelled(bw.max(hw), bh.max(hh)).into_iter().map(|(_, l)| l).collect();
                        let labelled = want_labels.iter().any(|l| !l.is_empty());
                        assert_eq!(labels, if labelled { want_labels } else { Vec::new() });
                        assert_eq!(serde_json::to_string(&got).unwrap(), want_json, "{bw}x{bh} {o:?} {mask:?}");
                        assert_eq!(png.is_some(), !want.is_identical());
                        if let Some(png) = png {
                            // The same bytes the image crate's encoder wrote for the whole overlay before.
                            let mut want_png = Vec::new();
                            want_overlay
                                .write_to(&mut std::io::Cursor::new(&mut want_png), image::ImageFormat::Png)
                                .unwrap();
                            assert!(png == want_png, "{bw}x{bh} {o:?} {mask:?}: the overlay's bytes differ");
                        }
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 5 * 2 * 4 * 3);
        assert!(seen_aa && seen_masked && seen_changed, "the cases cover anti-aliasing, masks and changes");
    }

    #[test]
    fn identical_files_have_no_overlay_and_a_bad_file_is_the_decoders_error() {
        let img = sample(30, 20, 7);
        let png = png_of(&img, false);
        let (r, overlay) = diff_files(&png, &png, DiffOptions::EXACT, &Default::default()).unwrap();
        assert!(r.is_identical() && overlay.is_none());

        // A truncated PNG (in its pixels, or just its end): its header streams, the rest doesn't. The error is the image
        // crate's, as before.
        for n in [30, 12] {
            let cut = &png[..png.len() - n];
            let want = crate::image_hash::decode(cut).map(|_| ()).unwrap_err().to_string();
            let got =
                diff_files(&png, cut, DiffOptions::EXACT, &Default::default()).map(|_| ()).unwrap_err().to_string();
            assert_eq!(got, want);
        }
        assert!(diff_files(b"not an image", &png, DiffOptions::EXACT, &Default::default()).is_err());
    }

    /// `img` as an interlaced (Adam7) RGBA PNG, which no encoder at hand writes.
    fn interlaced_png_of(img: &RgbaImage) -> Vec<u8> {
        const PASSES: [(u32, u32, u32, u32); 7] =
            [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];
        let mut raw = Vec::new();
        for (x0, y0, dx, dy) in PASSES {
            if x0 >= img.width() || y0 >= img.height() {
                continue;
            }
            for y in (y0..img.height()).step_by(dy as usize) {
                raw.push(0);
                for x in (x0..img.width()).step_by(dx as usize) {
                    raw.extend_from_slice(&img.get_pixel(x, y).0);
                }
            }
        }
        let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
            out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32fast::hash(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        };
        let mut header = Vec::new();
        header.extend_from_slice(&img.width().to_be_bytes());
        header.extend_from_slice(&img.height().to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 1]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut out, b"IHDR", &header);
        chunk(&mut out, b"IDAT", &fdeflate::compress_to_vec(&raw));
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// An interlaced PNG doesn't stream: it's decoded whole, and compares exactly as its plain twin.
    #[test]
    fn an_interlaced_png_compares_as_its_plain_twin() {
        let (base, head) = (sample(37, 29, 3), sample(37, 29, 4));
        let interlaced = interlaced_png_of(&base);
        assert!(!Rows::streams(&interlaced));
        assert_eq!(crate::image_hash::decode(&interlaced).unwrap().to_rgba8(), base, "the test's file is right");
        let want = diff_files(&png_of(&base, false), &png_of(&head, false), DiffOptions::EXACT, &Default::default());
        let got = diff_files(&interlaced, &png_of(&head, false), DiffOptions::EXACT, &Default::default());
        let (want, got) = (want.unwrap(), got.unwrap());
        assert!(!want.0.is_identical());
        assert_eq!(serde_json::to_string(&got.0).unwrap(), serde_json::to_string(&want.0).unwrap());
        assert_eq!(got.1, want.1);
        assert_eq!(
            crate::image_hash::info(&interlaced).unwrap(),
            crate::image_hash::info(&png_of(&base, false)).unwrap()
        );
    }

    #[test]
    fn identical_images() {
        let (r, _) = diff(&white(40, 40), &white(40, 40), DiffOptions::EXACT);
        assert!(r.is_identical());
        assert!(r.fingerprint.is_none());
    }

    #[test]
    fn exact_mode_catches_one_faint_pixel() {
        let base = white(1200, 1600);
        let mut head = base.clone();
        head.put_pixel(500, 700, Rgba([250, 250, 250, 255]));
        let (r, overlay) = diff(&base, &head, DiffOptions::EXACT);
        assert_eq!(r.changed_pixels, 1);
        assert!(r.exceeds(0.0));
        assert!(!r.exceeds(0.000001));
        assert_eq!(r.regions, vec![Region { x: 496, y: 688, width: 16, height: 16 }]);
        assert_eq!(*overlay.get_pixel(500, 700), Rgba([255, 0, 0, 255]));
    }

    #[test]
    fn changes_inside_the_mask_are_left_out() {
        let base = RgbaImage::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
        let mut head = base.clone();
        // A change at the bottom only: inside a 16 px bottom band.
        head.put_pixel(10, 60, Rgba([0, 0, 0, 255]));
        head.put_pixel(40, 50, Rgba([0, 0, 0, 255]));
        let band = [Region { x: 0, y: 48, width: 64, height: 16 }];
        let (r, overlay) = diff_masked(&base, &head, DiffOptions::EXACT, &band);
        assert!(r.is_identical(), "{r:?}");
        assert_eq!((r.changed_pixels, r.masked_pixels, r.fingerprint.clone()), (0, 2, None));
        assert!(r.regions.is_empty());
        assert_eq!(r.masked, band);
        assert_eq!(*overlay.get_pixel(0, 48), Rgba([112, 120, 136, 255]), "masked pixels are hatched");

        // Another change outside it: only that one is a region, and the fingerprint is the same as the change alone.
        head.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
        let (r, _) = diff_masked(&base, &head, DiffOptions::EXACT, &band);
        assert_eq!((r.changed_pixels, r.masked_pixels), (1, 2));
        assert_eq!(r.regions, vec![Region { x: 0, y: 0, width: 16, height: 16 }]);
        let mut alone = base.clone();
        alone.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
        let (a, _) = diff(&base, &alone, DiffOptions::EXACT);
        assert_eq!(r.fingerprint, a.fingerprint);

        // Without the mask, all three count.
        let (r, _) = diff(&base, &head, DiffOptions::EXACT);
        assert_eq!((r.changed_pixels, r.masked_pixels, r.regions.len()), (3, 0, 3));
    }

    #[test]
    fn perceptual_mode_ignores_faint_changes() {
        let base = white(100, 100);
        let mut head = base.clone();
        head.put_pixel(50, 50, Rgba([250, 250, 250, 255]));
        let (r, _) = diff(&base, &head, DiffOptions::BROWSER);
        assert_eq!(r.changed_pixels, 0);
    }

    #[test]
    fn size_change() {
        let (r, _) = diff(&white(10, 10), &white(10, 12), DiffOptions::EXACT);
        assert!(r.size_changed);
        assert_eq!(r.changed_pixels, 20);
        assert_eq!((r.width, r.height), (10, 12));
    }

    #[test]
    fn same_change_same_fingerprint() {
        let base = white(64, 64);
        let mut a = base.clone();
        a.put_pixel(10, 10, Rgba([0, 0, 0, 255]));
        let mut b = base.clone();
        b.put_pixel(12, 11, Rgba([0, 0, 0, 255]));
        let (ra, _) = diff(&base, &a, DiffOptions::EXACT);
        let (rb, _) = diff(&base, &b, DiffOptions::EXACT);
        assert_eq!(ra.fingerprint, rb.fingerprint);
    }

    #[test]
    fn a_pair_too_far_apart_in_shape_is_refused_with_why() {
        // Each within the limits, but a 65,535 x 1 baseline against a 1 x 65,535 head is a 4.3 billion pixel canvas.
        let (wide, tall) = (png_of(&white(65_535, 1), false), png_of(&white(1, 65_535), false));
        let e = diff_files(&wide, &tall, DiffOptions::EXACT, &Default::default()).unwrap_err().to_string();
        assert!(e.contains("65535x65535 canvas, past the 1200 million pixels"), "{e}");
    }

    #[test]
    fn a_very_wide_pair_is_compared_and_its_change_found() {
        // A one-line music score (alphaTab), 24,000 x 500: a bar near its far end changed.
        let base = white(24_000, 500);
        let mut head = base.clone();
        for x in 23_000..23_040 {
            for y in 200..260 {
                head.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        let (result, overlay) =
            diff_files(&png_of(&base, false), &png_of(&head, false), DiffOptions::EXACT, &Default::default()).unwrap();
        assert_eq!((result.width, result.height, result.changed_pixels), (24_000, 500, 40 * 60));
        let r = &result.regions[0];
        assert!(r.x <= 23_000 && r.x + r.width >= 23_040 && r.y <= 200 && r.y + r.height >= 260, "{r:?}");
        let overlay = image::load_from_memory(&overlay.unwrap()).unwrap();
        assert_eq!((overlay.width(), overlay.height()), (24_000, 500));
    }
}
