//! Storing a bundle's files sends several at once and holds no more of them in memory than its budget
//! (`domain::bundle_store`): worker-bundles has 256 MiB, and a bundle may hold files up to 64 MiB each.
//!
//! Its own test binary: the allocator below counts every allocation in the process, and this is its only test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use app::domain::bundle_store::{BUDGET_BYTES, PUTS_AT_ONCE, store_files};
use visualci_core::bundle::{Limits, Writer};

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

/// Bytes zstd can't shrink, as screenshots and PDFs barely compress.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// A bundle on disk of files of these sizes, named `f0`, `f1`, …, every one needed, as `content/type`.
fn bundle(sizes: &[usize]) -> (tempfile::NamedTempFile, HashMap<String, String>) {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let mut w = Writer::new(std::io::BufWriter::new(temp.reopen().unwrap())).unwrap();
    let mut needed = HashMap::new();
    for (i, size) in sizes.iter().enumerate() {
        w.add(&format!("f{i}"), &noise(*size, i as u64 + 1)).unwrap();
        needed.insert(format!("f{i}"), "content/type".to_string());
    }
    drop(w.finish().unwrap());
    (temp, needed)
}

/// Store the bundle through a store that takes `delay` a file and keeps nothing, returning the files stored and the
/// most sent at once.
async fn store(temp: &tempfile::NamedTempFile, needed: &HashMap<String, String>, delay: Duration) -> (usize, usize) {
    let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let limits = Limits { max_entries: 1000, max_entry_bytes: 64 * MIB as u64, max_total_bytes: 1 << 40 };
    let mut stored = Vec::new();
    store_files(temp.path().to_path_buf(), limits, needed, &mut stored, |_, bytes, content_type| {
        let (now, most) = (&now, &most);
        async move {
            assert_eq!(content_type, "content/type");
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            tokio::time::sleep(delay).await;
            now.fetch_sub(1, Ordering::SeqCst);
            drop(bytes);
            Ok(())
        }
    })
    .await
    .unwrap();
    (stored.len(), most.load(Ordering::SeqCst))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_go_puts_at_once_at_a_time_in_the_memory_of_the_budget() {
    // Small files: as many at once as allowed, never more, and every one stored.
    let (temp, needed) = bundle(&[64 * 1024; 40]);
    assert_eq!(store(&temp, &needed, Duration::from_millis(200)).await, (40, PUTS_AT_ONCE));

    // Large files, the store slow: no more than the budget held (four of these 16 MiB files), however far the reader
    // could run ahead, and a 64 MiB file (the largest a bundle may hold, as large as the budget) held alone.
    let mut sizes = vec![16 * MIB; 12];
    sizes.insert(6, 64 * MIB);
    let (temp, needed) = bundle(&sizes);
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let (count, most) = store(&temp, &needed, Duration::from_millis(50)).await;
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!(
        "13 files of up to 64 MiB, budget {} MiB: peak {} MiB, {most} sent at once",
        BUDGET_BYTES as usize / MIB,
        peak / MIB
    );
    assert_eq!(count, 13);
    // Four of them fit the budget; fewer when a busy machine's reader can't keep ahead of the store.
    assert!((2..=4).contains(&most), "{most} sent at once");
    // The budget, plus the zstd decoder's window and buffers.
    assert!(peak < BUDGET_BYTES as usize + 16 * MIB, "peak {} MiB", peak / MIB);
}
