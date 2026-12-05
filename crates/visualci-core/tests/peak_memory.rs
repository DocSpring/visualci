//! A tall page's comparison takes a few rows of memory, not the page (VISUALCI-PROD-SERVER-6: the worker ran out of
//! memory comparing 2880x14000 screenshots, three full-size RGBA copies and an encoder's at once).
//!
//! Its own test binary: the allocator below counts every allocation in the process, and this is its only test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{Rgb, RgbImage};
use visualci_core::diff::{DiffOptions, diff_files};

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

/// A full-page screenshot: white, with lines of grey "words" and a few coloured panels.
fn page(width: u32, height: u32) -> RgbImage {
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    for y in (40..height - 40).step_by(28) {
        let panel = (y / 28) % 23 == 0;
        for x in 80..width - 80 {
            let word = (x / 37 + y / 28) % 5 != 0;
            for dy in 0..if panel { 26 } else { 14 } {
                let c = if panel {
                    Rgb([30, 90, 200])
                } else if word {
                    Rgb([60, 60, 70])
                } else {
                    continue;
                };
                img.put_pixel(x, y + dy, c);
            }
        }
    }
    img
}

fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn a_tall_pages_diff_stays_within_a_few_mebibytes() {
    let (width, height) = (1440, 20_000);
    let (base, head) = {
        let base = page(width, height);
        let mut head = base.clone();
        for y in height - 900..height - 860 {
            for x in 200..600 {
                head.put_pixel(x, y, Rgb([220, 40, 40]));
            }
        }
        (png(&base), png(&head))
    };
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);

    let (result, overlay) = diff_files(&base, &head, DiffOptions::BROWSER, &Default::default()).unwrap();
    let peak = PEAK.load(Ordering::Relaxed) - before;
    let overlay = overlay.expect("a change");
    assert_eq!(result.changed_pixels, 400 * 40);

    // One RGBA copy of this page is 110 MiB, and the diff used to hold three of them and an encoder's buffer. Read a
    // row at a time it holds a five-row window of each image (about 60 KB), the tile map (110 KB), the PNG decoders'
    // and encoder's state (a few hundred KB) and the overlay PNG it returns, which grows by doubling (so up to twice
    // its size). 8 MiB on top of that leaves room for allocator and library changes, and fails at once if a full-size
    // buffer comes back.
    let bound = 8 * MIB + 2 * overlay.len();
    assert!(peak < bound, "peak {:.1} MiB, bound {:.1} MiB", peak as f64 / MIB as f64, bound as f64 / MIB as f64);
    eprintln!(
        "peak {:.1} MiB for a {width}x{height} page, overlay {} KB",
        peak as f64 / MIB as f64,
        overlay.len() / 1024
    );
}
