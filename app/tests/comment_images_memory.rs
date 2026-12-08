//! A pull request comment's images for a tall page take memory that doesn't grow with the page (the production worker
//! OOM-killed at 512 MiB on 7 Dec 2026 while a `forge.pr_comment` job made them: the overlay decoded whole, and the
//! whole page scaled down through a floating-point copy before it was cut to the comment's window).
//!
//! Its own test binary: the allocator below counts every allocation in the process. Its tests run one at a time
//! (`--test-threads=1` isn't needed: a mutex below keeps them apart).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{Rgb, RgbImage, Rgba, RgbaImage};
use visualci_core::diff::Region;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, new_size) };
        if !q.is_null() {
            if new_size >= layout.size() {
                let live = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size - layout.size();
                PEAK.fetch_max(live, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1024 * 1024;

/// The tests one at a time: the allocator counts every thread's allocations.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn png(img: impl Into<image::DynamicImage>) -> Vec<u8> {
    encoded(img, image::ImageFormat::Png)
}

fn encoded(img: impl Into<image::DynamicImage>, format: image::ImageFormat) -> Vec<u8> {
    let mut out = Vec::new();
    img.into().write_to(&mut std::io::Cursor::new(&mut out), format).unwrap();
    out
}

/// A page with blocks of colour in it, and the same with a band of it changed.
fn page(width: u32, height: u32, changed: Option<(u32, u32)>) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let on = (x / 40 + y / 30) % 3 == 0;
        let hit = changed.is_some_and(|(a, b)| (a..b).contains(&y));
        match (on, hit) {
            (true, false) => Rgb([40, 90, 200]),
            (true, true) => Rgb([200, 40, 90]),
            _ => Rgb([255, 255, 255]),
        }
    })
}

/// A diff overlay as the comparison writes one: the page faded, with the changed band in red.
fn overlay(width: u32, height: u32, band: (u32, u32)) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        if (band.0..band.1).contains(&y) && (x / 40 + y / 30) % 3 == 0 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([235, 235, 235, 255])
        }
    })
}

/// The peak memory of one page's comment images, with the content below `band` moved (a tall red region to the bottom)
/// or one small change, and whether it had any.
fn peak(width: u32, height: u32, moved: bool) -> (usize, bool) {
    peak_as(width, height, moved, image::ImageFormat::Png)
}

/// [`peak`], with the before and after images in `format` (a JPEG doesn't stream: it's decoded whole).
fn peak_as(width: u32, height: u32, moved: bool, format: image::ImageFormat) -> (usize, bool) {
    let (peak, made) = render_as(width, height, moved, format);
    (peak, made.is_some())
}

/// [`peak_as`], with the images.
fn render_as(
    width: u32,
    height: u32,
    moved: bool,
    format: image::ImageFormat,
) -> (usize, Option<app::forge::comment_images::Images>) {
    let band = if moved { (height / 3, height) } else { (height / 2, height / 2 + 60) };
    let base = encoded(page(width, height, None), format);
    let head = encoded(page(width, height, Some(band)), format);
    let over = png(overlay(width, height, band));
    let regions = [Region { x: 0, y: band.0, width, height: band.1 - band.0 }];
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let made = app::forge::comment_images::render(&over, Some(&base), Some(&head), &regions);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    if let Some(made) = &made {
        assert_eq!(made.moved, moved);
        // A page taller than the comment's window says which of its rows the image shows
        let shown = u64::from(height) * 640 / u64::from(width) > 960;
        let rows = made.rows.unwrap_or([0, height, height]);
        assert_eq!(made.rows.is_some(), shown, "{width} x {height}: {:?}", made.rows);
        assert!(rows[0] < rows[1] && rows[1] <= height && rows[2] == height, "{rows:?}");
        if shown {
            // About 960 rows of the scaled page, around the change
            let scaled = u64::from(rows[1] - rows[0]) * 640 / u64::from(width);
            assert!((955..=965).contains(&scaled), "{width} x {height}: {rows:?}");
            assert!(rows[0] <= band.0 + 200 && band.0 < rows[1], "{width} x {height}: {rows:?} around {band:?}");
        }
    }
    (peak, made)
}

