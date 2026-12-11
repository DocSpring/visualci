//! Moved blocks (sc-9079): when a line is inserted and pushes the content below it down, a pixel diff boxes everything
//! under it. Here each pixel row of both images gets a print, the two sequences are aligned (Myers), and a run of rows
//! that matches at another height is a moved block. The diff then compares each of the block's rows with the base row
//! it came from ([`Offset`]): pixels that match are unchanged, any that don't are still changed, so a block that moved
//! and changed shows its change. Only what's left (inserted, removed and changed rows) is boxed and counted.
//!
//! Vertical moves of whole rows only: a column that moves beside a fixed sidebar isn't found yet. Blocks a fraction of
//! a pixel off (a PDF's text moved by points) are [`crate::moves_subpixel`]'s.

use image::Rgba;
use serde::{Deserialize, Serialize};

use crate::diff::{Failed, Pixels};

/// A block of the new image that matches the baseline `dy` pixels higher (`dy` > 0: it moved down) or lower. In the
/// new image's pixels; `x` and `width` cover what's drawn in its rows, not their blank margins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub dy: i32,
    /// Eighths of a pixel more that the block moved, when it moved by a fraction of a pixel
    /// ([`crate::moves_subpixel`]): its shift is `dy + fraction / 8`, and its pixels are compared by the ink they hold.
    /// `None` for a block whose rows match exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fraction: Option<i8>,
}

/// A block shorter than this many rows (after its blank rows at either end) proves nothing: lines of text repeat.
pub(crate) const MIN_ROWS: u32 = 8;
/// At most this many blocks a page; past it the page isn't a few moved blocks.
pub(crate) const MAX_BLOCKS: usize = 50;
/// Rows that changed between two runs at the same height, at most, for them to make one block.
pub(crate) const MAX_GAP: usize = 64;
/// The alignment's budget, in rows times edits: aligning N and M rows that differ by D inserted and deleted rows costs
/// about (N + M) times D. Past it the pages differ too much to be a few moved blocks, and there are none. A count, not a
/// time, so a page gives the same blocks on any machine at any load: 300 million is about 300 ms.
const BUDGET: usize = 300_000_000;

/// One row's print: a hash of its pixels (exact, or each pixel's luminance in 16 levels when the diff has a colour
/// threshold, so anti-aliasing noise still matches), whether it's one colour, and where it's drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowPrint {
    hash: u64,
    /// The first and last pixel that differs from the row's first, or `None` for a row of one colour.
    drawn: Option<(u32, u32)>,
}

/// A row's print from its RGBA bytes: a word-at-a-time hash (FxHash's multiply and rotate), since every row of both
/// images is printed and a cryptographic hash would cost more than the diff.
pub(crate) fn print_row(row: &[u8], exact: bool) -> RowPrint {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mix = |h: u64, v: u64| (h.rotate_left(5) ^ v).wrapping_mul(K);
    let (pixels, _) = row.as_chunks::<4>();
    let first = pixels.first().copied().unwrap_or_default();
    let mut h = 0u64;
    if exact {
        let (words, rest) = row.as_chunks::<8>();
        h = words.iter().fold(h, |h, w| mix(h, u64::from_le_bytes(*w)));
        h = rest.iter().fold(h, |h, &b| mix(h, u64::from(b)));
    } else {
        // Luminance (in thousandths), blended on white as the diff does, in 16 levels: 16 pixels a word
        for chunk in pixels.chunks(16) {
            let word = chunk.iter().fold(0u64, |w, px| {
                let [r, g, b, a] = px.map(u64::from);
                let y = 299 * r + 587 * g + 114 * b;
                (w << 4) | ((255 - (255_000 - y) * a / 255 / 1000) >> 4)
            });
            h = mix(h, word);
        }
    }
    let drawn = pixels.iter().position(|p| *p != first).map(|l| {
        let r = pixels.iter().rposition(|p| *p != first).unwrap_or(l);
        (u32::try_from(l).unwrap_or(u32::MAX), u32::try_from(r).unwrap_or(u32::MAX))
    });
    RowPrint { hash: mix(h, row.len() as u64), drawn }
}

