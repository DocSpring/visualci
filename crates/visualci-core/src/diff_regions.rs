//! The boxes around a diff's changes: groups of changed tiles that touch, and a size change's strip.

use super::{MAX_REGIONS, Region, TILE};

/// The regions of a diff from its changed tiles in the rows both images have. A width change has none: the page was
/// laid out again. A height change has those rows' regions plus one box over the strip only one image has, first so
/// it's never cut by [`MAX_REGIONS`], when the strip changed where no mask covers it.
pub(super) fn resized_regions(
    shared: &[bool],
    (base, head): ((u32, u32), (u32, u32)),
    strip_changed: bool,
) -> Vec<Region> {
    if base.0 != head.0 {
        return Vec::new();
    }
    let (width, shared_height, height) = (base.0, base.1.min(head.1), base.1.max(head.1));
    let mut out = regions(shared, width, shared_height);
    if height > shared_height && strip_changed {
        out.truncate(MAX_REGIONS - 1);
        out.insert(0, Region { x: 0, y: shared_height, width, height: height - shared_height });
    }
    out
}

pub(super) fn regions(tiles: &[bool], width: u32, height: u32) -> Vec<Region> {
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

/// A stored diff's regions as they're shown, whatever version of the diff made them: the rule of
/// [`resized_regions`] applied to them. When the size didn't change, they're as they are. When the width changed, none.
/// When only the height changed, the regions in the rows both images have, cut at the strip only one has, and one box
/// over that strip when any of them reached into it (a diff before vci-diff-2 merged it with the changes beside it; a
/// mask can leave it without one). Regions this version made come out as they went in.
#[must_use]
pub fn shown_regions(regions: &[Region], base: (u32, u32), head: (u32, u32)) -> Vec<Region> {
    if base == head {
        return regions.to_vec();
    }
    if base.0 != head.0 {
        return Vec::new();
    }
    let (width, shared, tall) = (base.0, base.1.min(head.1), base.1.max(head.1));
    let mut out: Vec<Region> = regions
        .iter()
        .filter_map(|r| {
            let (right, bottom) = ((r.x + r.width).min(width), (r.y + r.height).min(shared));
            (right > r.x && bottom > r.y).then(|| Region { x: r.x, y: r.y, width: right - r.x, height: bottom - r.y })
        })
        .collect();
    if regions.iter().any(|r| r.y + r.height > shared) {
        out.insert(0, Region { x: 0, y: shared, width, height: tall - shared });
    }
    out
}

/// The changed-tile map's hash (a bit per 16 px tile), for approvals and ignore rules to match a change by.
/// With blocks that moved, they're part of it too (where each is and how far it moved, with its fraction of a pixel
/// when it has one): a diff with none keeps the fingerprint it always had, so approvals and ignore rules still match.
/// A page whose diff finds a block changes fingerprint once, when its tile map shrinks to what changed outside it.
pub(super) fn tile_fingerprint(tiles: &[bool], width: u32, height: u32, moved: &[crate::moves::Moved]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(super::FINGERPRINT_VERSION.as_bytes());
    for m in moved {
        h.update(b"moved");
        for v in [m.x, m.y, m.width, m.height] {
            h.update(v.to_le_bytes());
        }
        h.update(m.dy.to_le_bytes());
        if let Some(fraction) = m.fraction {
            h.update(fraction.to_le_bytes());
        }
    }
    h.update(width.to_le_bytes());
    h.update(height.to_le_bytes());
    let bits: Vec<u8> =
        tiles.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |acc, (i, &t)| acc | (u8::from(t) << i))).collect();
    h.update(&bits);
    hex::encode(h.finalize())
}
