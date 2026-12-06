//! Images for MCP answers, sized for an agent to read: scaled to a width, optionally cropped to what changed, and
//! re-encoded as JPEG when a PNG would be large. And contact sheets: many snapshots' thumbnails in one image.

use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use visualci_core::diff::Region;

/// The default width of images in answers.
pub const DEFAULT_MAX_WIDTH: u32 = 1200;
/// Margin around the changed regions when cropping.
const CROP_MARGIN: u32 = 32;
/// A PNG bigger than this goes out as JPEG instead.
const PNG_LIMIT: usize = 300_000;

/// The smallest rectangle around all the regions, with a margin, inside `width` × `height`.
pub fn crop_box(regions: &[Region], width: u32, height: u32) -> Option<Region> {
    let first = regions.first()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.width, first.y + first.height);
    for r in &regions[1..] {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.width);
        y1 = y1.max(r.y + r.height);
    }
    let x0 = x0.saturating_sub(CROP_MARGIN).min(width.saturating_sub(1));
    let y0 = y0.saturating_sub(CROP_MARGIN).min(height.saturating_sub(1));
    let x1 = (x1 + CROP_MARGIN).min(width).max(x0 + 1);
    let y1 = (y1 + CROP_MARGIN).min(height).max(y0 + 1);
    Some(Region { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
}

/// The most pixels an image in an answer has: 1200 × 20000, a tall full-page screenshot at the default width. A taller
/// one is scaled down further to fit (narrower than `max_width`): crop to the changes to read it closely. Its RGBA copy
/// is 96 MB, so with the decoded original an answer's image work stays near 360 MB at the very worst, inside a web pod.
pub const MAX_OUTPUT_PIXELS: u64 = 24_000_000;

/// The size an image of `width` × `height` goes out at: at most `max_width` wide (never wider than it is) and at most
/// [`MAX_OUTPUT_PIXELS`], keeping its proportions.
#[must_use]
pub fn output_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(1)), u64::from(height.max(1)));
    let mut out_w = w.min(u64::from(max_width.max(1)));
    let mut out_h = (h * out_w / w).max(1);
    if out_w * out_h > MAX_OUTPUT_PIXELS {
        // Scale both sides by the same factor, sqrt(limit / pixels), in integers: w × sqrt(limit / (w × h)) is
        // sqrt(w × limit / h). Both products stay far inside u64 (at most 2³² × 24 million).
        let (w0, h0) = (out_w, out_h);
        out_w = (w0 * MAX_OUTPUT_PIXELS / h0).isqrt().max(1);
        out_h = (h0 * MAX_OUTPUT_PIXELS / w0).isqrt().max(1);
    }
    (u32::try_from(out_w).unwrap_or(u32::MAX), u32::try_from(out_h).unwrap_or(u32::MAX))
}

/// An image ready for an answer: cropped (when a box is given), scaled down to `max_width` and at most
/// [`MAX_OUTPUT_PIXELS`], and encoded as PNG, or as JPEG when the PNG would be large. Returns the bytes and their media
/// type. Bytes that don't decode go out as they are.
///
/// It scales by averaging each output pixel's area in the image's own 8-bit pixels (`thumbnail_exact`), never through
/// a floating-point copy: image's `resize_exact` builds an intermediate of the input's width × the output's height ×
/// 16 bytes, 384 MB for a 1440 × 20000 screenshot at 1200 wide, and with the decode and the output one get_snapshot
/// passed a web pod's 512 MiB (sc-10076). Blocking and memory-heavy: call it through [`prepare_off_thread`].
pub fn prepare(bytes: &[u8], crop: Option<&[Region]>, max_width: u32) -> Prepared {
    let Ok(mut img) = visualci_core::image_hash::decode(bytes) else {
        return Prepared { bytes: bytes.to_vec(), media_type: "image/png", scaled_from: None };
    };
    if let Some(regions) = crop
        && let Some(b) = crop_box(regions, img.width(), img.height())
    {
        img = img.crop_imm(b.x, b.y, b.width, b.height);
    }
    let (w, h) = output_size(img.width(), img.height(), max_width);
    let mut scaled_from = None;
    if (w, h) != (img.width(), img.height()) {
        scaled_from = Some((img.width(), img.height()));
        img = img.thumbnail_exact(w, h);
    }
    let (bytes, media_type) = encode(&img);
    Prepared { bytes, media_type, scaled_from }
}

/// An image ready for an answer.
#[derive(Debug)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    /// The size it had (after any crop) when it was scaled down: fine detail may be lost, and a crop to the changes
    /// shows it at full size. `None` when it goes out at its own size.
    pub scaled_from: Option<(u32, u32)>,
}

