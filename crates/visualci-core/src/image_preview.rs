//! What shows for an image before it loads (sc-10575): its average colour, and a copy at most [`PREVIEW_SIDE`] pixels on
//! its longer side for a ThumbHash (https://evanw.github.io/thumbhash/), both gathered from its rows as they're decoded
//! ([`crate::image_hash::info`]), so they cost no second decode and a few kilobytes whatever the image's size.

/// The longest side of [`Preview::rgba`]: ThumbHash's encoder takes at most 100 x 100.
pub const PREVIEW_SIDE: u32 = 100;

/// An image's average colour and its small copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The average colour, composited over white where the image is transparent (as a page would show it).
    pub color: [u8; 3],
    pub width: u32,
    pub height: u32,
    /// `width * height` RGBA pixels: each the average of the image's pixels it covers, colour weighted by alpha.
    pub rgba: Vec<u8>,
}

impl Preview {
    /// The colour as `#rrggbb`, lower case.
    #[must_use]
    pub fn hex(&self) -> String {
        let [r, g, b] = self.color;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// Sums of one cell of the small copy: alpha-weighted colour, alpha, and pixels.
#[derive(Clone, Copy, Default)]
struct Cell {
    rgb: [u64; 3],
    alpha: u64,
    pixels: u64,
}

/// Builds a [`Preview`] from an image's rows, top to bottom ([`Previewer::row`] once for each, then
/// [`Previewer::finish`]).
pub struct Previewer {
    height: u32,
    small: (u32, u32),
    cells: Vec<Cell>,
    /// For each column of the image, its column in the small copy.
    columns: Vec<u32>,
    next: u32,
}

impl Previewer {
    /// For an image `width` x `height` (each at least 1).
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let small = small_size(width, height);
        let columns = (0..width).map(|x| scaled(x, width, small.0)).collect();
        Self { height, small, cells: vec![Cell::default(); (small.0 * small.1) as usize], columns, next: 0 }
    }

    /// Add the next row's RGBA pixels (`width * 4` bytes; a shorter row adds what it has).
    pub fn row(&mut self, rgba: &[u8]) {
        if self.next >= self.height {
            return;
        }
        let y = scaled(self.next, self.height, self.small.1);
        let base = (y * self.small.0) as usize;
        for (&[r, g, b, a], &x) in rgba.as_chunks::<4>().0.iter().zip(&self.columns) {
            let cell = &mut self.cells[base + x as usize];
            let a64 = u64::from(a);
            cell.rgb[0] += u64::from(r) * a64;
            cell.rgb[1] += u64::from(g) * a64;
            cell.rgb[2] += u64::from(b) * a64;
            cell.alpha += a64;
            cell.pixels += 1;
        }
        self.next += 1;
    }

    /// The preview of the rows added.
    #[must_use]
    pub fn finish(self) -> Preview {
        let mut total = Cell::default();
        let mut rgba = Vec::with_capacity(self.cells.len() * 4);
        for cell in &self.cells {
            for (t, c) in total.rgb.iter_mut().zip(cell.rgb) {
                *t += c;
            }
            total.alpha += cell.alpha;
            total.pixels += cell.pixels;
            let mean = |sum: u64| if cell.alpha == 0 { 0 } else { div_round(sum, cell.alpha) as u8 };
            let alpha = if cell.pixels == 0 { 0 } else { div_round(cell.alpha, cell.pixels) as u8 };
            rgba.extend_from_slice(&[mean(cell.rgb[0]), mean(cell.rgb[1]), mean(cell.rgb[2]), alpha]);
        }
        // Over white: each pixel shows c * a / 255 + 255 - a, so the average is (sum(c * a) / 255 + 255 * n - sum(a)) / n.
        let color = total.rgb.map(|sum| {
            if total.pixels == 0 {
                return 255;
            }
            let shown = sum as f64 / 255.0 + 255.0 * total.pixels as f64 - total.alpha as f64;
            (shown / total.pixels as f64).round().clamp(0.0, 255.0) as u8
        });
        Preview { color, width: self.small.0, height: self.small.1, rgba }
    }
}

/// The small copy's size: the image's, scaled so its longer side is at most [`PREVIEW_SIDE`], each side at least 1.
fn small_size(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = (width.max(1), height.max(1));
    let long = w.max(h);
    if long <= PREVIEW_SIDE {
        return (w, h);
    }
    let side =
        |n: u32| ((u64::from(n) * u64::from(PREVIEW_SIDE) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (side(w), side(h))
}

/// Which of `small` cells position `i` of `size` falls in.
fn scaled(i: u32, size: u32, small: u32) -> u32 {
    ((u64::from(i) * u64::from(small)) / u64::from(size.max(1))).min(u64::from(small.saturating_sub(1))) as u32
}

fn div_round(n: u64, d: u64) -> u64 {
    (n + d / 2) / d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Preview {
        let mut p = Previewer::new(width, height);
        for y in 0..height {
            let row: Vec<u8> = (0..width).flat_map(|x| pixel(x, y)).collect();
            p.row(&row);
        }
        p.finish()
    }

    #[test]
    fn a_small_image_is_copied_as_it_is() {
        let p = preview(3, 2, |x, y| [x as u8 * 10, y as u8 * 10, 7, 255]);
        assert_eq!((p.width, p.height), (3, 2));
        assert_eq!(&p.rgba[..8], &[0, 0, 7, 255, 10, 0, 7, 255]);
        assert_eq!(p.color, [10, 5, 7]);
    }

    #[test]
    fn a_large_image_is_scaled_to_fit_a_hundred_pixels_keeping_its_shape() {
        let p = preview(1440, 9000, |_, _| [30, 31, 34, 255]);
        assert_eq!((p.width, p.height), (16, 100));
        assert_eq!(p.rgba.len(), 16 * 100 * 4);
        assert!(p.rgba.as_chunks::<4>().0.iter().all(|px| *px == [30, 31, 34, 255]));
        assert_eq!(p.hex(), "#1e1f22");
        // A sliver keeps at least a pixel across.
        let tall = preview(20, 30_000, |_, _| [0, 0, 0, 255]);
        assert_eq!((tall.width, tall.height), (1, 100));
    }

    #[test]
    fn each_cell_is_the_average_of_the_pixels_it_covers() {
        // Left half black, right half white: the copy's left cells are black, its right cells white, and the image
        // averages to grey.
        let p = preview(400, 200, |x, _| if x < 200 { [0, 0, 0, 255] } else { [255, 255, 255, 255] });
        assert_eq!((p.width, p.height), (100, 50));
        assert_eq!(&p.rgba[..4], &[0, 0, 0, 255]);
        assert_eq!(&p.rgba[99 * 4..100 * 4], &[255, 255, 255, 255]);
        assert_eq!(p.color, [128, 128, 128]);
    }

    #[test]
    fn transparent_pixels_add_no_colour_and_show_white_in_the_average() {
        // Half fully transparent (its colour doesn't count: the cell is empty), half opaque red.
        let p = preview(2, 1, |x, _| if x == 0 { [0, 255, 0, 0] } else { [255, 0, 0, 255] });
        assert_eq!(p.rgba, vec![0, 0, 0, 0, 255, 0, 0, 255]);
        assert_eq!(p.hex(), "#ff8080");
        // Within one cell the transparent pixel's colour is ignored and the alpha averaged.
        let mixed = preview(200, 1, |x, _| if x % 2 == 0 { [0, 255, 0, 0] } else { [255, 0, 0, 255] });
        assert_eq!(&mixed.rgba[..4], &[255, 0, 0, 128]);
    }
}
