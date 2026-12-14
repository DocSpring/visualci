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
fn cropping_a_30000_pixel_screenshot_never_decodes_it_whole() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Build 6490's staff emails page at 2x: 2880 x 30366, 87 million pixels, 262 MB decoded as RGB. get_snapshot with
    // `crop: "changed"` decoded it whole, and two calls OOM-killed both web pods (14 Dec 2026).
    let tall = page(2880, 30_366);
    let measure_crop = |crop: app::mcp::images::Crop| {
        let before = LIVE.load(Ordering::SeqCst);
        PEAK.store(before, Ordering::SeqCst);
        let prepared = app::mcp::images::prepare(&tall, Some(&crop), 1200);
        let peak = PEAK.load(Ordering::SeqCst) - before;
        let img = image::load_from_memory(&prepared.bytes).unwrap();
        (peak, (img.width(), img.height()))
    };
    let region = |x, y, width, height| visualci_core::diff::Region { x, y, width, height };
    // The changes below y=23,000, as in that build: a strip of the page at full width
    let (peak, size) = measure_crop(app::mcp::images::Crop::Changed(vec![region(0, 23_000, 2880, 7366)]));
    eprintln!("2880x30366 cropped to the changes -> {size:?}: peak {} MiB", peak / MIB);
    assert_eq!(size.0, 1200);
    assert!(peak < 160 * MIB, "peak {} MiB", peak / MIB);
    // A small region near the bottom: only its rows are kept
    let (peak, size) = measure_crop(app::mcp::images::Crop::Exact(region(100, 30_000, 400, 300)));
    eprintln!("2880x30366 region 400x300 -> {size:?}: peak {} MiB", peak / MIB);
    assert_eq!(size, (400, 300));
    assert!(peak < 16 * MIB, "peak {} MiB", peak / MIB);
}

/// An 8-bit RGBA PNG written a row at a time, as a diff overlay is: grey, with a red band from `red` down.
fn overlay(width: u32, height: u32, red: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        let (grey, band) = ([200u8, 200, 200, 255].repeat(width as usize), [255u8, 0, 0, 255].repeat(width as usize));
        for y in 0..height {
            std::io::Write::write_all(&mut stream, if y >= red { &band } else { &grey }).unwrap();
        }
        stream.finish().unwrap();
    }
    out
}

#[test]
fn a_diff_overlay_past_a_whole_decodes_limit_is_still_cropped() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Build 6490's overlay: 2880 x 30366 RGBA, 350 MB decoded, past core's 256 MiB, so production sent the whole file
    // for a region. Read by rows, the region comes out, at full size.
    let diff = overlay(2880, 30_366, 23_000);
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let region = visualci_core::diff::Region { x: 0, y: 22_900, width: 400, height: 200 };
    let prepared = app::mcp::images::prepare(&diff, Some(&app::mcp::images::Crop::Exact(region)), 1200);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("2880x30366 RGBA overlay, region 400x200: peak {} MiB", peak / MIB);
    let img = image::load_from_memory(&prepared.bytes).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (400, 200));
    assert_eq!((img.get_pixel(0, 99).0, img.get_pixel(0, 100).0), ([200, 200, 200, 255], [255, 0, 0, 255]));
    assert!(peak < 16 * MIB, "peak {} MiB", peak / MIB);
}

/// A screenshot that doesn't compress (noise): its file is about as big as its pixels, as a busy real page's is.
fn noisy(width: u32, height: u32) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let img = RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let [r, g, b, ..] = state.to_le_bytes();
        Rgb([r, g, b])
    });
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn a_contact_sheet_holds_one_file_and_one_decode_at_a_time() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // 48 files of about 13 MB each, through the tool's own loop (`sheet_of`), in one column: holding every file would
    // be about 620 MB, every decode more. One at a time it's one file, one decode, the thumbnails and the sheet.
    let file = noisy(1440, 3000);
    let size = file.len();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let sources = (0..48).map(|i| Some(format!("{i}"))).collect();
    let fetch = |_: String| {
        let bytes = file.clone();
        async move { Some(bytes) }
    };
    let (sheet, _) = runtime.block_on(app::mcp::images::sheet_of(sources, fetch, 1, 1200)).unwrap();
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("contact sheet of 48 x {} MB files: peak {} MiB", size / 1_000_000, peak / MIB);
    assert!(size > 10_000_000, "the file doesn't compress: {size} bytes");
    assert!(!sheet.is_empty());
    assert!(peak < 200 * MIB, "peak {} MiB", peak / MIB);
}

#[test]
fn eight_worst_case_contact_sheets_at_once_fit_a_web_pod() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Pages shaped like the cells of a one-column sheet of 48 (1184 x 200), so every thumbnail fills its cell: each
    // sheet holds about 45 MB of thumbnails. Eight at once, as the MCP tool slots allow, held ~360 MB of thumbnails
    // alone; two at a time hold a quarter of that.
    let file = noisy(1440, 244);
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let sheets = runtime.block_on(futures_util::future::join_all((0..8).map(|_| {
        let sources = (0..48).map(|i| Some(format!("{i}"))).collect();
        let fetch = |_: String| {
            let bytes = file.clone();
            async move {
                tokio::task::yield_now().await;
                Some(bytes)
            }
        };
        // Only the answer's size is kept, so the peak is the sheets being made, not eight finished answers.
        async move { app::mcp::images::sheet_of(sources, fetch, 1, 1200).await.map(|(bytes, _)| bytes.len()) }
    })));
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("8 contact sheets of 48 full cells at once: peak {} MiB", peak / MIB);
    let sheets: Vec<_> = sheets.into_iter().map(Result::unwrap).collect();
    assert!(sheets.iter().all(|&len| len > 0));
    assert!(peak < 256 * MIB, "peak {} MiB", peak / MIB);
}