#[test]
fn a_tall_pages_comment_images_take_its_overlay_and_a_little_more() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for (h, moved) in [(2_000, false), (8_256, false), (8_256, true), (20_000, false), (20_000, true)] {
        let (p, made) = peak(1_440, h, moved);
        let overlay = 1_440 * h as usize * 4;
        eprintln!("1440 x {h} (moved {moved}): peak {} MiB, its overlay {} MiB", p / MIB, overlay / MIB);
        assert!(made);
        // Before: the whole page scaled through a floating-point copy, about 16 bytes a pixel of the scaled page on
        // top of the overlay (another 160 MB at 1440 x 20,000)
        assert!(p < overlay + 48 * MIB, "1440 x {h}: peak {} MiB", p / MIB);
    }
    // Past MAX_PIXELS (30 million) the overlay is read only in the window the comment shows, a row at a time: the
    // images are made, in a small part of the page's memory (sc-10986). Before: none at all. The 1190-wide pages are
    // visualcihq/quarkdown#1's, 236-264 MB each decoded.
    for (w, h, moved) in [(1_440, 25_000, false), (1_190, 52_000, false), (1_190, 52_000, true)] {
        let (p, made) = render_as(w, h, moved, image::ImageFormat::Png);
        let decoded = w as usize * h as usize * 4;
        eprintln!("{w} x {h} (moved {moved}): peak {} MiB, decoded whole {} MiB", p / MIB, decoded / MIB);
        let made = made.unwrap_or_else(|| panic!("{w} x {h}: images made"));
        // The close-up reads the before and after in the page's rows, not the window's: they differ only at the change
        let (before, after) = made.closeup.expect("a close-up");
        assert_ne!(before.0, after.0, "{w} x {h}: the close-up shows the change");
        assert!(p < 40 * MIB, "{w} x {h}: peak {} MiB", p / MIB);
    }
    // An overlay that isn't 8-bit RGBA (the head image standing in) counts its own bytes and its RGBA copy's: 16-bit
    // grey at 1440 x 14,000 is 20 million pixels, but 6 bytes each
    let grey = png(image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::new(1_440, 14_000));
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let made = app::forge::comment_images::render(&grey, None, None, &[]);
    let p = PEAK.load(Ordering::SeqCst) - before;
    assert!(made.is_none());
    assert!(p < 8 * MIB, "peak {} MiB", p / MIB);
}

#[test]
fn a_tall_pages_jpeg_before_and_after_are_decoded_one_at_a_time_or_not_at_all() {
    let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A JPEG decodes whole: RGB, then its RGBA copy, 7 bytes a pixel
    for (h, moved) in [(8_256, false), (8_256, true), (20_000, false), (20_000, true)] {
        let (p, made) = peak_as(1_440, h, moved, image::ImageFormat::Jpeg);
        let overlay = 1_440 * h as usize * 4;
        let whole = 1_440 * h as usize * 7;
        eprintln!("1440 x {h} JPEG (moved {moved}): peak {} MiB, overlay {} MiB", p / MIB, overlay / MIB);
        assert!(made);
        if h == 20_000 {
            // Past the budget (120 MB) neither is decoded: the overlay and a little more, as with PNGs
            assert!(p < overlay + 48 * MIB, "1440 x {h}: peak {} MiB", p / MIB);
        } else if moved {
            // The head beside the overlay for the moved band; the close-up's after it, one image at a time. Before:
            // the close-up held both decoded at once (2 x whole, 158 MiB here)
            assert!(p < overlay + whole + 16 * MIB, "1440 x {h}: peak {} MiB", p / MIB);
        } else {
            // Before: the base held while the head decoded whole (about 125 MiB here)
            assert!(p < whole + 16 * MIB, "1440 x {h}: peak {} MiB", p / MIB);
        }
    }
}
