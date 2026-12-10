//! Faint areas: a solid block of pixels that all changed a little, each under the threshold. A threshold is there for
//! what a renderer varies between runs (anti-aliasing, scattered noise a pixel or two wide), but a fill that changed
//! from one light grey to white differs by less than 0.1 everywhere, and still changed: docspring/fleetlayer build 2798
//! missed a text box's fill going from #F0F2F5 to white, about 960 × 112 px, under its 0.1.
//!
//! So before the diff, a pass finds the 16 px tiles where at least three quarters of the pixels differ faintly (by
//! more than [`FLOOR`], about 4 grey levels, and no more than the threshold). Groups of at least [`MIN_TILES`]
//! touching tiles are faint areas: in them a faint pixel counts as changed, and each area's box is in
//! [`crate::diff::DiffResult::faint`]. Run-to-run noise never fills tiles like this (none in docspring/docspring's
//! flaky browser snapshots or the I-9 pair), and a change smaller than four tiles is left to the threshold.

use image::Rgba;

use crate::diff::{DiffOptions, Failed, Pixels, Region, TILE, color_delta, fill_mask, pixel};

/// The smallest colour difference that counts toward a faint area: pixelmatch's squared YIQ delta for about 4 grey
/// levels. Smaller ones are dithering and rounding, which a gradient or a shadow can vary across a whole area.
pub(crate) const FLOOR: f64 = 8.0;
/// A tile is faint when this share of its pixels (in percent) are.
const SHARE: u32 = 75;
/// The fewest touching faint tiles that make an area: 1,024 px, a 32 × 32 block.
const MIN_TILES: usize = 4;

/// The faint areas of a diff: which tiles are in one, and each area's box.
pub(crate) struct Faint {
    columns: u32,
    tiles: Vec<bool>,
    pub(crate) areas: Vec<Region>,
}

impl Faint {
    /// None: an exact comparison has no faint pixels.
    pub(crate) fn none() -> Self {
        Self { columns: 0, tiles: Vec::new(), areas: Vec::new() }
    }

    /// Whether the pixel (x, y) is in a faint area. The tiles cover only the rows and columns both images have, and a
    /// moved block's rows can go past them (compared with the baseline rows they came from): those are never faint
    /// (VISUALCI-PROD-SERVER-M).
    pub(crate) fn at(&self, x: u32, y: u32) -> bool {
        let (column, row) = (x / TILE, y / TILE);
        !self.areas.is_empty()
            && column < self.columns
            && self.tiles.get((row * self.columns + column) as usize).copied().unwrap_or(false)
    }
}

/// Whether two pixels differ faintly: more than [`FLOOR`], and no more than the threshold.
pub(crate) fn faint(a: Rgba<u8>, b: Rgba<u8>, options: DiffOptions) -> bool {
    let delta = color_delta(a, b, false).abs();
    delta > FLOOR && delta <= 35215.0 * options.threshold * options.threshold
}

/// The faint areas of two images, each row compared as the diff compares it: a moved block's with the baseline row
/// it came from (`shifted`, a second reader of the baseline). Masked pixels never count.
pub(crate) fn find<B: Pixels, H: Pixels>(
    base: &mut B,
    head: &mut H,
    options: DiffOptions,
    (blocks, mut shifted): (&[crate::moves::Moved], Option<&mut B>),
    masked: &[Region],
) -> Result<Faint, Failed> {
    if options.threshold <= 0.0 {
        return Ok(Faint::none());
    }
    let (width, height) = (base.width().min(head.width()), base.height().min(head.height()));
    let (columns, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
    let mut counts = vec![0u32; (columns * rows) as usize];
    let mut mask = vec![false; width as usize];
    for y in 0..height {
        base.prepare(y)?;
        head.prepare(y)?;
        fill_mask(&mut mask, masked, y);
        let from = crate::moves::view_at(blocks, y, shifted.as_deref_mut())?;
        for x in (0..width).filter(|&x| !mask[x as usize]) {
            let a = match &from {
                Some(from) => pixel(from, x, y),
                None => pixel(base, x, y),
            };
            if let (Some(a), Some(b)) = (a, pixel(head, x, y))
                && a != b
                && faint(a, b, options)
            {
                counts[((y / TILE) * columns + x / TILE) as usize] += 1;
            }
        }
    }
    let full: Vec<bool> = counts
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let (tx, ty) = (i as u32 % columns, i as u32 / columns);
            let area = TILE.min(width - tx * TILE) * TILE.min(height - ty * TILE);
            n * 100 >= area * SHARE
        })
        .collect();
    let (tiles, areas) = groups(&full, columns, rows, (width, height));
    Ok(Faint { columns, tiles, areas })
}

/// The tiles in groups of at least [`MIN_TILES`] touching (4-connected) faint tiles, and each group's box in pixels,
/// clipped to the `size` compared.
fn groups(full: &[bool], columns: u32, rows: u32, (width, height): (u32, u32)) -> (Vec<bool>, Vec<Region>) {
    let mut kept = vec![false; full.len()];
    let mut seen = vec![false; full.len()];
    let mut areas = Vec::new();
    for start in 0..full.len() {
        if !full[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        let (mut stack, mut group) = (vec![start], Vec::new());
        while let Some(i) = stack.pop() {
            group.push(i);
            let (tx, ty) = (i as u32 % columns, i as u32 / columns);
            let neighbours = [
                (tx > 0).then(|| i - 1),
                (tx + 1 < columns).then(|| i + 1),
                (ty > 0).then(|| i - columns as usize),
                (ty + 1 < rows).then(|| i + columns as usize),
            ];
            for j in neighbours.into_iter().flatten() {
                if full[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if group.len() < MIN_TILES {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for &i in &group {
            kept[i] = true;
            let (tx, ty) = (i as u32 % columns, i as u32 / columns);
            (x0, y0, x1, y1) = (x0.min(tx), y0.min(ty), x1.max(tx), y1.max(ty));
        }
        let (x, y) = (x0 * TILE, y0 * TILE);
        let (right, bottom) = (((x1 + 1) * TILE).min(width), ((y1 + 1) * TILE).min(height));
        areas.push(Region { x, y, width: right - x, height: bottom - y });
    }
    areas.sort_by_key(|r| std::cmp::Reverse(u64::from(r.width) * u64::from(r.height)));
    (kept, areas)
}

/// "a faint change across 960 × 112 px", or with several areas "faint changes across 3 areas", for a summary line.
#[must_use]
pub fn describe(areas: &[Region]) -> Option<String> {
    match areas {
        [] => None,
        [one] => Some(format!("a faint change across {} × {} px", one.width, one.height)),
        many => Some(format!("faint changes across {} areas", many.len())),
    }
}

#[cfg(test)]
#[path = "faint_tests.rs"]
mod tests;
