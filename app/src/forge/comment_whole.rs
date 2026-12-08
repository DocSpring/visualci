//! A pull request comment's image for a page that changed almost everywhere (sc-11293): the before and after side by
//! side, each whole. Boxed on the diff overlay, such a change read as a blob of red in a box (a blue square that
//! became a red circle showed as "an orange blob with notches inside a magenta box"), and a close-up of part of it
//! showed nothing more.

use image::{DynamicImage, Rgba, RgbaImage, imageops::FilterType};
use visualci_core::diff::Region;

use super::comment_images::{
    BOXED_MAX_HEIGHT, BOXED_WIDTH, CLOSEUP_MIN, CLUSTER_GAP, Encoded, MAX_WHOLE_BYTES, clusters, moved, whole_decode,
};

/// A group of changes over this share of the page is a change to the whole image.
const WHOLE_SHARE: f64 = 0.5;
/// The space between the before and the after, in the image's own pixels.
const GAP: u32 = 16;
/// Each half's 1 px border: mid grey at half opacity, so two white-backed screenshots stay apart on GitHub's light
/// and dark themes alike.
const BORDER: [u8; 3] = [128, 128, 128];
/// A small image (a component's screenshot) is enlarged at most this much.
const MAX_ZOOM: f64 = 4.0;

/// The before and after side by side, when the page's width changed or its largest group of changes covers over
/// [`WHOLE_SHARE`] of it and isn't content that moved ([`moved`]): together [`BOXED_WIDTH`] wide at most, each at most [`BOXED_MAX_HEIGHT`]
/// tall, never enlarged more than [`MAX_ZOOM`]. `None` for any other change, and when either image is missing, won't
/// decode within the budget, or is too tall to be more than a sliver at that size: the boxed page shows those.
#[must_use]
pub fn render(base: Option<&[u8]>, head: Option<&[u8]>, regions: &[Region]) -> Option<Encoded> {
    let (base, head) = (base?, head?);
    let ((bw, bh), b_bytes) = whole_decode(base)?;
    let ((hw, hh), h_bytes) = whole_decode(head)?;
    let (w, h) = (bw.max(hw), bh.max(hh));
    // A page whose width changed was laid out again (Letter to A4): it's whole, and its diff has no regions.
    if bw == hw {
        let group = clusters(regions, CLUSTER_GAP).into_iter().next()?;
        let area = u64::from(group.width) * u64::from(group.height);
        if moved(&group, w, h) || (area as f64) <= WHOLE_SHARE * (u64::from(w) * u64::from(h)) as f64 {
            return None;
        }
    }
    if b_bytes > MAX_WHOLE_BYTES || h_bytes > MAX_WHOLE_BYTES {
        return None;
    }
    // Both at the same scale, so a page that grew shows as bigger; the scale fits the canvas (the larger of the two)
    let scale = (f64::from((BOXED_WIDTH - GAP) / 2) / f64::from(w.max(1)))
        .min(f64::from(BOXED_MAX_HEIGHT) / f64::from(h.max(1)))
        .min(MAX_ZOOM);
    let size = |v: u32| (f64::from(v) * scale).round().max(1.0) as u32;
    if size(w) < CLOSEUP_MIN.0 {
        return None;
    }
    let filter = if scale > 1.0 { FilterType::Nearest } else { FilterType::Triangle };
    // One at a time, each scaled before the other is decoded
    let shrink = |bytes: &[u8], (iw, ih): (u32, u32)| -> Option<RgbaImage> {
        let img = visualci_core::image_hash::decode(bytes).ok()?;
        Some(img.resize_exact(size(iw), size(ih), filter).to_rgba8())
    };
    let before = shrink(base, (bw, bh))?;
    let after = shrink(head, (hw, hh))?;
    let mut out = RgbaImage::from_pixel(size(w) * 2 + GAP, size(h), Rgba([0, 0, 0, 0]));
    image::imageops::overlay(&mut out, &before, 0, 0);
    image::imageops::overlay(&mut out, &after, i64::from(size(w) + GAP), 0);
    frame(&mut out, 0, before.dimensions());
    frame(&mut out, size(w) + GAP, after.dimensions());
    Some(crate::mcp::images::encode(&DynamicImage::ImageRgba8(out)))
}

/// A 1 px [`BORDER`] at half opacity around the image at `x` (from the top), blended over its edge pixels.
fn frame(out: &mut RgbaImage, x: u32, (w, h): (u32, u32)) {
    // The border drawn over the pixel ("source over"), so a transparent one becomes the border at half opacity
    let blend = |p: &mut Rgba<u8>| {
        let a = f32::from(p.0[3]) / 255.0;
        let out = 0.5 + a * 0.5;
        for (c, b) in p.0.iter_mut().take(3).zip(BORDER) {
            *c = ((f32::from(b) * 0.5 + f32::from(*c) * a * 0.5) / out).round() as u8;
        }
        p.0[3] = (out * 255.0).round() as u8;
    };
    for i in 0..w {
        blend(out.get_pixel_mut(x + i, 0));
        if h > 1 {
            blend(out.get_pixel_mut(x + i, h - 1));
        }
    }
    for j in 1..h.saturating_sub(1) {
        blend(out.get_pixel_mut(x, j));
        if w > 1 {
            blend(out.get_pixel_mut(x + w - 1, j));
        }
    }
}

#[cfg(test)]
#[path = "comment_whole_tests.rs"]
mod tests;
