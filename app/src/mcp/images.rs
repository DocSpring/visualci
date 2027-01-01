//! Images for MCP answers, sized for an agent to read: scaled to a width, optionally cropped to what changed or to a
//! region the agent names, and
//! re-encoded as JPEG when a PNG would be large. And contact sheets: many snapshots' thumbnails in one image.

use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use visualci_core::diff::Region;
use visualci_report::encode::encode;

use super::image_rows::Opened;

/// The default width of images in answers.
pub const DEFAULT_MAX_WIDTH: u32 = 1200;
/// Margin around the changed regions when cropping.
const CROP_MARGIN: u32 = 32;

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

/// What to cut an image to before scaling it.
#[derive(Debug, Clone)]
pub enum Crop {
    /// The changed regions, with a margin.
    Changed(Vec<Region>),
    /// A region the agent named, in the image's own pixels, as far as it lies inside the image.
    Exact(Region),
}

/// `region` inside `width` × `height`, or `None` when none of it is.
pub fn within(region: Region, width: u32, height: u32) -> Option<Region> {
    if region.x >= width || region.y >= height || region.width == 0 || region.height == 0 {
        return None;
    }
    let x1 = region.x.saturating_add(region.width).min(width);
    let y1 = region.y.saturating_add(region.height).min(height);
    Some(Region { x: region.x, y: region.y, width: x1 - region.x, height: y1 - region.y })
}

/// The most pixels an image in an answer has: 1200 × 20000, a tall full-page screenshot at the default width. A taller
/// one is scaled down further to fit (narrower than `max_width`): crop to the changes to read it closely. Its RGBA copy
/// is 96 MB, so with the decoded original an answer's image work stays near 360 MB at the very worst, inside a web pod.
pub const MAX_OUTPUT_PIXELS: u64 = 24_000_000;

/// The tallest image in an answer: JPEG's limit, so a large one can still go out as JPEG (a phone's full-page
/// screenshot can be 71,067 tall).
pub const MAX_OUTPUT_HEIGHT: u64 = 65_535;

/// The size an image of `width` × `height` goes out at: at most `max_width` wide (never wider than it is), at most
/// [`MAX_OUTPUT_PIXELS`] and at most [`MAX_OUTPUT_HEIGHT`] tall, keeping its proportions.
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
    if out_h > MAX_OUTPUT_HEIGHT {
        out_w = (out_w * MAX_OUTPUT_HEIGHT / out_h).max(1);
        out_h = MAX_OUTPUT_HEIGHT;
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
/// passed a web pod's 512 MiB (sc-10076). An image over [`super::image_rows::WHOLE_DECODE_MAX_PIXELS`] is never
/// decoded whole: its rows are read one at a time and only the cut's are kept, so its memory is the output's (about
/// 96 MB at most, and a JPEG's RGB copy). Blocking: call it through [`prepare_off_thread`].
pub fn prepare(bytes: &[u8], crop: Option<&Crop>, max_width: u32) -> Prepared {
    let as_sent = || Prepared { bytes: bytes.to_vec(), media_type: "image/png", ..Prepared::default() };
    let mut opened = super::image_rows::open(bytes);
    let (width, height) = opened.size();
    match opened {
        Opened::NotImage => return as_sent(),
        Opened::TooLarge(w, h) => return Prepared { too_large: Some((w, h)), ..Prepared::default() },
        Opened::Whole(_) | Opened::Rows(_) => {}
    }
    let cut = match crop {
        Some(Crop::Changed(regions)) => crop_box(regions, width, height),
        Some(Crop::Exact(region)) => {
            let Some(cut) = within(*region, width, height) else {
                return Prepared { outside: true, ..Prepared::default() };
            };
            Some(cut)
        }
        None => None,
    };
    let cut = cut.unwrap_or(Region { x: 0, y: 0, width, height });
    let (w, h) = output_size(cut.width, cut.height, max_width);
    let scaled_from = ((w, h) != (cut.width, cut.height)).then_some((cut.width, cut.height));
    let img = match &mut opened {
        Opened::Whole(img) => {
            let mut img = DynamicImage::ImageRgba8(std::mem::take(img));
            if (cut.width, cut.height) != (width, height) {
                img = img.crop_imm(cut.x, cut.y, cut.width, cut.height);
            }
            if scaled_from.is_some() {
                img = img.thumbnail_exact(w, h);
            }
            img
        }
        // A large image: only the cut's rows, averaged into the output as they're read (`image_rows`)
        // (A file that fails part-way is never decoded whole instead: it's answered as too large.)
        Opened::Rows(rows) => match super::image_rows::scaled(rows, cut, w, h) {
            Ok(img) => DynamicImage::ImageRgba8(img),
            Err(_) => return Prepared { too_large: Some((width, height)), ..Prepared::default() },
        },
        Opened::NotImage | Opened::TooLarge(..) => return as_sent(),
    };
    let (bytes, media_type) = encode(&img);
    Prepared { bytes, media_type, scaled_from, ..Prepared::default() }
}

/// An image ready for an answer.
#[derive(Debug, Default)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    /// The size it had (after any crop) when it was scaled down: fine detail may be lost, and a crop to the changes
    /// shows it at full size. `None` when it goes out at its own size.
    pub scaled_from: Option<(u32, u32)>,
    /// The region named lies outside this image (a base page smaller than the head): no image to send.
    pub outside: bool,
    /// Its size, when it's too large to prepare here (`image_rows::Opened::TooLarge`): no image to send.
    pub too_large: Option<(u32, u32)>,
}

