//! The images a diff reads pixels from: whole in memory, or a window of rows read from a file.

use image::{Rgba, RgbaImage};

use super::Failed;
use crate::image_hash::Rows;

/// An image the diff reads pixels from: whole in memory, or a window of rows read from a file.
pub(crate) trait Pixels {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// The pixel at (x, y), inside the image, and within two rows of the row last [`Pixels::prepare`]d.
    fn get(&self, x: u32, y: u32) -> Rgba<u8>;
    /// Make the rows up to two below `y` readable (the anti-aliasing test looks two rows away).
    fn prepare(&mut self, y: u32) -> Result<(), Failed>;
}

pub(super) struct Whole<'a>(pub(super) &'a RgbaImage);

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
pub(super) const WINDOW: u32 = 5;

pub(super) struct Window<'a> {
    rows: Rows<'a>,
    buf: Vec<u8>,
    /// How many rows have been read.
    loaded: u32,
}

impl<'a> Window<'a> {
    pub(super) fn new(rows: Rows<'a>) -> Self {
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
