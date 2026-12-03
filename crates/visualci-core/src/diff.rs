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

/// A masked pixel in the overlay: diagonal grey stripes over the faded image.
fn hatched(p: Rgba<u8>, x: u32, y: u32) -> Rgba<u8> {
    if (x + y) % 12 < 3 { Rgba([112, 120, 136, 255]) } else { faded(p) }
}

fn pixel(img: &RgbaImage, x: u32, y: u32) -> Option<Rgba<u8>> {
    (x < img.width() && y < img.height()).then(|| *img.get_pixel(x, y))
}

fn faded(p: Rgba<u8>) -> Rgba<u8> {
    let [r, g, b, a] = p.0;
    let luma = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) * f64::from(a) / 255.0
        + 255.0 * (1.0 - f64::from(a) / 255.0);
    let v = (255.0 - (255.0 - luma) * 0.25) as u8;
    Rgba([v, v, v, 255])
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

fn neighbours(img: &RgbaImage, x: u32, y: u32) -> (u32, u32, u32, u32) {
    (x.saturating_sub(1), y.saturating_sub(1), (x + 1).min(img.width() - 1), (y + 1).min(img.height() - 1))
}

/// pixelmatch's anti-aliasing test: is (x, y) in `img` likely an anti-aliased edge pixel?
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

#[cfg(test)]
mod tests {
    use super::*;

    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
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
}