/// [`prepare`] on a blocking thread, one at a time per process ([`crate::image_work`]).
///
/// # Errors
/// When the blocking thread stops (a panic decoding a malformed image).
pub async fn prepare_off_thread(bytes: Vec<u8>, crop: Option<Crop>, max_width: u32) -> laravel::Result<Prepared> {
    let permit = crate::image_work::permit("scale an image").await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        prepare(&bytes, crop.as_ref(), max_width)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("scaling an image stopped: {e}")))
}

/// The image cropped to its changed regions (with a margin) at full size, as PNG: a bulk download's `regions` file.
/// `None` when the bytes don't decode or there are no regions.
pub fn crop_png(bytes: &[u8], regions: &[Region]) -> Option<Vec<u8>> {
    let mut opened = super::image_rows::open(bytes);
    let (width, height) = opened.size();
    let b = crop_box(regions, width, height)?;
    match &mut opened {
        Opened::Whole(img) => {
            let mut png = std::io::Cursor::new(Vec::new());
            let img = DynamicImage::ImageRgba8(std::mem::take(img));
            img.crop_imm(b.x, b.y, b.width, b.height).write_to(&mut png, ImageFormat::Png).ok()?;
            Some(png.into_inner())
        }
        // Written a row at a time: a tall screenshot's full-size crop never holds the image
        Opened::Rows(rows) => super::image_rows::cut_png(rows, b).ok(),
        Opened::TooLarge(..) | Opened::NotImage => None,
    }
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
/// proportions, in 8-bit RGBA. `None` when the bytes don't decode. Blocking (a large image is read a row at a time, a
/// smaller one decoded whole): call it
/// through [`thumbnail_off_thread`].
#[must_use]
pub fn thumbnail(bytes: &[u8], cell_w: u32, cell_h: u32) -> Option<DynamicImage> {
    let mut opened = super::image_rows::open(bytes);
    let (width, height) = opened.size();
    let h = (u64::from(height) * u64::from(cell_w) / u64::from(width.max(1))).max(1);
    let h = u32::try_from(h).unwrap_or(u32::MAX).min(cell_h);
    match &mut opened {
        Opened::Whole(img) => {
            let img = DynamicImage::ImageRgba8(std::mem::take(img));
            Some(DynamicImage::ImageRgba8(img.thumbnail(cell_w, h).to_rgba8()))
        }
        // A large image: its rows averaged into the thumbnail as they're read. It fits within cell_w x h, keeping its
        // proportions, as `thumbnail` does
        Opened::Rows(rows) => {
            let (w, h) = fit(width, height, cell_w, h);
            super::image_rows::scaled(rows, Region { x: 0, y: 0, width, height }, w, h)
                .ok()
                .map(DynamicImage::ImageRgba8)
        }
        Opened::TooLarge(..) | Opened::NotImage => None,
    }
}

/// `width` x `height` scaled to fit within `max_w` x `max_h`, keeping its proportions.
fn fit(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h, mw, mh) =
        (u64::from(width.max(1)), u64::from(height.max(1)), u64::from(max_w.max(1)), u64::from(max_h.max(1)));
    let (out_w, out_h) = if w * mh >= h * mw { (mw, (h * mw / w).max(1)) } else { ((w * mh / h).max(1), mh) };
    (u32::try_from(out_w).unwrap_or(u32::MAX), u32::try_from(out_h).unwrap_or(u32::MAX))
}

