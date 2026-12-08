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