/// Every row's print, read a row at a time.
pub(crate) fn prints(rows: &mut crate::image_hash::Rows<'_>, exact: bool) -> Result<Vec<RowPrint>, Failed> {
    let mut out = Vec::with_capacity(rows.height() as usize);
    for _ in 0..rows.height() {
        out.push(print_row(rows.next_row().map_err(|_| Failed::Rows)?, exact));
    }
    rows.finish().map_err(|_| Failed::Rows)?;
    Ok(out)
}

/// Every row's print of an image in memory.
pub(crate) fn prints_whole(image: &image::RgbaImage, exact: bool) -> Vec<RowPrint> {
    let line = image.width() as usize * 4;
    if line == 0 {
        return vec![print_row(&[], exact); image.height() as usize];
    }
    image.as_raw().chunks_exact(line).map(|row| print_row(row, exact)).collect()
}

/// How many rows to insert and delete to turn `old` into `new` (Myers' greedy forward search), or `None` when it's more
/// than `max`. Costs about (N + M) times the answer, at most `max`.
pub(crate) fn edits_within(old: &[u64], new: &[u64], max: usize) -> Option<usize> {
    let (n, m) = (old.len(), new.len());
    let max = max.min(n + m);
    let offset = max + 1;
    // Furthest x on each diagonal k = x - y, at index k + offset
    let mut v = vec![0usize; 2 * max + 3];
    for d in 0..=max {
        for k in (0..=2 * d).map(|i| i as isize - d as isize).filter(|k| (k + d as isize) % 2 == 0) {
            let at = |k: isize| v[(k + offset as isize) as usize];
            let mut x = if k == -(d as isize) || (k != d as isize && at(k - 1) < at(k + 1)) {
                at(k + 1)
            } else {
                at(k - 1) + 1
            };
            let mut y = (x as isize - k) as usize;
            while x < n && y < m && old[x] == new[y] {
                (x, y) = (x + 1, y + 1);
            }
            v[(k + offset as isize) as usize] = x;
            if x >= n && y >= m {
                return Some(d);
            }
        }
    }
    None
}

/// The moved blocks between two images' rows, top to bottom. None when the rows line up as they are, or the alignment
/// finds no run that moved.
pub(crate) fn blocks(base: &[RowPrint], head: &[RowPrint]) -> Vec<Moved> {
    use similar::{Algorithm, DiffOp, capture_diff_slices};
    let (old, new): (Vec<u64>, Vec<u64>) =
        (base.iter().map(|r| r.hash).collect(), head.iter().map(|r| r.hash).collect());
    if old == new {
        return Vec::new();
    }
    if edits_within(&old, &new, BUDGET / (old.len() + new.len()).max(1)).is_none() {
        return Vec::new();
    }
    // Runs of rows that match at another height, as (first row in the new image, rows, dy). Two at the same height
    // with a few rows between them are one block whose rows between changed (a reworded line): those are compared
    // where they came from too, and show as changed.
    let mut runs: Vec<(usize, usize, i64)> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
        let DiffOp::Equal { old_index, new_index, len } = op else { continue };
        let dy = i64::try_from(new_index).unwrap_or(i64::MAX) - i64::try_from(old_index).unwrap_or(i64::MAX);
        // Blank rows match anywhere, so they neither make a block nor break one; rows that stayed put (dy 0) end one
        if head[new_index..new_index + len].iter().all(|r| r.drawn.is_none()) {
            continue;
        }
        match runs.last_mut() {
            Some((start, rows, d)) if *d == dy && new_index - (*start + *rows) <= MAX_GAP => {
                *rows = new_index + len - *start
            }
            _ => runs.push((new_index, len, dy)),
        }
    }
    let mut out = Vec::new();
    for (start, len, dy) in runs.into_iter().filter(|r| r.2 != 0) {
        // Blank rows at either end match anywhere: the block is what's drawn
        let rows = &head[start..start + len];
        let Some(first) = rows.iter().position(|r| r.drawn.is_some()) else { continue };
        let last = rows.iter().rposition(|r| r.drawn.is_some()).unwrap_or(first);
        let (Ok(y), Ok(height), Ok(dy)) =
            (u32::try_from(start + first), u32::try_from(last - first + 1), i32::try_from(dy))
        else {
            continue;
        };
        if height < MIN_ROWS {
            continue;
        }
        let drawn = rows[first..=last].iter().filter_map(|r| r.drawn);
        let (left, right) = drawn.fold((u32::MAX, 0), |(l, r), (a, b)| (l.min(a), r.max(b)));
        out.push(Moved { x: left, y, width: right - left + 1, height, dy, fraction: None });
        if out.len() > MAX_BLOCKS {
            return Vec::new();
        }
    }
    out
}

