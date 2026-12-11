//! Moved blocks a fraction of a pixel off (sc-12478). A PDF page's content moves by a distance in points, which at the
//! render's DPI is rarely a whole number of pixels (a point is about 1.94 px at 140 dpi). Every glyph is then
//! anti-aliased afresh, no row matches a row of the baseline, and [`crate::moves::blocks`] finds nothing: a line added
//! near the top showed the whole page as changed.
//!
//! Here each row's ink is summed in [`BANDS`] column bands, each run of drawn rows is placed in the baseline at a
//! shift in eighths of a pixel, and runs that moved by the same shift make a block, as in [`crate::moves`].
//!
//! A block's pixels are still compared, with the baseline drawn at that shift: each of its rows a blend of the two rows
//! it falls between. Rasterising isn't linear (a thin stroke that straddled two rows can land in one), so one pixel
//! alone can't be held to the blend. A pixel counts as changed when the ink in its column over four rows differs from
//! the baseline's by more than drawing explains ([`WINDOW_INK`]), or when its 16 px tile's ink does ([`TILE_INK`]) and
//! the pixel itself differs ([`PIXEL`]). So a glyph added, removed or recoloured inside a block still shows.
//!
//! Only exact diffs (a document's default) of images of the same width decoded whole use it: a page at the usual DPI
//! (an A4 page at 140 dpi is 1.9 million pixels).

use image::{Rgba, RgbaImage};
use std::cell::Cell;

use crate::moves::{MAX_BLOCKS, MAX_GAP, MIN_ROWS, Moved};

/// Column bands a row's ink is summed in: enough to tell lines of text apart, few enough to place a run quickly.
const BANDS: usize = 32;
/// A run matches where its ink differs from the baseline's by at most this much of its ink. The runs of build 5's page
/// in `tests/fixtures/moves` differ by 0.03 to 0.12 at their shift and by about 1 anywhere else.
const ACCEPT: f64 = 0.25;
/// A row holding no more ink than four dark pixels is blank between runs: a thin vertical rule (a table's border)
/// through the gaps between lines doesn't join them into one run that matches nowhere.
const DRAWN: u32 = 4 * 255;
/// Runs of fewer rows (a rule, a lone dot) are too plain to place: they neither make a block nor break one.
const MIN_RUN: usize = 6;
/// How far a run is looked for, in whole pixels.
const MAX_SHIFT: i64 = 512;
/// How many rows the search may weigh in all (each a row of [`BANDS`] sums at one shift) before it gives up: a count of
/// work, not a time, so a page gives the same blocks on any machine at any load. A page that needs more isn't a few
/// moved blocks. Four million is about a full search of every row of a 4,000-row page.
const BUDGET: u64 = 4_000_000;
/// Runs whose shifts differ by at most this many eighths of a pixel are one block's.
const SAME: i64 = 2;
/// A block is at least this many runs that moved together: one line placed alone may only look like another line.
const MIN_RUNS: usize = 2;
/// The most a pixel's column of four rows may hold more or less ink than the baseline's there, in levels of one
/// channel (out of 4 x 255). Drawing at a new offset moves up to about 100 on build 5's page.
const WINDOW_INK: i64 = 128;
/// The most a 16 px tile's ink may differ from the baseline's, in levels of one channel: this much for a full tile,
/// and this share of the ink it holds. Drawing moves a dense tile's ink about 2%; recolouring a line, about 12%.
const TILE_INK: (i64, i64) = (400, 4);
/// In a tile whose ink changed, a pixel this many levels off the baseline's blend counts as changed.
const PIXEL: i64 = 24;
const TILE: u32 = 16;

type Profile = [u32; BANDS];

/// Blocks of `head` found in `base` a fraction of a pixel off, top to bottom, with which of their pixels changed, in
/// place of `blocks` (the exact alignment's) when they cover more rows. Only when the diff is exact and the two differ
/// at the same width. A few rows can match exactly by chance on a page that moved by a fraction (blank rows and a
/// rule), so the exact alignment finding something doesn't settle it.
pub(crate) fn add(
    base: &RgbaImage,
    head: &RgbaImage,
    exact: bool,
    blocks: Vec<Moved>,
) -> (Vec<Moved>, Option<Changes>) {
    if !exact || base.width() != head.width() || base.as_raw() == head.as_raw() {
        return (blocks, None);
    }
    let rows = |b: &[Moved]| b.iter().map(|m| u64::from(m.height)).sum::<u64>();
    let found = find(base, head);
    if rows(&found) <= rows(&blocks) {
        return (blocks, None);
    }
    let changes = changes(base, head, &found);
    (found, Some(changes))
}

/// A pixel's ink: its darkness on white, 0 to 255.
fn ink(px: Rgba<u8>) -> u32 {
    let [r, g, b, a] = px.0.map(u32::from);
    let y = (299 * r + 587 * g + 114 * b) / 1000;
    255 - (y * a + 255 * (255 - a)) / 255
}

