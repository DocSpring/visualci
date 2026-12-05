//! An MCP answer's image of a tall screenshot takes a bounded amount of memory, not a web pod's worth (sc-10076: one
//! get_snapshot scaling a 1440 x 20000 screenshot through a floating-point copy peaked near 600 MB).
//!
//! Its own test binary: the allocator below counts every allocation in the process, and these are its only tests,
//! run one at a time ([`ONE_AT_A_TIME`]).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{Rgb, RgbImage};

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

/// The allocator counts the whole process, so the tests measure one at a time, whatever threads `cargo test` uses.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A full-page screenshot: white, with lines of grey "words".
fn page(width: u32, height: u32) -> Vec<u8> {
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    for y in (40..height - 40).step_by(28) {
        for x in (80..width - 80).filter(|x| (x / 37 + y / 28) % 5 != 0) {
            for dy in 0..14 {
                img.put_pixel(x, y + dy, Rgb([60, 60, 70]));
            }
        }
    }
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// Peak memory of `prepare` beyond what was live before it, and the output's dimensions.
fn measure(bytes: &[u8], max_width: u32) -> (usize, (u32, u32), &'static str) {
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let prepared = app::mcp::images::prepare(bytes, None, max_width);
    let (out, media_type) = (prepared.bytes, prepared.media_type);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    let img = image::load_from_memory(&out).unwrap();
    (peak, (img.width(), img.height()), media_type)
}

#[test]
fn scaling_tall_screenshots_stays_bounded() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // 1440 x 20000 at the default width: about 86 MB decoded, 60 MB out. Through resize_exact it was ~550 MB.
    let tall = page(1440, 20_000);
    let (peak, size, _) = measure(&tall, 1200);
    eprintln!("1440x20000 -> {size:?}: peak {} MiB", peak / MIB);
    assert_eq!(size, (1200, 16_666));
    assert!(peak < 200 * MIB, "peak {} MiB", peak / MIB);
    drop(tall);

    // 1440 x 50000: scaled further, to at most 24 million pixels, and still bounded.
    let taller = page(1440, 50_000);
    let (peak, (w, h), _) = measure(&taller, 4000);
    eprintln!("1440x50000 -> {w}x{h}: peak {} MiB", peak / MIB);
    assert!(u64::from(w) * u64::from(h) <= app::mcp::images::MAX_OUTPUT_PIXELS, "{w}x{h}");
    assert!(w < 1440 && h > 40_000 * w / 1440, "proportions kept: {w}x{h}");
    assert!(peak < 360 * MIB, "peak {} MiB", peak / MIB);
}

#[test]
fn a_contact_sheet_of_tall_screenshots_holds_one_decode_at_a_time() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // 24 thumbnails of 1440 x 12000 screenshots, made one at a time as contact_sheet does: the peak is one decode
    // (about 52 MB) and the small thumbnails, not 24 files and decodes.
    let file = page(1440, 12_000);
    let cell_w = app::mcp::images::cell_width(4, 1200);
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let thumbs: Vec<_> = (0..24).map(|_| app::mcp::images::thumbnail(&file.clone(), cell_w)).collect();
    let (sheet, _) = app::mcp::images::contact_sheet(&thumbs, 4, 1200);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("contact sheet of 24 x 1440x12000: peak {} MiB", peak / MIB);
    assert!(!sheet.is_empty());
    assert!(peak < 120 * MIB, "peak {} MiB", peak / MIB);
}
