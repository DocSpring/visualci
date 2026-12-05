//! Writing a diff overlay as a PNG a row at a time, byte for byte as the image crate's `PngEncoder` (its defaults: fast
//! compression, adaptive filter) writes the whole image with `png::Writer::write_image_data`. The png crate's own
//! `StreamWriter` hands each row to the compressor in two pieces, which compresses a little differently, so an overlay
//! it wrote wouldn't have the same bytes (or blob hash) as the one before (VISUALCI-PROD-SERVER-6).
//!
//! What `write_image_data` does for 8-bit RGBA with `DeflateCompression::FdeflateUltraFast` (png 0.18), and so this:
//! each row is filtered with the cheapest of Up, Sub, Avg and Paeth (the smallest sum of its bytes taken as signed),
//! prefixed with its filter type and compressed with fdeflate; when that comes out larger than storing the rows
//! uncompressed, they're stored (filter type 0) instead. The zlib stream goes in one IDAT chunk.

use std::io::Cursor;

/// RGBA: the filters look one pixel back.
const BPP: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Sub = 1,
    Up = 2,
    Avg = 3,
    Paeth = 4,
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn apply(filter: Filter, previous: &[u8], current: &[u8], out: &mut [u8]) {
    let n = current.len();
    // The first pixel has nothing to its left (a = c = 0).
    for i in 0..BPP.min(n) {
        let b = previous[i];
        out[i] = current[i].wrapping_sub(match filter {
            Filter::Sub => 0,
            Filter::Up | Filter::Paeth => b,
            Filter::Avg => b / 2,
        });
    }
    if n <= BPP {
        return;
    }
    let (cur, left) = (&current[BPP..], &current[..n - BPP]);
    let (up, up_left) = (&previous[BPP..], &previous[..n - BPP]);
    let out = &mut out[BPP..];
    match filter {
        Filter::Sub => out.iter_mut().zip(cur.iter().zip(left)).for_each(|(o, (&x, &a))| *o = x.wrapping_sub(a)),
        Filter::Up => out.iter_mut().zip(cur.iter().zip(up)).for_each(|(o, (&x, &b))| *o = x.wrapping_sub(b)),
        Filter::Avg => out
            .iter_mut()
            .zip(cur.iter().zip(left.iter().zip(up)))
            .for_each(|(o, (&x, (&a, &b)))| *o = x.wrapping_sub(((u16::from(a) + u16::from(b)) / 2) as u8)),
        Filter::Paeth => out
            .iter_mut()
            .zip(cur.iter().zip(left.iter().zip(up.iter().zip(up_left))))
            .for_each(|(o, (&x, (&a, (&b, &c))))| *o = x.wrapping_sub(paeth(a, b, c))),
    }
}

fn cost(buf: &[u8]) -> u64 {
    buf.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum()
}

/// The png crate's adaptive filter: the first of Up, Sub, Avg, Paeth with the lowest cost, ties going to the later one,
/// stopping at a cost of 0. `out` gets the filtered row.
fn adaptive(previous: &[u8], current: &[u8], out: &mut [u8]) -> Filter {
    let (mut best, mut choice) = (u64::MAX, Filter::Up);
    for filter in [Filter::Up, Filter::Sub, Filter::Avg, Filter::Paeth] {
        apply(filter, previous, current, out);
        let c = cost(out);
        if c <= best {
            best = c;
            choice = filter;
            if c == 0 {
                return choice;
            }
        }
    }
    if choice != Filter::Paeth {
        apply(choice, previous, current, out);
    }
    choice
}

/// The file up to the image data: the PNG signature, the header chunk (8-bit RGBA, not interlaced) and the IDAT chunk's
/// length (filled in at the end) and type. The compressor writes the image data after it, into the same buffer, so the
/// finished file is never copied: the overlay is the one buffer that grows with the page's height.
fn start(width: u32, height: u32) -> Cursor<Vec<u8>> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"IDAT");
    let mut cursor = Cursor::new(out);
    cursor.set_position(IDAT_DATA as u64);
    cursor
}

