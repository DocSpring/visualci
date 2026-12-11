//! Image diffs.
//!
//! Two ways to count a pixel as changed:
//! - **Exact** (`threshold == 0`, anti-aliasing counted): any difference in any channel. The default for documents,
//!   which are rendered in one pinned environment, so any difference is real. A single checkbox on a 140 dpi page is
//!   about 0.00002 of its pixels.
//! - **Perceptual** (`threshold > 0`): the YIQ colour distance must pass the threshold, and pixels that look like
//!   anti-aliasing can be ignored. For browser screenshots. The algorithm is pixelmatch's (Mapbox, ISC licence),
//!   reimplemented here.
//!
//! The result lists changed regions (bounding boxes of 16 px tiles with changes, joined when they touch) and a diff
//! fingerprint (a hash of the changed-tile map) that ignore rules match on, so the same flaky change is recognised
//! from run to run.
//!
//! When the two images differ in width there are no regions: `size_changed` is the change. A page that went from
//! Letter to A4 was laid out again, so boxes from comparing it pixel for pixel at the same coordinates mean nothing,
//! and its right and bottom strips joined into one box over the whole page. When only the height changed (a
//! screenshot that grew taller), the regions box what differs in the rows both images have, and the strip only one
//! has gets one box of its own, never merged with them. The strips count as changed pixels and show red in the
//! overlay.
//!
//! Masked areas (an ignore rule's `region` and `rects`) are left out: a pixel there is never counted as changed, nor
//! part of a region or the fingerprint. The overlay hatches them, and the result lists them with the changed pixels
//! they hid.

use image::{Rgba, RgbaImage};

use crate::image_hash::{Rows, lock_whole_decodes};
use serde::{Deserialize, Serialize};

/// The diff's version, part of the diff cache key: a new one makes cached diffs compute again. 2: a width change has
/// no regions, and a height change boxes its strip apart from what changed in the rows both images have. 3: blocks that
/// moved up or down are compared where they came from ([`crate::moves`]). 5: blocks a fraction of a pixel off too
/// ([`crate::moves_subpixel`]).
pub const ALGORITHM: &str = "vci-diff-5";
/// The version hashed into diff fingerprints, kept apart from [`ALGORITHM`] so a change that leaves the changed-tile
/// map alone doesn't make every ignored change (matched by fingerprint) show again.
const FINGERPRINT_VERSION: &str = "vci-diff-1";
pub(crate) const TILE: u32 = 16;
const MAX_REGIONS: usize = 200;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DiffOptions {
    /// 0 for exact; otherwise 0..1, pixelmatch's colour threshold (0.1 is its default).
    pub threshold: f64,
    /// Don't count pixels that look like anti-aliasing: at threshold 0 too, where the colours must otherwise match
    /// exactly.
    pub ignore_anti_aliasing: bool,
}

impl DiffOptions {
    pub const EXACT: Self = Self { threshold: 0.0, ignore_anti_aliasing: false };
    pub const BROWSER: Self = Self { threshold: 0.1, ignore_anti_aliasing: true };
    /// What a screenshot (an image snapshot) is compared with when nothing sets its options: a colour difference under
    /// 0.05 and anti-aliasing don't count. It absorbs the text and edge rendering a browser varies between runs, and
    /// still counts a colour change past a few grey levels.
    pub const SCREENSHOT: Self = Self { threshold: 0.05, ignore_anti_aliasing: true };
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self::EXACT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiffResult {
    pub algorithm: String,
    /// The canvas both images were compared on (the larger of each dimension).
    pub width: u32,
    pub height: u32,
    pub size_changed: bool,
    pub changed_pixels: u64,
    /// Changed pixels over the canvas's pixels.
    pub changed_fraction: f64,
    pub anti_aliased_pixels: u64,
    pub regions: Vec<Region>,
    /// Hash of the changed-tile map; `None` when nothing changed.
    pub fingerprint: Option<String>,
    /// The masked areas, in canvas pixels: left out of the counts, regions and fingerprint.
    #[serde(default)]
    pub masked: Vec<Region>,
    /// Pixels inside the masked areas that differ: changes the mask hid.
    #[serde(default)]
    pub masked_pixels: u64,
    /// The pattern that made each masked area, in `masked`'s order: `""` for an edge band or a rectangle. Empty when
    /// no area came from a pattern.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masked_labels: Vec<String>,
    /// Blocks that moved up or down, whose pixels match where they came from (`moves`): left out of the counts,
    /// regions and boxes. Empty when nothing moved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<crate::moves::Moved>,
    /// Solid areas that changed faintly, each pixel under the threshold ([`crate::faint`]): their pixels count as
    /// changed, and each box is shown with a note.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faint: Vec<Region>,
}

impl DiffResult {
    pub fn is_identical(&self) -> bool {
        self.changed_pixels == 0 && !self.size_changed
    }