/// "1 block moved down 4 px", "3 blocks moved up 12 px", or "2 blocks moved" when they moved by different amounts: the
/// clause the build's and the pull request comment's summary give moved blocks. `None` for none.
#[must_use]
pub fn describe(moved: &[Moved]) -> Option<String> {
    let first = moved.first()?;
    let n = moved.len();
    let blocks = if n == 1 { "1 block".to_string() } else { format!("{n} blocks") };
    if moved.iter().any(|m| m.dy != first.dy) {
        return Some(format!("{blocks} moved"));
    }
    let way = if first.dy > 0 { "down" } else { "up" };
    Some(format!("{blocks} moved {way} {} px", first.dy.unsigned_abs()))
}

/// The block row `y` of the new image lies in, if any: `blocks` is sorted top to bottom.
pub(crate) fn block_at(blocks: &[Moved], y: u32) -> Option<&Moved> {
    blocks.iter().find(|b| y >= b.y && y < b.y + b.height)
}

/// The baseline as row `y` is compared with it: through `shifted` (a second reader of it) `dy` rows down when `y` is in a
/// moved block, prepared for row `y`; `None` outside every block (the baseline as it is).
pub(crate) fn view_at<'a, P: Pixels>(
    blocks: &[Moved],
    y: u32,
    shifted: Option<&'a mut P>,
) -> Result<Option<Offset<'a, P>>, Failed> {
    let Some((b, inner)) = block_at(blocks, y).zip(shifted) else { return Ok(None) };
    let mut view = Offset { inner, dy: b.dy };
    view.prepare(y)?;
    Ok(Some(view))
}

/// The baseline seen `dy` rows down: row `y` of this view is the baseline's `y - dy` (clamped to its rows, for the
/// anti-aliasing test's neighbours at a block's edge), so a moved block's rows are compared where they came from.
pub(crate) struct Offset<'a, P> {
    pub(crate) inner: &'a mut P,
    pub(crate) dy: i32,
}

impl<P: Pixels> Offset<'_, P> {
    fn row(&self, y: u32) -> u32 {
        let y = i64::from(y) - i64::from(self.dy);
        u32::try_from(y.clamp(0, i64::from(self.inner.height().saturating_sub(1)))).unwrap_or(0)
    }
}

impl<P: Pixels> Pixels for Offset<'_, P> {
    fn width(&self) -> u32 {
        self.inner.width()
    }
    fn height(&self) -> u32 {
        u32::try_from(i64::from(self.inner.height()) + i64::from(self.dy.max(0))).unwrap_or(u32::MAX)
    }
    fn get(&self, x: u32, y: u32) -> Rgba<u8> {
        self.inner.get(x, self.row(y))
    }
    fn prepare(&mut self, y: u32) -> Result<(), Failed> {
        let row = self.row(y);
        self.inner.prepare(row)
    }
}

#[cfg(test)]
#[path = "moves_tests.rs"]
mod tests;
