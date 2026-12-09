//! Comparing a build's snapshots several at once (`domain::compare_images`) holds what its budget counts for each: a
//! diff of two large screenshots streams their rows, so what it holds is near its two files and its overlay, not
//! their decoded pixels; two small enough are decoded whole, and counted with their pixels. This measures one diff's
//! peak against what the budget counts for it (`cost_of`), for a tall page (streamed) and for noise (decoded whole,
//! its overlay stored uncompressed: the worst case).
//!
//! Its own test binary: the allocator below counts every allocation in the process, and this is its only test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::domain::compare_images::{File, cost_of};
use image::{Rgba, RgbaImage};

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

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

/// A page of flat panels and lines of "text", as a component screenshot is, `shift` moving the text.
fn page(width: u32, height: u32, shift: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let panel = (y / 400) % 3;
        let text = (y % 24) < 12 && ((x + shift) / 7 + y / 24) % 5 < 3 && x % 640 > 40;
        let bg = [250 - panel as u8 * 10, 250, 255, 255];
        if text { Rgba([30, 30, 40, 255]) } else { Rgba(bg) }
    })
}

/// Bytes that don't compress.
fn noise(width: u32, height: u32, seed: u32) -> RgbaImage {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    RgbaImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [a, b, c, _] = state.to_le_bytes();
        Rgba([a, b, c, 255])
    })
}

/// The most one diff of these files holds, in bytes.
fn peak_of_diff(base: &[u8], head: &[u8]) -> usize {
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let mask = visualci_core::config::ImageMask::default();
    let (result, overlay) =
        visualci_core::diff::diff_files(base, head, visualci_core::diff::DiffOptions::default(), &mask).unwrap();
    assert!(!result.is_identical());
    drop(overlay);
    PEAK.load(Ordering::SeqCst) - before
}

#[test]
fn a_diff_holds_no_more_than_the_budget_counts_for_it() {
    const MIB: usize = 1024 * 1024;
    let cases = [
        ("a 1280 x 12000 page", png(&page(1280, 12_000, 0)), png(&page(1280, 12_000, 3))),
        ("1920 x 1080 of noise", png(&noise(1920, 1080, 1)), png(&noise(1920, 1080, 2))),
    ];
    for (what, base, head) in cases {
        let decoded = 4
            * image::load_from_memory(&head).unwrap().width() as usize
            * image::load_from_memory(&head).unwrap().height() as usize;
        let peak = peak_of_diff(&base, &head);
        let size = |b: &[u8]| {
            let i = image::load_from_memory(b).unwrap();
            Some((i.width() as i32, i.height() as i32))
        };
        let (head_file, base_file) = (
            File { bytes: head.len() as i64, size: size(&head) },
            File { bytes: base.len() as i64, size: size(&base) },
        );
        let counted = cost_of("image", head_file, base_file) as usize * 1024;
        eprintln!(
            "{what}: files {} + {} KiB, decoded {} MiB, diff peak {} MiB, counted {} MiB",
            base.len() / 1024,
            head.len() / 1024,
            decoded / MIB,
            peak / MIB,
            counted / MIB
        );
        assert!(peak <= counted, "{what}: a diff held {} MiB, counted as {} MiB", peak / MIB, counted / MIB);
    }
}