/// Image work for MCP answers one at a time per process: each decodes a whole image (up to 256 MiB) on a blocking
/// thread, and two big ones at once would pass a web pod's memory. A call waits its turn.
static IMAGE_WORK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// [`prepare`] on a blocking thread, one at a time per process ([`IMAGE_WORK`]).
///
/// # Errors
/// When the blocking thread stops (a panic decoding a malformed image).
pub async fn prepare_off_thread(
    bytes: Vec<u8>,
    crop: Option<Vec<Region>>,
    max_width: u32,
) -> laravel::Result<Prepared> {
    let permit =
        IMAGE_WORK.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to scale an image: {e}")))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        prepare(&bytes, crop.as_deref(), max_width)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("scaling an image stopped: {e}")))
}

/// The image cropped to its changed regions (with a margin) at full size, as PNG: a bulk download's `regions` file.
/// `None` when the bytes don't decode or there are no regions.
pub fn crop_png(bytes: &[u8], regions: &[Region]) -> Option<Vec<u8>> {
    let img = visualci_core::image_hash::decode(bytes).ok()?;
    let b = crop_box(regions, img.width(), img.height())?;
    let mut png = std::io::Cursor::new(Vec::new());
    img.crop_imm(b.x, b.y, b.width, b.height).write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// An image as PNG, or as JPEG (quality 80) when the PNG would be large. Also the pull request comment's images.
pub(crate) fn encode(img: &DynamicImage) -> (Vec<u8>, &'static str) {
    if let Some(png) = png_within(img, PNG_LIMIT) {
        return (png, "image/png");
    }
    let mut png = std::io::Cursor::new(Vec::new());
    let png_ok = !streamable_png(img) && img.write_to(&mut png, ImageFormat::Png).is_ok();
    if png_ok && png.get_ref().len() <= PNG_LIMIT {
        return (png.into_inner(), "image/png");
    }
    let mut jpeg = std::io::Cursor::new(Vec::new());
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80);
    if rgb.write_with_encoder(encoder).is_ok() {
        return (jpeg.into_inner(), "image/jpeg");
    }
    if png.get_ref().is_empty() {
        let _ = img.write_to(&mut png, ImageFormat::Png);
    }
    (png.into_inner(), "image/png")
}

/// Whether [`png_within`] writes this image (8 bits a channel): others take the image crate's own encoder.
fn streamable_png(img: &DynamicImage) -> bool {
    matches!(
        img,
        DynamicImage::ImageRgba8(_)
            | DynamicImage::ImageRgb8(_)
            | DynamicImage::ImageLuma8(_)
            | DynamicImage::ImageLumaA8(_)
    )
}

