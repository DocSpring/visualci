//! Moved blocks (sc-9079): when a line is inserted and pushes the content below it down, a pixel diff boxes everything
//! under it. Here each pixel row of both images gets a print, the two sequences are aligned (Myers), and a run of rows
//! that matches at another height is a moved block. The diff then compares each of the block's rows with the base row
//! it came from ([`Offset`]): pixels that match are unchanged, any that don't are still changed, so a block that moved
//! and changed shows its change. Only what's left (inserted, removed and changed rows) is boxed and counted.
//!
//! Vertical moves of whole rows only: a column that moves beside a fixed sidebar isn't found yet.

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
}

/// A block shorter than this many rows (after its blank rows at either end) proves nothing: lines of text repeat.
const MIN_ROWS: u32 = 8;
/// At most this many blocks a page; past it the page isn't a few moved blocks.
const MAX_BLOCKS: usize = 50;
/// Rows that changed between two runs at the same height, at most, for them to make one block.
const MAX_GAP: usize = 64;
/// How long the alignment may take before it settles for what it has.
const DEADLINE: std::time::Duration = std::time::Duration::from_millis(200);

/// One row's print: a hash of its pixels (exact, or each pixel's luminance in 16 levels when the diff has a colour
/// threshold, so anti-aliasing noise still matches), whether it's one colour, and where it's drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowPrint {
    hash: u64,
    /// The first and last pixel that differs from the row's first, or `None` for a row of one colour.
    drawn: Option<(u32, u32)>,
}

/// A row's print from its RGBA bytes.
pub(crate) fn print_row(row: &[u8], exact: bool) -> RowPrint {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let first = row.get(..4).unwrap_or_default();
    let mut drawn: Option<(u32, u32)> = None;
    for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
        if exact {
            px.hash(&mut h);
        } else {
            // Luminance (in thousandths), blended on white as the diff does, then 16 levels
            let [r, g, b, a] = px.map(u32::from);
            let y = 299 * r + 587 * g + 114 * b;
            ((255 - (255_000 - y) * a / 255 / 1000) >> 4).hash(&mut h);
        }
        if px.as_slice() != first {
            let x = u32::try_from(x).unwrap_or(u32::MAX);
            drawn = Some(drawn.map_or((x, x), |(l, _)| (l, x)));
        }
    }
    RowPrint { hash: h.finish(), drawn }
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

/// The moved blocks between two images' rows, top to bottom. None when the rows line up as they are, or the alignment
/// finds no run that moved.
pub(crate) fn blocks(base: &[RowPrint], head: &[RowPrint]) -> Vec<Moved> {
    use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
    let (old, new): (Vec<u64>, Vec<u64>) =
        (base.iter().map(|r| r.hash).collect(), head.iter().map(|r| r.hash).collect());
    if old == new {
        return Vec::new();
    }
    let deadline = std::time::Instant::now() + DEADLINE;
    // Runs of rows that match at another height, as (first row in the new image, rows, dy). Two at the same height
    // with a few rows between them are one block whose rows between changed (a reworded line): those are compared
    // where they came from too, and show as changed.
    let mut runs: Vec<(usize, usize, i64)> = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline)) {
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
        out.push(Moved { x: left, y, width: right - left + 1, height, dy });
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