    /// Whether the change passes a tolerance given as a fraction of the canvas's pixels (0 = any change counts).
    pub fn exceeds(&self, max_changed_fraction: f64) -> bool {
        self.size_changed || (self.changed_pixels > 0 && self.changed_fraction > max_changed_fraction)
    }
}

/// Compare two images. Returns the result and an overlay image: the head image faded, changed pixels red,
/// anti-aliased pixels yellow.
pub fn diff(base: &RgbaImage, head: &RgbaImage, options: DiffOptions) -> (DiffResult, RgbaImage) {
    diff_masked(base, head, options, &[])
}

/// [`diff`], leaving out the masked areas (in canvas pixels): their pixels never count as changed, and the overlay
/// hatches them.
pub fn diff_masked(
    base: &RgbaImage,
    head: &RgbaImage,
    options: DiffOptions,
    masked: &[Region],
) -> (DiffResult, RgbaImage) {
    let (width, height) = (base.width().max(head.width()), base.height().max(head.height()));
    let mut overlay = Vec::with_capacity(width as usize * height as usize * 4);
    let exact = options.threshold <= 0.0;
    let (blocks, fractional) = in_memory_blocks(base, head, exact);
    let faint =
        crate::faint::find(&mut Whole(base), &mut Whole(head), options, (&blocks, Some(&mut Whole(base))), masked);
    let Ok(faint) = faint else { unreachable!("an image in memory has every row") };
    let moved = (&blocks[..], Some(&mut Whole(base)), fractional.as_ref());
    let result = diff_rows(&mut Whole(base), &mut Whole(head), options, masked, (moved, &faint), |row| {
        overlay.extend_from_slice(row);
        Ok(())
    });
    let Ok(result) = result else { unreachable!("an image in memory has every row") };
    let overlay = RgbaImage::from_raw(width, height, overlay).expect("a row for every line of the canvas");
    (result, overlay)
}

/// The blocks that moved between two images in memory: whole rows that match exactly ([`crate::moves`]), else, in an
/// exact diff, blocks a fraction of a pixel off with which of their pixels changed ([`crate::moves_subpixel`]).
fn in_memory_blocks(
    base: &RgbaImage,
    head: &RgbaImage,
    exact: bool,
) -> (Vec<crate::moves::Moved>, Option<crate::moves_subpixel::Changes>) {
    let blocks =
        crate::moves::blocks(&crate::moves::prints_whole(base, exact), &crate::moves::prints_whole(head, exact));
    crate::moves_subpixel::add(base, head, exact, blocks)
}

/// Decode two image files and diff them ([`diff_masked`], with `mask` resolved against their canvas). The overlay comes
/// as a PNG, unless the images are identical.
///
/// The images are read a row at a time ([`Rows`]) and the overlay written the same way, so a tall full-page screenshot
/// costs a few rows of memory, not three full-size images and a PNG encoder's copy (VISUALCI-PROD-SERVER-6: a
/// 2880x14000 pair took over 600 MB). Files that can't be read a row at a time are decoded whole, one comparison at a
/// time in the process ([`crate::image_hash::WHOLE_DECODES`]). The result and the overlay's pixels are exactly [`diff_masked`]'s.
///
/// # Errors
/// When a file isn't an image [`crate::image_hash::decode`] reads (its error), either is past its size limits or the
/// two together are past [`crate::image_hash::MAX_COMPARE_PIXELS`] (a message saying which), or the overlay can't be
/// encoded.
pub fn diff_files(
    base: &[u8],
    head: &[u8],
    options: DiffOptions,
    mask: &crate::config::ImageMask,
) -> Result<(DiffResult, Option<Vec<u8>>), image::ImageError> {
    type Pass = Result<(DiffResult, Option<Vec<u8>>), Failed>;
    use crate::image_hash::{MAX_COMPARE_PIXELS, dimensions, size_refusal};
    if let (Some((bw, bh)), Some((hw, hh))) = (dimensions(base), dimensions(head)) {
        let refused = |why: String| Err(image::ImageError::IoError(std::io::Error::other(why)));
        if let Some(why) = size_refusal(bw, bh) {
            return refused(format!("the baseline is {why}"));
        }
        if let Some(why) = size_refusal(hw, hh) {
            return refused(format!("the new image is {why}"));
        }
        let (w, h) = (bw.max(hw), bh.max(hh));
        if u64::from(w) * u64::from(h) > MAX_COMPARE_PIXELS {
            return refused(format!(
                "{bw}x{bh} and {hw}x{hh} pixels are compared on a {w}x{h} canvas, past the {} million pixels two \
                 images may be compared on",
                MAX_COMPARE_PIXELS / 1_000_000
            ));
        }
    }
    let streamed = |stored: bool| -> Result<Pass, image::ImageError> {
        let _whole = (!Rows::streams(base) || !Rows::streams(head)).then(lock_whole_decodes);
        Ok(diff_streams(&|b| Rows::open(b), (base, head), options, mask, stored))
    };
    let whole = |stored: bool| -> Result<Pass, image::ImageError> {
        let _whole = lock_whole_decodes();
        let open = |b| -> Result<Rows<'_>, image::ImageError> { Rows::decoded(b) };
        Ok(diff_streams(&open, (base, head), options, mask, stored))
    };
    let (mut stored, mut decode_whole) = (false, false);
    loop {
        let pass = if decode_whole { whole(stored)? } else { streamed(stored)? };
        match pass {
            Ok(done) => return Ok(done),
            // The overlay compresses worse than storing it: written again stored, as the image crate's encoder does.
            Err(Failed::TooLarge) if !stored => stored = true,
            // The streaming decoder gave up part-way through a file: decode both whole, as before, for the image
            // crate's own answer (its pixels, or its error).
            Err(Failed::Rows) if !decode_whole => decode_whole = true,
            Err(Failed::Open(e)) => return Err(e),
            Err(Failed::Encode(e)) => return Err(image::ImageError::IoError(e)),
            Err(e) => return Err(image::ImageError::IoError(std::io::Error::other(format!("{e:?}")))),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Failed {
    /// A file the decoder refused: its error, as before rows were read.
    Open(image::ImageError),
    Rows,
    /// The overlay compresses worse than storing it ([`crate::overlay_png::TooLarge`]).
    TooLarge,
    Encode(std::io::Error),
}

/// The most an image's decoded pixels may take for a diff to decode it whole, once ([`diff_streams`]): 2.5 million
/// pixels, which takes in a 1920 x 1080 screenshot and an A4 page rendered at 150 dpi. A larger one is read a row at a
/// time, once for its rows' prints and again for the diff. What a comparison holds is counted by the server's compare
/// budget, which reads this.
pub const IN_MEMORY_BYTES: u64 = 10 * 1024 * 1024;

/// Whether an image of this size is decoded whole for a diff ([`IN_MEMORY_BYTES`]).
#[must_use]
pub fn decodes_whole(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) * 4 <= IN_MEMORY_BYTES
}

/// The files' rows, read by `open` (a row at a time, or decoded whole). Two images that both fit [`IN_MEMORY_BYTES`]
/// are read once into memory, and their rows' prints ([`crate::moves`]), the alignment and the diff all come from
/// there. Larger ones are read a row at a time: once for their rows' prints, then for the diff, and the baseline a
/// third time to follow the blocks that moved, when any did. The overlay is written as it goes (stored uncompressed
/// when `stored`).
fn diff_streams<'b>(
    open: &dyn Fn(&'b [u8]) -> Result<Rows<'b>, image::ImageError>,
    (base_bytes, head_bytes): (&'b [u8], &'b [u8]),
    options: DiffOptions,
    mask: &crate::config::ImageMask,
    stored: bool,
) -> Result<(DiffResult, Option<Vec<u8>>), Failed> {
    let reader = |bytes| open(bytes).map_err(Failed::Open);
    let exact = options.threshold <= 0.0;
    let (base, head) = (reader(base_bytes)?, reader(head_bytes)?);
    if decodes_whole(base.width(), base.height()) && decodes_whole(head.width(), head.height()) && !tests::streaming() {
        let (base, head) = (whole(base)?, whole(head)?);
        let (blocks, fractional) = in_memory_blocks(&base, &head, exact);
        let faint = |masked: &[Region]| {
            crate::faint::find(
                &mut Whole(&base),
                &mut Whole(&head),
                options,
                (&blocks, Some(&mut Whole(&base))),
                masked,
            )
        };
        let pair = (&mut Whole(&base), &mut Whole(&head), Some(&mut Whole(&base)));
        return overlay_pass(pair, (&blocks, fractional.as_ref(), faint), options, mask, stored);
    }
    let prints = |mut rows: Rows<'b>| crate::moves::prints(&mut rows, exact);
    let blocks = crate::moves::blocks(&prints(base)?, &prints(head)?);
    let (mut base, mut head) = (Window::new(reader(base_bytes)?), Window::new(reader(head_bytes)?));
    let mut shifted = if blocks.is_empty() { None } else { Some(Window::new(reader(base_bytes)?)) };
    // Faint areas need a pass of their own before the overlay's: the images are read again, only past the threshold 0
    let faint = |masked: &[Region]| {
        if options.threshold <= 0.0 {
            return Ok(crate::faint::Faint::none());
        }
        let (mut base, mut head) = (Window::new(reader(base_bytes)?), Window::new(reader(head_bytes)?));
        let mut again = if blocks.is_empty() { None } else { Some(Window::new(reader(base_bytes)?)) };
        crate::faint::find(&mut base, &mut head, options, (&blocks, again.as_mut()), masked)
    };
    overlay_pass((&mut base, &mut head, shifted.as_mut()), (&blocks, None, faint), options, mask, stored)
}

/// Every row of an image read into memory.
fn whole(mut rows: Rows<'_>) -> Result<RgbaImage, Failed> {
    let (width, height) = (rows.width(), rows.height());
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for _ in 0..height {
        pixels.extend_from_slice(rows.next_row().map_err(|_| Failed::Rows)?);
    }
    rows.finish().map_err(|_| Failed::Rows)?;
    RgbaImage::from_raw(width, height, pixels).ok_or(Failed::Rows)
}

/// The diff of the two images (`shifted`: the baseline again, for the blocks that moved), its overlay written as it
/// goes (stored uncompressed when `stored`).
fn overlay_pass<B: Pixels, H: Pixels>(
    (base, head, shifted): (&mut B, &mut H, Option<&mut B>),
    (blocks, fractional, faint): (
        &[crate::moves::Moved],
        Option<&crate::moves_subpixel::Changes>,
        impl FnOnce(&[Region]) -> Result<crate::faint::Faint, Failed>,
    ),
    options: DiffOptions,
    mask: &crate::config::ImageMask,
    stored: bool,
) -> Result<(DiffResult, Option<Vec<u8>>), Failed> {
    use crate::overlay_png::{OverlayPng, StoredOverlay};
    let (width, height) = (base.width().max(head.width()), base.height().max(head.height()));
    let (masked, labels): (Vec<_>, Vec<_>) = mask.resolve_labelled(width, height).into_iter().unzip();
    let faint = faint(&masked)?;
    let (mut result, png) = if stored {
        let mut png = StoredOverlay::new(width, height).map_err(Failed::Encode)?;
        let result = diff_rows(base, head, options, &masked, ((blocks, shifted, fractional), &faint), |row| {
            png.row(row).map_err(Failed::Encode)
        })?;
        (result, png.finish().map_err(Failed::Encode)?)
    } else {
        let mut png = OverlayPng::new(width, height).map_err(Failed::Encode)?;
        let result = diff_rows(base, head, options, &masked, ((blocks, shifted, fractional), &faint), |row| {
            png.row(row).map_err(Failed::Encode)
        })?;
        (result, png.finish().map_err(Failed::Encode)?.map_err(|_| Failed::TooLarge)?)
    };
    if labels.iter().any(|l| !l.is_empty()) {
        result.masked_labels = labels;
    }
    let identical = result.is_identical();
    Ok((result, (!identical).then_some(png)))
}

/// The blocks that moved, a second reader of the baseline for their rows, and which pixels of the blocks a fraction of a
/// pixel off changed ([`diff_rows`]).
type MovedRows<'a, B> = (&'a [crate::moves::Moved], Option<&'a mut B>, Option<&'a crate::moves_subpixel::Changes>);

/// The diff, row by row: each row of the overlay goes to `out` as it's made, and only the changed-tile map (a bit for
/// each 16 px tile) is kept for the regions and fingerprint.
/// `moved`: the blocks that moved ([`crate::moves`]), a second reader of the baseline, whose rows a block's are
/// compared with, and which pixels of the blocks a fraction of a pixel off changed ([`crate::moves_subpixel`]).
fn diff_rows<B: Pixels, H: Pixels>(
    base: &mut B,
    head: &mut H,
    options: DiffOptions,
    masked: &[Region],
    ((blocks, mut shifted, fractional), faint): (MovedRows<'_, B>, &crate::faint::Faint),
    mut out: impl FnMut(&[u8]) -> Result<(), Failed>,
) -> Result<DiffResult, Failed> {
    let width = base.width().max(head.width());
    let height = base.height().max(head.height());
    let size_changed = (base.width(), base.height()) != (head.width(), head.height());
    let tw = width.div_ceil(TILE);
    let mut tiles = vec![false; (tw * height.div_ceil(TILE)) as usize];
    // The changed tiles in the rows both images have, for the regions (the fingerprint takes them all).
    let shared_height = base.height().min(head.height());
    let mut shared = tiles.clone();
    // Whether the strip only one image has changed where no mask covers it, for its box.
    let mut strip_changed = false;
    let mut mask = vec![false; width as usize];
    let mut row = vec![0u8; width as usize * 4];
    let mut changed_pixels = 0u64;
    let mut anti_aliased_pixels = 0u64;
    let mut masked_pixels = 0u64;

    for y in 0..height {
        base.prepare(y)?;
        head.prepare(y)?;
        fill_mask(&mut mask, masked, y);
        // A row of a moved block is compared with the baseline row it came from
        let from = crate::moves::view_at(blocks, y, shifted.as_deref_mut())?;
        // A block a fraction of a pixel off is compared by its ink, not pixel for pixel
        let by_ink = fractional.filter(|_| crate::moves::block_at(blocks, y).is_some_and(|b| b.fraction.is_some()));
        for x in 0..width {
            let ((a, b), (mut is_changed, mut is_aa)) = match &from {
                Some(from) => compare(from, head, x, y, options),
                None => compare(base, head, x, y, options),
            };
            if let Some(changes) = by_ink {
                (is_changed, is_aa) = (changes.at(x, y), false);
            }
            // Under the threshold, but in a solid area that changed faintly
            if !is_changed
                && !is_aa
                && faint.at(x, y)
                && let (Some(pa), Some(pb)) = (a, b)
                && pa != pb
                && crate::faint::faint(pa, pb, options)
            {
                is_changed = true;
            }
            let shown = b.or(a).unwrap_or(Rgba([255, 255, 255, 255]));
            let px = if mask[x as usize] {
                if is_changed || is_aa {
                    masked_pixels += 1;
                }
                hatched(shown, x, y)
            } else if is_changed {
                let tile = ((y / TILE) * tw + x / TILE) as usize;
                tiles[tile] = true;
                shared[tile] |= y < shared_height;
                strip_changed |= y >= shared_height;
                changed_pixels += 1;
                Rgba([255, 0, 0, 255])
            } else if is_aa {
                anti_aliased_pixels += 1;
                Rgba([255, 200, 0, 255])
            } else {
                faded(shown)
            };
            row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&px.0);
        }
        out(&row)?;
    }

    let total = (width as u64 * height as u64).max(1);
    let (regions, fingerprint) = if changed_pixels == 0 {
        (Vec::new(), None)
    } else {
        let regions =
            resized_regions(&shared, ((base.width(), base.height()), (head.width(), head.height())), strip_changed);
        (regions, Some(tile_fingerprint(&tiles, width, height, blocks)))
    };

    Ok(DiffResult {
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
        masked_labels: Vec::new(),
        moved: blocks.to_vec(),
        faint: faint.areas.clone(),
    })
}

/// Which pixels of row `y` the `masked` areas cover, one flag a pixel.
pub(crate) fn fill_mask(mask: &mut [bool], masked: &[Region], y: u32) {
    mask.fill(false);
    let width = u32::try_from(mask.len()).unwrap_or(u32::MAX);
    for r in masked.iter().filter(|r| y >= r.y && y < r.y.saturating_add(r.height)) {
        mask[r.x.min(width) as usize..r.x.saturating_add(r.width).min(width) as usize].fill(true);
    }
}

/// The base's and head's pixel, where each image has one.
type Pair = (Option<Rgba<u8>>, Option<Rgba<u8>>);
/// Whether a pixel changed, and whether it only looks anti-aliased.
type Verdict = (bool, bool);

/// One pixel of each image, and whether it changed or only looks anti-aliased (outside one of the images: the canvas
/// grew or shrank there).
fn compare<B: Pixels, H: Pixels>(base: &B, head: &H, x: u32, y: u32, options: DiffOptions) -> (Pair, Verdict) {
    let (a, b) = (pixel(base, x, y), pixel(head, x, y));
    let verdict = match (a, b) {
        (Some(a), Some(b)) if a == b => (false, false),
        (Some(_), Some(_)) if options.threshold <= 0.0 && !options.ignore_anti_aliasing => (true, false),
        (Some(pa), Some(pb)) => {
            // At threshold 0 every differing pixel goes to the anti-aliasing test: exact colours, anti-aliasing skipped
            let max_delta = 35215.0 * options.threshold * options.threshold;
            if options.threshold > 0.0 && color_delta(pa, pb, false).abs() <= max_delta {
                (false, false)
            } else if options.ignore_anti_aliasing && (antialiased(base, x, y, head) || antialiased(head, x, y, base)) {
                (false, true)
            } else {
                (true, false)
            }
        }
        _ => (true, false),
    };
    ((a, b), verdict)
}

/// A masked pixel in the overlay: diagonal grey stripes over the faded image.
fn hatched(p: Rgba<u8>, x: u32, y: u32) -> Rgba<u8> {
    if (x + y) % 12 < 3 { Rgba([112, 120, 136, 255]) } else { faded(p) }
}

pub(crate) fn pixel(img: &impl Pixels, x: u32, y: u32) -> Option<Rgba<u8>> {
    (x < img.width() && y < img.height()).then(|| img.get(x, y))
}

fn faded(p: Rgba<u8>) -> Rgba<u8> {
    let [r, g, b, a] = p.0;
    let luma = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) * f64::from(a) / 255.0
        + 255.0 * (1.0 - f64::from(a) / 255.0);
    let v = (255.0 - (255.0 - luma) * 0.25) as u8;
    Rgba([v, v, v, 255])
}

fn neighbours(img: &impl Pixels, x: u32, y: u32) -> (u32, u32, u32, u32) {
    (x.saturating_sub(1), y.saturating_sub(1), (x + 1).min(img.width() - 1), (y + 1).min(img.height() - 1))
}

/// pixelmatch's anti-aliasing test: is (x, y) in `img` likely an anti-aliased edge pixel?
fn antialiased(img: &impl Pixels, x1: u32, y1: u32, other: &impl Pixels) -> bool {
    if x1 >= img.width() || y1 >= img.height() || x1 >= other.width() || y1 >= other.height() {
        return false;
    }
    let (x0, y0, x2, y2) = neighbours(img, x1, y1);
    let centre = img.get(x1, y1);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    let (mut min, mut max) = (0.0f64, 0.0f64);
    let (mut min_at, mut max_at) = ((0, 0), (0, 0));
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }
            let delta = color_delta(centre, img.get(x, y), true);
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

fn has_many_siblings(img: &impl Pixels, x1: u32, y1: u32) -> bool {
    if x1 >= img.width() || y1 >= img.height() {
        return false;
    }
    let (x0, y0, x2, y2) = neighbours(img, x1, y1);
    let centre = img.get(x1, y1);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }
            if img.get(x, y) == centre {
                zeroes += 1;
            }
            if zeroes > 2 {
                return true;
            }
        }
    }
    false
}

#[path = "diff_regions.rs"]
mod regions;
pub use regions::shown_regions;
use regions::{resized_regions, tile_fingerprint};
#[path = "diff_colour.rs"]
mod colour;
pub(crate) use colour::color_delta;
#[path = "diff_pixels.rs"]
mod pixels;
pub(crate) use pixels::Pixels;
use pixels::{Whole, Window};

#[cfg(test)]
#[path = "diff_tests.rs"]
pub(crate) mod tests;

/// Outside tests, images that fit are always decoded whole.
#[cfg(not(test))]
mod tests {
    pub(super) const fn streaming() -> bool {
        false
    }
}