fn profiles(img: &RgbaImage) -> Vec<Profile> {
    let width = img.width().max(1) as usize;
    img.rows()
        .map(|row| {
            let mut p = [0u32; BANDS];
            for (x, px) in row.enumerate() {
                p[x * BANDS / width] += ink(*px);
            }
            p
        })
        .collect()
}

/// How far `rows` of the head are from the baseline moved by `t` eighths of a pixel (down when positive): their ink's
/// difference over their ink. Once it's past `over` it stops adding up and says so, for a search that has a better
/// shift already.
fn error(base: &[Profile], head: &[Profile], rows: std::ops::Range<usize>, t: i64, over: f64, work: &Cell<u64>) -> f64 {
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| base.get(i));
    let ink: u64 = head[rows.clone()].iter().flatten().map(|&v| 8 * u64::from(v)).sum();
    let stop = (over * ink.max(1) as f64).min(u64::MAX as f64) as u64;
    let mut off = 0u64;
    for y in rows {
        work.set(work.get() + 1);
        let pos = i64::try_from(y).unwrap_or(i64::MAX) * 8 - t;
        let (i, w) = (pos.div_euclid(8), pos.rem_euclid(8).unsigned_abs());
        let (a, b) = (at(i), at(i + 1));
        for k in 0..BANDS {
            let v = (8 - w) * a.map_or(0, |p| u64::from(p[k])) + w * b.map_or(0, |p| u64::from(p[k]));
            off += (8 * u64::from(head[y][k])).abs_diff(v);
        }
        if off > stop {
            return f64::INFINITY;
        }
    }
    off as f64 / ink.max(1) as f64
}

/// Where a run of the head's rows came from, in eighths of a pixel: where it is, else near the shift the run above it
/// took, else the best shift within [`MAX_SHIFT`]. `None` when nothing matches well enough.
fn place(
    base: &[Profile],
    head: &[Profile],
    rows: std::ops::Range<usize>,
    hint: Option<i64>,
    work: &Cell<u64>,
) -> Option<i64> {
    let e = |t, over| error(base, head, rows.clone(), t, over, work);
    if e(0, ACCEPT) <= ACCEPT {
        return Some(0);
    }
    let best = |around: i64, reach: i64, step: i64| {
        (-reach..=reach).map(|k| around + k * step).fold(None, |best: Option<(f64, i64)>, t| {
            let err = e(t, best.map_or(f64::INFINITY, |b| b.0));
            if best.is_some_and(|b| b.0 <= err) { best } else { Some((err, t)) }
        })
    };
    let near = hint.and_then(|h| best(h, SAME, 1)).filter(|(err, _)| *err <= ACCEPT);
    let (err, t) = near.or_else(|| best(0, MAX_SHIFT, 8).and_then(|(_, whole)| best(whole, 7, 1)))?;
    (err <= ACCEPT).then_some(t)
}

/// The head's blocks that match the baseline a fraction of a pixel off ([`Moved::fraction`]), top to bottom.
fn find(base: &RgbaImage, head: &RgbaImage) -> Vec<Moved> {
    let (b, h) = (profiles(base), profiles(head));
    // The rows weighed so far, against [`BUDGET`]: the profiles are one pass over the pixels, as the diff is
    let work = Cell::new(0u64);
    let drawn: Vec<bool> = h.iter().map(|p| p.iter().sum::<u32>() > DRAWN).collect();
    let inked: Vec<bool> = h.iter().map(|p| p.iter().any(|&v| v > 0)).collect();
    // (first row, past the last row, shift in eighths, runs)
    let mut spans: Vec<(usize, usize, i64, usize)> = Vec::new();
    // Drawn rows since the last span's end that weren't placed with it: blank rows neither make a block nor break one
    let (mut y, mut hint, mut unplaced) = (0, None, 0);
    while y < h.len() {
        if !drawn[y] {
            y += 1;
            continue;
        }
        let start = y;
        while y < h.len() && drawn[y] {
            y += 1;
        }
        if work.get() > BUDGET {
            return Vec::new();
        }
        let placed = if y - start < MIN_RUN { None } else { place(&b, &h, start..y, hint, &work) };
        let Some(t) = placed else {
            unplaced += y - start;
            continue;
        };
        hint = Some(t);
        match spans.last_mut() {
            Some((_, end, s, runs)) if (t - *s).abs() <= SAME && unplaced <= MAX_GAP => (*end, *runs) = (y, *runs + 1),
            _ => spans.push((start, y, t, 1)),
        }
        unplaced = 0;
    }
    let mut out = Vec::new();
    for (mut start, mut end, t, _) in spans.into_iter().filter(|s| s.3 >= MIN_RUNS) {
        // A block must move at least half a pixel, to be drawn somewhere else
        let dy = (t as f64 / 8.0).round() as i64;
        // Its faint first and last rows (the tops of capitals, the ends of descenders) are its too
        while start > 0 && inked[start - 1] {
            start -= 1;
        }
        while end < h.len() && inked[end] {
            end += 1;
        }
        // The blank rows it left behind are its too (below it when it moved up, above it when it moved down): there the
        // baseline still has its old place's ink, and the head has the blank it moved away from
        let reach = usize::try_from(dy.unsigned_abs() + 1).unwrap_or(usize::MAX);
        if dy < 0 {
            let stop = end.saturating_add(reach).min(h.len());
            while end < stop && !inked[end] {
                end += 1;
            }
        } else {
            let stop = start.saturating_sub(reach);
            while start > stop && !inked[start - 1] {
                start -= 1;
            }
        }
        let (Ok(y), Ok(height), Ok(dy32), Ok(fraction)) =
            (u32::try_from(start), u32::try_from(end - start), i32::try_from(dy), i8::try_from(t - dy * 8))
        else {
            continue;
        };
        // A whole pixel's move is the exact alignment's: its rows match exactly, or something in them changed
        if dy == 0 || fraction == 0 || height < MIN_ROWS {
            continue;
        }
        let Some((x, width)) = extent(head, y..y + height) else { continue };
        out.push(Moved { x, y, width, height, dy: dy32, fraction: Some(fraction) });
        if out.len() > MAX_BLOCKS {
            return Vec::new();
        }
    }
    out
}

