//! Tests of [`super`]: the diff, its regions and fingerprint, against the reference it must match.

use super::*;

/// The diff as it was before it read images a row at a time (VISUALCI-PROD-SERVER-6), kept as the oracle the
/// streaming diff must match exactly.
#[path = "diff_reference.rs"]
pub(crate) mod reference;

thread_local! {
    static STREAMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread's diffs read their files a row at a time even when they'd fit in memory ([`stream_only`]).
pub(super) fn streaming() -> bool {
    STREAMING.get()
}

/// `f`, with its diffs read a row at a time whatever their size: the path images too large for memory take.
pub(crate) fn stream_only<T>(f: impl FnOnce() -> T) -> T {
    STREAMING.set(true);
    let out = f();
    STREAMING.set(false);
    out
}

fn white(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
}

/// A page-like image: flat blocks with soft (anti-aliased) edges, some see-through pixels, and noise.
fn sample(w: u32, h: u32, seed: u64) -> RgbaImage {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut img = white(w, h);
    for _ in 0..(w * h / 40).max(3) {
        let (x0, y0) = ((rand() % u64::from(w)) as u32, (rand() % u64::from(h)) as u32);
        let (bw, bh) = (1 + (rand() % 9) as u32, 1 + (rand() % 5) as u32);
        let v = (rand() % 256) as u8;
        let colour = match rand() % 4 {
            0 => Rgba([v, v, v, 255]),
            1 => Rgba([v, 255 - v, 90, 255]),
            2 => Rgba([v, v, v, (rand() % 256) as u8]),
            _ => Rgba([0, 0, 0, 255]),
        };
        for y in y0..(y0 + bh).min(h) {
            for x in x0..(x0 + bw).min(w) {
                let edge = x == x0 || y == y0 || x + 1 == x0 + bw || y + 1 == y0 + bh;
                let c = if edge {
                    let [r, g, b, a] = colour.0;
                    Rgba([r / 2 + 127, g / 2 + 127, b / 2 + 127, a])
                } else {
                    colour
                };
                img.put_pixel(x, y, c);
            }
        }
    }
    img
}

/// `base` changed: some pixels shifted by one (as anti-aliasing moves), some faintly, some blocks replaced, at the
/// canvas size given.
fn changed(base: &RgbaImage, w: u32, h: u32, seed: u64) -> RgbaImage {
    let other = sample(w, h, seed + 1000);
    let mut head = white(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = if x < base.width() && y < base.height() { *base.get_pixel(x, y) } else { *other.get_pixel(x, y) };
            let pick = (x * 7 + y * 13 + seed as u32) % 97;
            let p = match pick {
                0..=2 if x + 1 < base.width() && y < base.height() => *base.get_pixel(x + 1, y),
                3 => Rgba([p.0[0].saturating_sub(4), p.0[1], p.0[2], p.0[3]]),
                4 => *other.get_pixel(x, y),
                _ => p,
            };
            head.put_pixel(x, y, p);
        }
    }
    head
}

fn png_of(img: &RgbaImage, rgb: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if rgb {
        image::DynamicImage::ImageRgba8(img.clone())
            .to_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
    } else {
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    }
    out
}