/// The image as a PNG of at most `limit` bytes, or `None` when it's bigger (or not 8 bits a channel). Written a block
/// at a time into a buffer that refuses to pass `limit`, so a sheet that won't fit stops early instead of first
/// compressing all of itself in memory (a 1200 x 10000 sheet of busy pages is 40 MB or more as PNG).
fn png_within(img: &DynamicImage, limit: usize) -> Option<Vec<u8>> {
    use std::io::Write as _;

    struct Capped(Vec<u8>, usize);
    impl std::io::Write for Capped {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.len() + data.len() > self.1 {
                return Err(std::io::Error::other("past the PNG limit"));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let color = match img {
        DynamicImage::ImageRgba8(_) => png::ColorType::Rgba,
        DynamicImage::ImageRgb8(_) => png::ColorType::Rgb,
        DynamicImage::ImageLuma8(_) => png::ColorType::Grayscale,
        DynamicImage::ImageLumaA8(_) => png::ColorType::GrayscaleAlpha,
        _ => return None,
    };
    let mut out = Capped(Vec::new(), limit);
    {
        let mut encoder = png::Encoder::new(&mut out, img.width(), img.height());
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        let mut stream = writer.stream_writer().ok()?;
        stream.write_all(img.as_bytes()).ok()?;
        stream.finish().ok()?;
        writer.finish().ok()?;
    }
    Some(out.0)
}

/// The width of each cell in a contact sheet `width` pixels wide with `columns` columns (1 to 8).
#[must_use]
pub fn cell_width(columns: u32, width: u32) -> u32 {
    let columns = columns.clamp(1, 8);
    (width.saturating_sub(SHEET_GAP * (columns + 1)) / columns).max(32)
}

const SHEET_GAP: u32 = 8;

/// The most pixels a contact sheet has. Without it, one column of 48 tall pages made a 1200 x 114,056 sheet: 547 MB
/// as RGBA, another 410 MB as RGB for its JPEG, and the thumbnails besides, about 1.1 GB (sc-10076).
pub const MAX_SHEET_PIXELS: u64 = 12_000_000;

/// How tall a contact sheet's cells may be for `count` snapshots: twice their width, or less when the sheet would
/// pass [`MAX_SHEET_PIXELS`].
#[must_use]
pub fn cell_height(count: usize, columns: u32, width: u32) -> u32 {
    let columns = columns.clamp(1, 8);
    let rows = u64::from(u32::try_from(count).unwrap_or(u32::MAX).div_ceil(columns).max(1));
    let tall = MAX_SHEET_PIXELS / u64::from(width.max(1));
    let room = tall.saturating_sub(u64::from(SHEET_GAP) * (rows + 1)) / rows;
    u32::try_from(room).unwrap_or(u32::MAX).clamp(16, cell_width(columns, width) * 2)
}

/// One snapshot's thumbnail for a contact sheet: within `cell_w` x `cell_h` ([`cell_height`]), keeping its
/// proportions, in 8-bit RGBA. `None` when the bytes don't decode. Blocking and memory-heavy (a whole decode): call it
/// through [`thumbnail_off_thread`].
#[must_use]
pub fn thumbnail(bytes: &[u8], cell_w: u32, cell_h: u32) -> Option<DynamicImage> {
    let img = visualci_core::image_hash::decode(bytes).ok()?;
    let h = (u64::from(img.height()) * u64::from(cell_w) / u64::from(img.width().max(1))).max(1);
    let h = u32::try_from(h).unwrap_or(u32::MAX).min(cell_h);
    Some(DynamicImage::ImageRgba8(img.thumbnail(cell_w, h).to_rgba8()))
}

/// [`thumbnail`] on a blocking thread, one image at a time per process ([`IMAGE_WORK`]): a contact sheet keeps each
/// small thumbnail, never the files or their decodes, so its memory is one decode plus 48 thumbnails (sc-10076).
///
/// # Errors
/// When the blocking thread stops (a panic decoding a malformed image).
pub async fn thumbnail_off_thread(bytes: Vec<u8>, cell_w: u32, cell_h: u32) -> laravel::Result<Option<DynamicImage>> {
    let permit =
        IMAGE_WORK.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to make a thumbnail: {e}")))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        thumbnail(&bytes, cell_w, cell_h)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("making a thumbnail stopped: {e}")))
}

/// Contact sheets made at once per process. Each holds its thumbnails (up to [`MAX_SHEET_PIXELS`], about 48 MB as RGBA)
/// while it waits its turn for [`IMAGE_WORK`], and one file being fetched: eight worst-case sheets at once (the MCP
/// tool slots) would hold about 400 MB before any decode, past a web pod's memory. Two at a time hold about 90 MB of
/// thumbnails, plus the one sheet being laid out and encoded (under [`IMAGE_WORK`]: about 46 MB as RGBA, 34 MB as RGB
/// for a JPEG, and the answer); the others wait, within their tool call's deadline.
static SHEETS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// A contact sheet of these images (each a blob's hash, `None` for a snapshot with none), [`SHEETS`] at a time per
/// process, fetched one at a time with
/// `fetch` and each made into its thumbnail straight away, so it never holds more than one file and one decode
/// ([`contact_sheet`] lays them out, also on a blocking thread). A file `fetch` can't get leaves its cell grey.
///
/// # Errors
/// When a blocking thread stops.
pub async fn sheet_of<F, Fut>(
    sources: Vec<Option<String>>,
    mut fetch: F,
    columns: u32,
    width: u32,
) -> laravel::Result<(Vec<u8>, &'static str)>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Option<Vec<u8>>>,
{
    let _sheet =
        SHEETS.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to start a contact sheet: {e}")))?;
    let (cell_w, cell_h) = (cell_width(columns, width), cell_height(sources.len(), columns, width));
    let mut thumbs = Vec::with_capacity(sources.len());
    for sha in sources {
        let bytes = match sha {
            Some(sha) => fetch(sha).await,
            None => None,
        };
        thumbs.push(match bytes {
            Some(bytes) => thumbnail_off_thread(bytes, cell_w, cell_h).await?,
            None => None,
        });
    }
    let permit =
        IMAGE_WORK.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to make a contact sheet: {e}")))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        contact_sheet(&thumbs, columns, width)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("making a contact sheet stopped: {e}")))
}

/// Thumbnails ([`thumbnail`], made at [`cell_width`]) laid out in a grid, left to right and top to bottom, `columns`
/// wide, in a `width`-pixel image. Each cell has a thin border so neighbouring white pages stay apart. Missing images
/// leave their cell grey.
pub fn contact_sheet(thumbs: &[Option<DynamicImage>], columns: u32, width: u32) -> (Vec<u8>, &'static str) {
    let columns = columns.clamp(1, 8);
    let gap = SHEET_GAP;
    let cell_w = cell_width(columns, width);
    let empty_h = (cell_w / 2).min(cell_height(thumbs.len(), columns, width));
    // Cells are as tall as the tallest thumbnail in their row, capped by [`cell_height`].
    let rows = (u32::try_from(thumbs.len()).unwrap_or(0)).div_ceil(columns).max(1);
    let row_heights: Vec<u32> = (0..rows)
        .map(|r| {
            (0..columns)
                .filter_map(|c| thumbs.get((r * columns + c) as usize))
                .map(|t| t.as_ref().map_or(empty_h, |t| t.height()))
                .max()
                .unwrap_or(empty_h)
        })
        .collect();
    let height = row_heights.iter().sum::<u32>() + gap * (rows + 1);
    let mut sheet = RgbaImage::from_pixel(width, height, Rgba([246, 247, 249, 255]));
    let mut y = gap;
    for (r, row_h) in row_heights.iter().enumerate() {
        for c in 0..columns {
            let i = r * columns as usize + c as usize;
            if i >= thumbs.len() {
                break;
            }
            let x = gap + c * (cell_w + gap);
            let (w, h) = thumbs[i].as_ref().map_or((cell_w, empty_h), |t| t.dimensions());
            // Border, then the thumbnail (or grey when there's none).
            for bx in x.saturating_sub(1)..(x + w + 1).min(width) {
                for by in y.saturating_sub(1)..(y + h + 1).min(height) {
                    sheet.put_pixel(bx, by, Rgba([200, 204, 212, 255]));
                }
            }
            match &thumbs[i] {
                Some(t) => image::imageops::overlay(&mut sheet, t, i64::from(x), i64::from(y)),
                None => {
                    for bx in x..(x + w).min(width) {
                        for by in y..(y + h).min(height) {
                            sheet.put_pixel(bx, by, Rgba([225, 228, 233, 255]));
                        }
                    }
                }
            }
        }
        y += row_h + gap;
    }
    encode(&DynamicImage::ImageRgba8(sheet))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img).write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn scales_down_to_the_width() {
        let prepared = prepare(&png(2400, 1000), None, 1200);
        assert_eq!(prepared.scaled_from, Some((2400, 1000)), "says it was scaled, from what");
        let bytes = prepared.bytes;
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (1200, 500));
        let prepared = prepare(&png(400, 100), None, 1200);
        assert_eq!(prepared.scaled_from, None, "at its own size");
        let bytes = prepared.bytes;
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 400, "small images aren't scaled up");
    }

    #[test]
    fn crops_to_the_changed_regions_with_a_margin() {
        let regions =
            [Region { x: 100, y: 100, width: 10, height: 10 }, Region { x: 300, y: 150, width: 20, height: 5 }];
        assert_eq!(crop_box(&regions, 1000, 1000), Some(Region { x: 68, y: 68, width: 284, height: 119 }));
        // Clamped to the image.
        let edge = [Region { x: 0, y: 990, width: 10, height: 10 }];
        assert_eq!(crop_box(&edge, 1000, 1000), Some(Region { x: 0, y: 958, width: 42, height: 42 }));
        let bytes = prepare(&png(1000, 1000), Some(&regions), 1200).bytes;
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (284, 119));
    }

    #[test]
    fn a_contact_sheet_fits_its_width() {
        let images = [Some(png(800, 600)), None, Some(png(400, 1600)), Some(png(1440, 900)), Some(png(10, 10))];
        let thumbs: Vec<_> =
            images.iter().map(|b| b.as_ref().and_then(|b| thumbnail(b, cell_width(4, 1200), 2400))).collect();
        let (bytes, _) = contact_sheet(&thumbs, 4, 1200);
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!(img.width(), 1200);
        assert!(img.height() > 200 && img.height() < 2000, "{}", img.height());
    }

    #[test]
    fn one_column_of_many_tall_pages_stays_within_the_sheet_limit() {
        // 48 pages, each 8 times taller than wide, in one column: cells shrink so the sheet stays within the limit.
        let (cell_w, cell_h) = (cell_width(1, 1200), cell_height(48, 1, 1200));
        assert!(cell_h < cell_w * 2, "{cell_h}");
        let thumb = thumbnail(&png(300, 2400), cell_w, cell_h).unwrap();
        assert!(thumb.height() <= cell_h);
        let (bytes, _) = contact_sheet(&vec![Some(thumb); 48], 1, 1200);
        let img = image::load_from_memory(&bytes).unwrap();
        assert!(
            u64::from(img.width()) * u64::from(img.height()) <= MAX_SHEET_PIXELS,
            "{}x{}",
            img.width(),
            img.height()
        );
        // A few pages keep the full cell: twice its width.
        assert_eq!(cell_height(4, 4, 1200), cell_width(4, 1200) * 2);
    }
}
