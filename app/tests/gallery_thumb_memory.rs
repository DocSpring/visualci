//! Making a gallery's thumbnails takes the same memory for 50 tall screenshots as for one (VISUALCI-PROD-SERVER-9: a
//! worker making 16 to 19 thumbnails peaked between 269 and 514 MiB, from downloads waiting on the decode and a
//! floating-point resize of each).
//!
//! Its own test binary: the allocator below counts every allocation in the process, and this is its only test.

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

/// A tall full-page screenshot with noise in it, so its PNG is as big as a busy page's (several MB), not a few KB.
fn screenshot(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).max(1);
    let img = RgbImage::from_fn(width, height, |x, y| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        if (x / 40 + y / 30) % 3 == 0 {
            Rgb([(state & 0xff) as u8, (state >> 8 & 0xff) as u8, 90])
        } else {
            Rgb([255, 255, 255])
        }
    });
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_tall_screenshots_take_the_memory_of_one() {
    // Three different 1440 x 12000 screenshots, each downloaded afresh (a copy) by every one of the 50 thumbnails.
    let shots: Vec<Vec<u8>> = (0..3).map(|i| screenshot(1440, 12_000, i + 1)).collect();
    eprintln!("screenshot PNGs: {:?} MiB", shots.iter().map(|s| s.len() / MIB).collect::<Vec<_>>());
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);

    // All 50 at once, as a sync's concurrent thumbnails and other jobs ask: each waits its turn before downloading.
    let made = futures_util::future::join_all((0..50).map(|i| {
        let shot = &shots[i % shots.len()];
        app::domain::gallery_thumbs::fetch_and_make(async move {
            tokio::task::yield_now().await;
            Ok(shot.clone())
        })
    }))
    .await;
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("50 thumbnails of 1440x12000: peak {} MiB", peak / MIB);
    for m in &made {
        let (_, w, h) = m.as_ref().unwrap().as_ref().unwrap().as_ref().unwrap();
        // Cropped to 1:4 (1440 x 5,760) before scaling.
        assert_eq!((*w, *h), (640, 2560));
    }
    // Before: ~70 MB decoded and ~120 MB of floating-point resize per screenshot, with every download held at once.
    assert!(peak < 150 * MIB, "peak {} MiB", peak / MIB);
}