/// Where the IDAT chunk starts (its length), and its data.
const IDAT: usize = 8 + 12 + 13;
const IDAT_DATA: usize = IDAT + 8;

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
    let from = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32fast::hash(&out[from..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Close the IDAT chunk the compressor wrote into (its length and checksum) and end the file. The image data must fit
/// one chunk (2^31 - 1 bytes, an overlay of over 500 million pixels, which `decode`'s limits refuse long before).
fn end(mut out: Vec<u8>) -> std::io::Result<Vec<u8>> {
    let len = out.len() - IDAT_DATA;
    let len = u32::try_from(len)
        .ok()
        .filter(|&l| l <= u32::MAX >> 1)
        .ok_or_else(|| std::io::Error::other("a diff overlay's image data is over 2 GB"))?;
    out[IDAT..IDAT + 4].copy_from_slice(&len.to_be_bytes());
    let crc = crc32fast::hash(&out[IDAT + 4..]);
    out.extend_from_slice(&crc.to_be_bytes());
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

/// An overlay being written: [`OverlayPng::row`] for each row, top to bottom, then [`OverlayPng::finish`].
pub(crate) struct OverlayPng {
    width: u32,
    height: u32,
    previous: Vec<u8>,
    /// The filter type and the filtered row, as one piece for the compressor.
    line: Vec<u8>,
    compressor: fdeflate::Compressor<Cursor<Vec<u8>>>,
}

/// The compressed rows came out larger than storing them: write them again with [`StoredOverlay`].
pub(crate) struct TooLarge;

impl OverlayPng {
    pub(crate) fn new(width: u32, height: u32) -> std::io::Result<Self> {
        let len = width as usize * BPP;
        Ok(Self {
            width,
            height,
            previous: vec![0; len],
            line: vec![0; len + 1],
            compressor: fdeflate::Compressor::new(start(width, height))?,
        })
    }

    pub(crate) fn row(&mut self, row: &[u8]) -> std::io::Result<()> {
        let filter = adaptive(&self.previous, row, &mut self.line[1..]);
        self.line[0] = filter as u8;
        self.compressor.write_data(&self.line)?;
        self.previous.copy_from_slice(row);
        Ok(())
    }

    /// The PNG, or [`TooLarge`] when its rows have to be stored uncompressed.
    pub(crate) fn finish(self) -> std::io::Result<Result<Vec<u8>, TooLarge>> {
        let out = self.compressor.finish()?.into_inner();
        let raw = (self.width as usize * BPP + 1) * self.height as usize;
        if out.len() - IDAT_DATA > fdeflate::StoredOnlyCompressor::<()>::compressed_size(raw) {
            return Ok(Err(TooLarge));
        }
        end(out).map(Ok)
    }
}

/// An overlay whose rows are stored uncompressed (`write_image_data`'s fallback): filter type 0 and the raw row.
pub(crate) struct StoredOverlay {
    compressor: fdeflate::StoredOnlyCompressor<Cursor<Vec<u8>>>,
}

impl StoredOverlay {
    pub(crate) fn new(width: u32, height: u32) -> std::io::Result<Self> {
        Ok(Self { compressor: fdeflate::StoredOnlyCompressor::new(start(width, height))? })
    }

    pub(crate) fn row(&mut self, row: &[u8]) -> std::io::Result<()> {
        self.compressor.write_data(&[0])?;
        self.compressor.write_data(row)
    }

    pub(crate) fn finish(self) -> std::io::Result<Vec<u8>> {
        end(self.compressor.finish()?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn image_crates_png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn rows_png(img: &RgbaImage) -> Vec<u8> {
        let mut png = OverlayPng::new(img.width(), img.height()).unwrap();
        for row in img.as_raw().chunks(img.width() as usize * 4) {
            png.row(row).unwrap();
        }
        match png.finish().unwrap() {
            Ok(png) => png,
            Err(TooLarge) => {
                let mut stored = StoredOverlay::new(img.width(), img.height()).unwrap();
                for row in img.as_raw().chunks(img.width() as usize * 4) {
                    stored.row(row).unwrap();
                }
                stored.finish().unwrap()
            }
        }
    }

    #[test]
    fn the_same_bytes_as_the_image_crates_encoder() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        // Flat, gradients, noise (which only stores well) and odd sizes.
        let flat = RgbaImage::from_pixel(64, 40, Rgba([240, 240, 240, 255]));
        let gradient = RgbaImage::from_fn(97, 61, |x, y| Rgba([(x * 3) as u8, (y * 4) as u8, (x + y) as u8, 255]));
        let noise = RgbaImage::from_fn(50, 33, |_, _| {
            let v = rand();
            Rgba([v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8])
        });
        let mixed = RgbaImage::from_fn(300, 200, |x, y| {
            if (x / 20 + y / 9) % 3 == 0 { Rgba([255, 0, 0, 255]) } else { Rgba([200, 200, (x % 7) as u8 * 30, 255]) }
        });
        let one = RgbaImage::from_pixel(1, 1, Rgba([1, 2, 3, 4]));
        let mut compressed = OverlayPng::new(noise.width(), noise.height()).unwrap();
        for row in noise.as_raw().chunks(noise.width() as usize * 4) {
            compressed.row(row).unwrap();
        }
        assert!(compressed.finish().unwrap().is_err(), "noise is stored: the fallback is covered");
        for (name, img) in [("flat", flat), ("gradient", gradient), ("noise", noise), ("mixed", mixed), ("1x1", one)] {
            assert_eq!(rows_png(&img), image_crates_png(&img), "{name}");
        }
    }
}