/// The columns `rows` draw in: from the first pixel that differs from its row's first to the last.
fn extent(img: &RgbaImage, rows: std::ops::Range<u32>) -> Option<(u32, u32)> {
    let (mut left, mut right) = (u32::MAX, 0);
    for y in rows {
        let first = *img.get_pixel(0, y);
        let row = (0..img.width()).filter(|&x| *img.get_pixel(x, y) != first);
        for x in row {
            left = left.min(x);
            right = right.max(x);
        }
    }
    (left <= right).then(|| (left, right - left + 1))
}

/// Which pixels of the fractional blocks changed ([`add`]).
pub(crate) struct Changes {
    width: u32,
    changed: Vec<bool>,
}

impl Changes {
    pub(crate) fn at(&self, x: u32, y: u32) -> bool {
        self.changed.get((y * self.width + x) as usize).copied().unwrap_or(true)
    }
}

/// A block's view of the baseline: channel `c` of the baseline at (x, y) of the head, drawn `t` eighths of a pixel
/// down, times 8 (white past its edges).
struct Shifted<'a> {
    base: &'a RgbaImage,
    t: i64,
}

impl Shifted<'_> {
    fn at(&self, x: u32, y: u32, c: usize) -> i64 {
        let pos = i64::from(y) * 8 - self.t;
        let (i, w) = (pos.div_euclid(8), pos.rem_euclid(8));
        let px = |i: i64| {
            u32::try_from(i)
                .ok()
                .filter(|&i| i < self.base.height())
                .map_or(255, |i| i64::from(self.base.get_pixel(x, i).0[c]))
        };
        (8 - w) * px(i) + w * px(i + 1)
    }
}

fn changes(base: &RgbaImage, head: &RgbaImage, blocks: &[Moved]) -> Changes {
    let width = head.width();
    let mut changed = vec![false; width as usize * head.height() as usize];
    let own = |x: u32, y: u32, c: usize| 8 * i64::from(head.get_pixel(x, y).0[c]);
    for block in blocks {
        let Some(fraction) = block.fraction else { continue };
        let from = Shifted { base, t: i64::from(block.dy) * 8 + i64::from(fraction) };
        let (top, bottom) = (block.y, block.y + block.height);
        let mut mark = |x: u32, y: u32| changed[(y * width + x) as usize] = true;
        // Each pixel's column of four rows (inside the block)
        for y in top..bottom {
            let rows = y.saturating_sub(1).max(top)..(y + 3).min(bottom);
            for x in 0..width {
                let off = (0..3).any(|c| {
                    let sum: i64 = rows.clone().map(|r| own(x, r, c) - from.at(x, r, c)).sum();
                    sum.abs() > 8 * WINDOW_INK
                });
                if off {
                    mark(x, y);
                }
            }
        }
        // Each tile's ink (the tiles start at the block's top)
        for ty in (top..bottom).step_by(TILE as usize) {
            for tx in (0..width).step_by(TILE as usize) {
                let (xs, ys) = (tx..(tx + TILE).min(width), ty..(ty + TILE).min(bottom));
                let area = i64::from(xs.len() as u32 * ys.len() as u32);
                let off = (0..3).any(|c| {
                    let (mut diff, mut ink) = (0i64, 0i64);
                    for y in ys.clone() {
                        for x in xs.clone() {
                            let (h, p) = (8 * 255 - own(x, y, c), 8 * 255 - from.at(x, y, c));
                            diff += h - p;
                            ink += h.max(p);
                        }
                    }
                    diff.abs() > 8 * TILE_INK.0 * area / i64::from(TILE * TILE) + ink * TILE_INK.1 / 100
                });
                if !off {
                    continue;
                }
                for y in ys.clone() {
                    for x in xs.clone() {
                        if (0..3).any(|c| (own(x, y, c) - from.at(x, y, c)).abs() > 8 * PIXEL) {
                            mark(x, y);
                        }
                    }
                }
            }
        }
    }
    Changes { width, changed }
}

#[cfg(test)]
#[path = "moves_subpixel_tests.rs"]
mod tests;