#[test]
fn the_row_by_row_diff_matches_the_whole_image_diff_exactly() {
    use crate::config::{Edges, ImageMask, Rect};
    let sizes = [((40, 30), (40, 30)), ((37, 52), (37, 49)), ((64, 64), (70, 60)), ((1, 9), (1, 9)), ((9, 1), (9, 2))];
    let options = [
        DiffOptions::EXACT,
        DiffOptions::BROWSER,
        DiffOptions { threshold: 0.05, ignore_anti_aliasing: false },
        DiffOptions { threshold: 0.3, ignore_anti_aliasing: true },
        DiffOptions { threshold: 0.0, ignore_anti_aliasing: true },
        DiffOptions::SCREENSHOT,
    ];
    let masks = [
        ImageMask::default(),
        ImageMask { rects: vec![Rect { x: 5, y: 3, width: 20, height: 8 }], ..Default::default() },
        ImageMask {
            edges: vec![Edges { top: Some(4), bottom: None, left: None, right: Some(6) }],
            rects: vec![Rect { x: 50, y: 50, width: 100, height: 100 }],
            text: vec![crate::pdf_text::TextMask { x: 10, y: 20, width: 30, height: 12, pattern: "\\d+".into() }],
        },
    ];
    let (mut cases, mut seen_aa, mut seen_masked, mut seen_changed) = (0, false, false, false);
    for (seed, &((bw, bh), (hw, hh))) in sizes.iter().enumerate() {
        let base = sample(bw, bh, seed as u64);
        let head = changed(&base, hw, hh, seed as u64);
        for rgb in [false, true] {
            let (base_png, head_png) = (png_of(&base, rgb), png_of(&head, rgb));
            let decode = |b: &[u8]| crate::image_hash::decode(b).unwrap().to_rgba8();
            let (base_px, head_px) = (decode(&base_png), decode(&head_png));
            for o in options {
                for mask in &masks {
                    let masked = mask.resolve(bw.max(hw), bh.max(hh));
                    let (want, want_overlay) = reference::diff_masked(&base_px, &head_px, o, &masked);
                    let want_json = serde_json::to_string(&want).unwrap();
                    seen_aa |= want.anti_aliased_pixels > 0;
                    seen_masked |= want.masked_pixels > 0;
                    seen_changed |= want.changed_pixels > 0;

                    let (got, overlay) = diff_masked(&base_px, &head_px, o, &masked);
                    assert_eq!(serde_json::to_string(&got).unwrap(), want_json);
                    assert_eq!(overlay.as_raw(), want_overlay.as_raw());

                    let (whole, whole_png) = diff_files(&base_png, &head_png, o, mask).unwrap();
                    let (mut got, png) = stream_only(|| diff_files(&base_png, &head_png, o, mask)).unwrap();
                    assert_eq!(serde_json::to_string(&whole).unwrap(), serde_json::to_string(&got).unwrap());
                    assert_eq!(whole_png, png, "decoded whole or a row at a time, the same overlay");
                    let labels = std::mem::take(&mut got.masked_labels);
                    let want_labels: Vec<String> =
                        mask.resolve_labelled(bw.max(hw), bh.max(hh)).into_iter().map(|(_, l)| l).collect();
                    let labelled = want_labels.iter().any(|l| !l.is_empty());
                    assert_eq!(labels, if labelled { want_labels } else { Vec::new() });
                    assert_eq!(serde_json::to_string(&got).unwrap(), want_json, "{bw}x{bh} {o:?} {mask:?}");
                    assert_eq!(png.is_some(), !want.is_identical());
                    if let Some(png) = png {
                        // The same bytes the image crate's encoder wrote for the whole overlay before.
                        let mut want_png = Vec::new();
                        want_overlay
                            .write_to(&mut std::io::Cursor::new(&mut want_png), image::ImageFormat::Png)
                            .unwrap();
                        assert!(png == want_png, "{bw}x{bh} {o:?} {mask:?}: the overlay's bytes differ");
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 5 * 2 * 6 * 3);
    assert!(seen_aa && seen_masked && seen_changed, "the cases cover anti-aliasing, masks and changes");
}

#[test]
fn identical_files_have_no_overlay_and_a_bad_file_is_the_decoders_error() {
    let img = sample(30, 20, 7);
    let png = png_of(&img, false);
    let (r, overlay) = diff_files(&png, &png, DiffOptions::EXACT, &Default::default()).unwrap();
    assert!(r.is_identical() && overlay.is_none());

    // A truncated PNG (in its pixels, or just its end): its header streams, the rest doesn't. The error is the image
    // crate's, as before.
    for n in [30, 12] {
        let cut = &png[..png.len() - n];
        let want = crate::image_hash::decode(cut).map(|_| ()).unwrap_err().to_string();
        let got = diff_files(&png, cut, DiffOptions::EXACT, &Default::default()).map(|_| ()).unwrap_err().to_string();
        assert_eq!(got, want);
    }
    assert!(diff_files(b"not an image", &png, DiffOptions::EXACT, &Default::default()).is_err());
}

/// `img` as an interlaced (Adam7) RGBA PNG, which no encoder at hand writes.
fn interlaced_png_of(img: &RgbaImage) -> Vec<u8> {
    const PASSES: [(u32, u32, u32, u32); 7] =
        [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];
    let mut raw = Vec::new();
    for (x0, y0, dx, dy) in PASSES {
        if x0 >= img.width() || y0 >= img.height() {
            continue;
        }
        for y in (y0..img.height()).step_by(dy as usize) {
            raw.push(0);
            for x in (x0..img.width()).step_by(dx as usize) {
                raw.extend_from_slice(&img.get_pixel(x, y).0);
            }
        }
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32fast::hash(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&img.width().to_be_bytes());
    header.extend_from_slice(&img.height().to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 1]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &fdeflate::compress_to_vec(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// An interlaced PNG doesn't stream: it's decoded whole, and compares exactly as its plain twin.
#[test]
fn an_interlaced_png_compares_as_its_plain_twin() {
    let (base, head) = (sample(37, 29, 3), sample(37, 29, 4));
    let interlaced = interlaced_png_of(&base);
    assert!(!Rows::streams(&interlaced));
    assert_eq!(crate::image_hash::decode(&interlaced).unwrap().to_rgba8(), base, "the test's file is right");
    let want = diff_files(&png_of(&base, false), &png_of(&head, false), DiffOptions::EXACT, &Default::default());
    let got = diff_files(&interlaced, &png_of(&head, false), DiffOptions::EXACT, &Default::default());
    let (want, got) = (want.unwrap(), got.unwrap());
    assert!(!want.0.is_identical());
    assert_eq!(serde_json::to_string(&got.0).unwrap(), serde_json::to_string(&want.0).unwrap());
    assert_eq!(got.1, want.1);
    assert_eq!(crate::image_hash::info(&interlaced).unwrap(), crate::image_hash::info(&png_of(&base, false)).unwrap());
}

#[test]
fn identical_images() {
    let (r, _) = diff(&white(40, 40), &white(40, 40), DiffOptions::EXACT);
    assert!(r.is_identical());
    assert!(r.fingerprint.is_none());
}

#[test]
fn exact_mode_catches_one_faint_pixel() {
    let base = white(1200, 1600);
    let mut head = base.clone();
    head.put_pixel(500, 700, Rgba([250, 250, 250, 255]));
    let (r, overlay) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!(r.changed_pixels, 1);
    assert!(r.exceeds(0.0));
    assert!(!r.exceeds(0.000001));
    assert_eq!(r.regions, vec![Region { x: 496, y: 688, width: 16, height: 16 }]);
    assert_eq!(*overlay.get_pixel(500, 700), Rgba([255, 0, 0, 255]));
}

#[test]
fn changes_inside_the_mask_are_left_out() {
    let base = RgbaImage::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
    let mut head = base.clone();
    // A change at the bottom only: inside a 16 px bottom band.
    head.put_pixel(10, 60, Rgba([0, 0, 0, 255]));
    head.put_pixel(40, 50, Rgba([0, 0, 0, 255]));
    let band = [Region { x: 0, y: 48, width: 64, height: 16 }];
    let (r, overlay) = diff_masked(&base, &head, DiffOptions::EXACT, &band);
    assert!(r.is_identical(), "{r:?}");
    assert_eq!((r.changed_pixels, r.masked_pixels, r.fingerprint.clone()), (0, 2, None));
    assert!(r.regions.is_empty());
    assert_eq!(r.masked, band);
    assert_eq!(*overlay.get_pixel(0, 48), Rgba([112, 120, 136, 255]), "masked pixels are hatched");

    // Another change outside it: only that one is a region, and the fingerprint is the same as the change alone.
    head.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
    let (r, _) = diff_masked(&base, &head, DiffOptions::EXACT, &band);
    assert_eq!((r.changed_pixels, r.masked_pixels), (1, 2));
    assert_eq!(r.regions, vec![Region { x: 0, y: 0, width: 16, height: 16 }]);
    let mut alone = base.clone();
    alone.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
    let (a, _) = diff(&base, &alone, DiffOptions::EXACT);
    assert_eq!(r.fingerprint, a.fingerprint);

    // Without the mask, all three count.
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!((r.changed_pixels, r.masked_pixels, r.regions.len()), (3, 0, 3));
}

#[test]
fn perceptual_mode_ignores_faint_changes() {
    let base = white(100, 100);
    let mut head = base.clone();
    head.put_pixel(50, 50, Rgba([250, 250, 250, 255]));
    let (r, _) = diff(&base, &head, DiffOptions::BROWSER);
    assert_eq!(r.changed_pixels, 0);
}

#[test]
fn size_change() {
    let (r, _) = diff(&white(10, 10), &white(10, 12), DiffOptions::EXACT);
    assert!(r.size_changed);
    assert_eq!(r.changed_pixels, 20);
    assert_eq!((r.width, r.height), (10, 12));
}

/// A page with one small real change (an 8 x 8 mark at 400, 352), its head drawn at another size.
fn resized_with_a_mark(base: (u32, u32), head: (u32, u32)) -> DiffResult {
    let mut h = white(head.0, head.1);
    for x in 400..408 {
        for y in 352..360 {
            h.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    diff(&white(base.0, base.1), &h, DiffOptions::EXACT).0
}

#[test]
fn a_page_that_changed_width_has_no_boxes() {
    // gotenberg build 6's CSV page: Letter (1190 x 1540 at 140 dpi) against A4 (1157 x 1637). Its right and bottom
    // strips joined into one box over the whole page, and the boxes inside it marked a page laid out again.
    let r = resized_with_a_mark((1190, 1540), (1157, 1637));
    assert!(r.size_changed);
    assert_eq!(r.regions, vec![]);
    // The strips still count as changed pixels (they're red in the overlay): 33 x 1540 on the right, 1190 x 97
    // below, and the mark.
    assert_eq!(r.changed_pixels, 33 * 1540 + 1190 * 97 + 64);
}

#[test]
fn a_page_that_only_grew_taller_boxes_the_change_and_the_strip_apart() {
    // A screenshot that grew 200 px taller with one real change: the change's box, and one box over the new strip,
    // and they don't touch.
    let strip = Region { x: 0, y: 1000, width: 800, height: 200 };
    let mark = Region { x: 400, y: 352, width: 16, height: 16 };
    let r = resized_with_a_mark((800, 1000), (800, 1200));
    assert!(r.size_changed);
    assert_eq!(r.regions, vec![strip, mark]);
    assert!(mark.y + mark.height < strip.y);
    assert_eq!(r.changed_pixels, 800 * 200 + 64, "the strip counts, and shows red in the overlay");
    // Shorter instead of taller, the same.
    let r = resized_with_a_mark((800, 1200), (800, 1000));
    assert_eq!(r.regions, vec![strip, mark]);
    // A change in the last shared rows (1000 isn't a whole number of tiles): its box stops where the strip starts,
    // and isn't merged with it.
    let mut h = white(800, 1004);
    for x in 100..110 {
        h.put_pixel(x, 998, Rgba([0, 0, 0, 255]));
    }
    let (r, _) = diff(&white(800, 1000), &h, DiffOptions::EXACT);
    assert_eq!(
        r.regions,
        vec![Region { x: 0, y: 1000, width: 800, height: 4 }, Region { x: 96, y: 992, width: 16, height: 8 }]
    );
    // Grown only, nothing else changed (a footer added at the bottom): the strip's box alone.
    let (r, _) = diff(&white(800, 1000), &white(800, 1200), DiffOptions::EXACT);
    assert_eq!(r.regions, vec![strip]);
}

#[test]
fn a_masked_strip_has_no_box() {
    // A rule masks the bottom band where the screenshot grew: the change above it is boxed, the hatched strip isn't.
    let mut h = white(800, 1200);
    for x in 400..408 {
        for y in 352..360 {
            h.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    let band = [Region { x: 0, y: 1000, width: 800, height: 200 }];
    let (r, _) = diff_masked(&white(800, 1000), &h, DiffOptions::EXACT, &band);
    assert_eq!(r.regions, vec![Region { x: 400, y: 352, width: 16, height: 16 }]);
    assert_eq!(r.masked_pixels, 800 * 200);
    // Half the strip masked: the box still covers the whole strip.
    let half = [Region { x: 0, y: 1000, width: 400, height: 200 }];
    let (r, _) = diff_masked(&white(800, 1000), &h, DiffOptions::EXACT, &half);
    assert_eq!(r.regions[0], Region { x: 0, y: 1000, width: 800, height: 200 });
}

#[test]
fn stored_regions_are_shown_by_the_rule_whatever_made_them() {
    let r = |x, y, width, height| Region { x, y, width, height };
    // visualcihq/gotenberg build 6's CSV page, Letter (1190 x 1540) to A4 (1157 x 1637), as vci-diff-1 stored it: a
    // box over the whole page and five inside it. Its width changed: none.
    let gotenberg = [
        r(0, 0, 1190, 1637),
        r(560, 1408, 64, 32),
        r(624, 352, 64, 16),
        r(144, 352, 48, 16),
        r(224, 352, 32, 16),
        r(336, 352, 16, 16),
    ];
    assert_eq!(shown_regions(&gotenberg, (1190, 1540), (1157, 1637)), vec![]);
    // visualcihq/latexjs build 3, 4 px taller, as vci-diff-1 stored it: the strip merged with the change above it.
    let latexjs = [r(0, 320, 2000, 52), r(496, 224, 176, 32), r(480, 272, 160, 32)];
    let shown = shown_regions(&latexjs, (2000, 368), (2000, 372));
    assert_eq!(shown, vec![r(0, 368, 2000, 4), r(0, 320, 2000, 48), r(496, 224, 176, 32), r(480, 272, 160, 32)]);
    // What this version makes comes out as it went in.
    assert_eq!(shown_regions(&shown, (2000, 368), (2000, 372)), shown);
    let (fresh, _) = diff(&white(800, 1000), &white(800, 1200), DiffOptions::EXACT);
    assert_eq!(shown_regions(&fresh.regions, (800, 1000), (800, 1200)), fresh.regions);
    // A masked strip had no region: still none. The same size: as they are.
    assert_eq!(shown_regions(&latexjs[1..], (2000, 368), (2000, 372)), latexjs[1..].to_vec());
    assert_eq!(shown_regions(&latexjs, (2000, 372), (2000, 372)), latexjs.to_vec());
}

#[test]
fn same_change_same_fingerprint() {
    let base = white(64, 64);
    let mut a = base.clone();
    a.put_pixel(10, 10, Rgba([0, 0, 0, 255]));
    let mut b = base.clone();
    b.put_pixel(12, 11, Rgba([0, 0, 0, 255]));
    let (ra, _) = diff(&base, &a, DiffOptions::EXACT);
    let (rb, _) = diff(&base, &b, DiffOptions::EXACT);
    assert_eq!(ra.fingerprint, rb.fingerprint);
}

#[test]
fn a_pair_too_far_apart_in_shape_is_refused_with_why() {
    // Each within the limits, but a 65,535 x 1 baseline against a 1 x 65,535 head is a 4.3 billion pixel canvas.
    let (wide, tall) = (png_of(&white(65_535, 1), false), png_of(&white(1, 65_535), false));
    let e = diff_files(&wide, &tall, DiffOptions::EXACT, &Default::default()).unwrap_err().to_string();
    assert!(e.contains("65535x65535 canvas, past the 1200 million pixels"), "{e}");
}

#[test]
fn a_very_wide_pair_is_compared_and_its_change_found() {
    // A one-line music score (alphaTab), 24,000 x 500: a bar near its far end changed.
    let base = white(24_000, 500);
    let mut head = base.clone();
    for x in 23_000..23_040 {
        for y in 200..260 {
            head.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    let (result, overlay) =
        diff_files(&png_of(&base, false), &png_of(&head, false), DiffOptions::EXACT, &Default::default()).unwrap();
    assert_eq!((result.width, result.height, result.changed_pixels), (24_000, 500, 40 * 60));
    let r = &result.regions[0];
    assert!(r.x <= 23_000 && r.x + r.width >= 23_040 && r.y <= 200 && r.y + r.height >= 260, "{r:?}");
    let overlay = image::load_from_memory(&overlay.unwrap()).unwrap();
    assert_eq!((overlay.width(), overlay.height()), (24_000, 500));
}

#[test]
fn anti_aliasing_is_skipped_at_threshold_zero_with_colours_otherwise_exact() {
    // A dark bar on white whose left edge pixel is a grey between them in one image: an anti-aliased edge
    let mut base = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 255]));
    for y in 0..20 {
        for x in 8..14 {
            base.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    let mut head = base.clone();
    head.put_pixel(8, 10, Rgba([128, 128, 128, 255]));
    let exact_aa = DiffOptions { threshold: 0.0, ignore_anti_aliasing: true };
    let (r, _) = diff(&base, &head, exact_aa);
    assert_eq!((r.changed_pixels, r.anti_aliased_pixels), (0, 1), "the grey edge pixel is anti-aliasing");
    let (r, _) = diff(&base, &head, DiffOptions::EXACT);
    assert_eq!((r.changed_pixels, r.anti_aliased_pixels), (1, 0), "exact without the check counts it");
    // A colour change inside the flat white is never anti-aliasing, however small
    let mut tinted = base.clone();
    tinted.put_pixel(2, 2, Rgba([254, 255, 255, 255]));
    let (r, _) = diff(&base, &tinted, exact_aa);
    assert_eq!(r.changed_pixels, 1);
}
