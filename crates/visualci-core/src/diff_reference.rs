//! The diff as it was before it read images a row at a time (VISUALCI-PROD-SERVER-6), kept as the oracle the
//! streaming diff must match exactly.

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

    let faint = crate::faint::find(&mut Whole(base), &mut Whole(head), options, (&[], None), masked);
    let Ok(faint) = faint else { unreachable!("an image in memory has every row") };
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
            let (mut is_changed, is_aa) = match (a, b) {
                (Some(a), Some(b)) if a == b => (false, false),
                (Some(a), Some(b)) => {
                    if exact && !options.ignore_anti_aliasing {
                        (true, false)
                    } else {
                        let delta = color_delta(a, b, false);
                        if !exact && delta.abs() <= max_delta {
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
            if let (Some(a), Some(b)) = (a, b)
                && !is_changed
                && !is_aa
                && faint.at(x, y)
                && a != b
                && crate::faint::faint(a, b, options)
            {
                is_changed = true;
            }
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
        let shared_height = base.height().min(head.height());
        let shared = tile_map(&changed[..(shared_height * width) as usize], width, shared_height);
        let strip_changed = changed[(shared_height * width) as usize..].iter().any(|&c| c);
        let regions = resized_regions(&shared, (base.dimensions(), head.dimensions()), strip_changed);
        (regions, Some(tile_fingerprint(&tiles, width, height, &[])))
    };

    let result = DiffResult {
        masked_labels: Vec::new(),
        moved: Vec::new(),
        faint: faint.areas.clone(),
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
