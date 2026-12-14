//! Large images read a row at a time, for MCP answers and bulk downloads. A whole decode of a tall full-page screenshot
//! (2880 x 30366 at 2x, 262 MB as RGB) plus its crop, scaled copy and encoding passed a web pod's memory, and one
//! get_snapshot call with `crop: "changed"` OOM-killed both web pods (14 Dec 2026, build 6490). An image over
//! [`WHOLE_DECODE_MAX_PIXELS`] is read through [`Rows`], one row held at a time: only the rows inside the cut are kept,
//! each averaged straight into the output, so the memory is the output's, whatever the image's size. One that can't be
//! read a row at a time (a JPEG, an interlaced or 16-bit PNG) is [`Opened::TooLarge`] rather than decoded whole.

use image::RgbaImage;
use visualci_core::diff::Region;
use visualci_core::image_hash::{Rows, RowsFailed, decode};

/// The most pixels decoded whole: 64 MB as RGBA (1440 x 11,000). Anything larger is read a row at a time.
pub const WHOLE_DECODE_MAX_PIXELS: u64 = 16_000_000;

/// An image file, opened for reading.
pub enum Opened<'a> {
    /// Small enough to decode whole.
    Whole(RgbaImage),
    /// Read a row at a time.
    Rows(Rows<'a>),
    /// Too large to decode whole and not readable a row at a time: its size.
    TooLarge(u32, u32),
    /// Not an image this server decodes.
    NotImage,
}

impl Opened<'_> {
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Whole(img) => img.dimensions(),
            Self::Rows(rows) => (rows.width(), rows.height()),
            Self::TooLarge(w, h) => (*w, *h),
            Self::NotImage => (0, 0),
        }
    }
}

/// Open `bytes`: decoded whole up to [`WHOLE_DECODE_MAX_PIXELS`], else a row at a time when it can be.
#[must_use]
pub fn open(bytes: &[u8]) -> Opened<'_> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format();
    let Some((width, height)) = reader.ok().and_then(|r| r.into_dimensions().ok()) else {
        return Opened::NotImage;
    };
    if u64::from(width) * u64::from(height) <= WHOLE_DECODE_MAX_PIXELS {
        return decode(bytes).map_or(Opened::NotImage, |img| Opened::Whole(img.into_rgba8()));
    }
    if !Rows::streams(bytes) {
        return Opened::TooLarge(width, height);
    }
    Rows::open(bytes).map_or(Opened::NotImage, Opened::Rows)
}

/// The part `cut` of a row-read image, scaled down to `out_w` x `out_h` (no larger than the cut) by averaging each
/// output pixel's area. Holds the output, one row of sums and one source row.
///
/// # Errors
/// When the file fails part-way.
pub fn scaled(rows: &mut Rows<'_>, cut: Region, out_w: u32, out_h: u32) -> Result<RgbaImage, RowsFailed> {
    let (out_w, out_h) = (out_w.clamp(1, cut.width.max(1)), out_h.clamp(1, cut.height.max(1)));
    let mut out = RgbaImage::new(out_w, out_h);
    // Each of the cut's columns, by the output column it falls in
    let column: Vec<usize> = (0..u64::from(cut.width))
        .map(|x| usize::try_from(x * u64::from(out_w) / u64::from(cut.width)).unwrap_or(0))
        .collect();
    let mut sums = vec![0u64; out_w as usize * 4];
    let mut counts = vec![0u64; out_w as usize];
    let mut current = 0u32;
    let flush = |out: &mut RgbaImage, oy: u32, sums: &mut [u64], counts: &mut [u64]| {
        for (ox, count) in counts.iter_mut().enumerate() {
            let n = (*count).max(1);
            let px = &mut sums[ox * 4..ox * 4 + 4];
            let avg = |s: u64| u8::try_from((s + n / 2) / n).unwrap_or(u8::MAX);
            out.put_pixel(
                u32::try_from(ox).unwrap_or(0),
                oy,
                image::Rgba([avg(px[0]), avg(px[1]), avg(px[2]), avg(px[3])]),
            );
            px.fill(0);
            *count = 0;
        }
    };
    let (x0, y0, y1) = (cut.x as usize, cut.y, cut.y + cut.height);
    for y in 0..y1.min(rows.height()) {
        let row = rows.next_row()?;
        if y < y0 {
            continue;
        }
        let oy = u32::try_from(u64::from(y - y0) * u64::from(out_h) / u64::from(cut.height)).unwrap_or(0);
        if oy != current {
            flush(&mut out, current, &mut sums, &mut counts);
            current = oy;
        }
        let pixels = row.get(x0 * 4..(x0 + cut.width as usize) * 4).ok_or(RowsFailed)?;
        for (&ox, px) in column.iter().zip(pixels.as_chunks::<4>().0) {
            for (sum, &v) in sums[ox * 4..ox * 4 + 4].iter_mut().zip(px) {
                *sum += u64::from(v);
            }
            counts[ox] += 1;
        }
    }
    flush(&mut out, current, &mut sums, &mut counts);
    Ok(out)
}

/// The part `cut` of a row-read image at full size, as an 8-bit RGBA PNG written a row at a time: the memory is one
/// row, whatever the cut's size.
///
/// # Errors
/// When the file fails part-way, or the PNG can't be written.
pub fn cut_png(rows: &mut Rows<'_>, cut: Region) -> Result<Vec<u8>, RowsFailed> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, cut.width, cut.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|_| RowsFailed)?;
        let mut stream = writer.stream_writer().map_err(|_| RowsFailed)?;
        let (x0, y0, y1) = (cut.x as usize, cut.y, cut.y + cut.height);
        for y in 0..y1.min(rows.height()) {
            let row = rows.next_row()?;
            if y >= y0 {
                let pixels = row.get(x0 * 4..(x0 + cut.width as usize) * 4).ok_or(RowsFailed)?;
                std::io::Write::write_all(&mut stream, pixels).map_err(|_| RowsFailed)?;
            }
        }
        stream.finish().map_err(|_| RowsFailed)?;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "image_rows_tests.rs"]
mod tests;