/// [`thumbnail`] on a blocking thread, one image at a time per process ([`crate::image_work`]): a contact sheet keeps each
/// small thumbnail, never the files or their decodes, so its memory is one decode plus 48 thumbnails (sc-10076).
///
/// # Errors
/// When the blocking thread stops (a panic decoding a malformed image).
pub async fn thumbnail_off_thread(bytes: Vec<u8>, cell_w: u32, cell_h: u32) -> laravel::Result<Option<DynamicImage>> {
    let permit = crate::image_work::permit("make a thumbnail").await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        thumbnail(&bytes, cell_w, cell_h)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("making a thumbnail stopped: {e}")))
}

/// Contact sheets made at once per process. Each holds its thumbnails (up to [`MAX_SHEET_PIXELS`], about 48 MB as RGBA)
/// while it waits its turn for [`crate::image_work`], and one file being fetched: eight worst-case sheets at once (the MCP
/// tool slots) would hold about 400 MB before any decode, past a web pod's memory. Two at a time hold about 90 MB of
/// thumbnails, plus the one sheet being laid out and encoded (under [`crate::image_work`]: about 46 MB as RGBA, 34 MB as RGB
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
    let permit = crate::image_work::permit("make a contact sheet").await?;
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
    fn a_tall_screenshot_is_cropped_and_scaled_without_a_whole_decode() {
        // 1440 x 12,000 at 2x proportions: 17 million pixels, read a row at a time (build 6490's OOM)
        let bytes = png(1440, 12_000);
        let regions = vec![Region { x: 100, y: 11_000, width: 200, height: 100 }];
        let prepared = prepare(&bytes, Some(&Crop::Changed(regions)), 1200);
        let img = image::load_from_memory(&prepared.bytes).unwrap();
        assert_eq!((img.width(), img.height()), (264, 164), "the changes with their margin, at full size");
        let prepared = prepare(&bytes, None, 1200);
        assert_eq!(prepared.scaled_from, Some((1440, 12_000)));
        let img = image::load_from_memory(&prepared.bytes).unwrap();
        assert_eq!((img.width(), img.height()), (1200, 10_000));
        let thumb = thumbnail(&bytes, 300, 600).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (72, 600), "within the cell, in proportion");
        let crop = image::load_from_memory(&crop_png(&bytes, &[Region { x: 0, y: 0, width: 10, height: 10 }]).unwrap())
            .unwrap();
        assert_eq!((crop.width(), crop.height()), (42, 42));
    }

    #[test]
    fn a_phone_screenshot_taller_than_jpeg_allows_goes_out_within_it() {
        // user:20's build 151: 375 x 71,067, 26.6 million pixels.
        let bytes = png(375, 71_067);
        assert_eq!(output_size(375, 71_067, 1200), (344, 65_535));
        let prepared = prepare(&bytes, None, 1200);
        assert_eq!(prepared.scaled_from, Some((375, 71_067)));
        let img = image::load_from_memory(&prepared.bytes).unwrap();
        assert_eq!((img.width(), img.height()), (344, 65_535));
        let regions = vec![Region { x: 10, y: 70_000, width: 100, height: 50 }];
        let cut = image::load_from_memory(&prepare(&bytes, Some(&Crop::Changed(regions)), 1200).bytes).unwrap();
        assert_eq!((cut.width(), cut.height()), (142, 114), "the change near the bottom, at full size");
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
        let bytes = prepare(&png(1000, 1000), Some(&Crop::Changed(regions.to_vec())), 1200).bytes;
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (284, 119));
    }

    #[test]
    fn a_named_region_is_cut_at_full_size_and_kept_inside_the_image() {
        let r = |x, y, width, height| Region { x, y, width, height };
        assert_eq!(within(r(100, 200, 50, 40), 1000, 1000), Some(r(100, 200, 50, 40)));
        assert_eq!(within(r(980, 990, 50, 40), 1000, 1000), Some(r(980, 990, 20, 10)));
        assert_eq!(within(r(1000, 0, 10, 10), 1000, 1000), None);
        assert_eq!(within(r(0, 0, 0, 10), 1000, 1000), None);
        let prepared = prepare(&png(3000, 3000), Some(&Crop::Exact(r(10, 10, 400, 300))), 1200);
        assert_eq!(prepared.scaled_from, None, "a region narrower than max_width goes out at its own size");
        let img = image::load_from_memory(&prepared.bytes).expect("decodes");
        assert_eq!((img.width(), img.height()), (400, 300));
        assert!(prepare(&png(100, 100), Some(&Crop::Exact(r(200, 0, 10, 10))), 1200).outside);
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
