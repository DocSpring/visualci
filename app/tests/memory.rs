//! A process's memory through a burst of the image work [`app::image_work`] limits, in a test binary of its own (so no
//! other test's memory counts) with the app binary's allocator, jemalloc: a dozen gallery thumbnails (a worker's
//! work) and three MCP diffs of a tall page (a web pod's), all asked for at once. The work queues on one permit, so
//! the peak stays near one decode's worth plus the files waiting, and freed pages go back to the system soon after.
//! The 9 Dec 2026 web pod's own burst (a dozen thumbnail misses, each computing the gallery) is
//! `gallery::a_burst_on_a_cold_cache_computes_the_gallery_once`.

#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[allow(non_upper_case_globals)]
#[unsafe(export_name = "_rjem_malloc_conf")]
pub static malloc_conf: Option<&'static std::ffi::c_char> =
    Some(unsafe { &*c"dirty_decay_ms:1000,muzzy_decay_ms:1000".as_ptr() });

const MIB: u64 = 1024 * 1024;

/// A field of /proc/self/status in bytes (`VmRSS`, `VmHWM`).
fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("this test reads /proc/self/status (Linux only)");
    let line = status.lines().find(|l| l.starts_with(field)).unwrap_or_else(|| panic!("no {field} in /proc"));
    let kb: u64 = line.split_whitespace().nth(1).and_then(|n| n.parse().ok()).expect("a number of kB");
    kb * 1024
}

/// A screenshot as PNG of noise, so its file is about as big as its pixels (as `mcp_image_memory`'s): a real busy
/// screenshot's download, and a whole decode of width × height × 4.
fn noisy_png(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64 ^ seed;
    let img = image::RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let [r, g, b, ..] = state.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("a PNG");
    out.into_inner()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_thumbnails_and_diffs_stays_bounded_and_gives_memory_back() {
    let screenshots: Vec<Vec<u8>> = (0..12).map(|i| noisy_png(1440, 2921, i)).collect();
    let diff = noisy_png(1440, 2921, 99);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let before = status("VmRSS");
    // Reset the high-water mark to now, so the peak is the burst's own.
    std::fs::write("/proc/self/clear_refs", "5").expect("resetting the peak (Linux 4.0 or later)");

    let thumbs = screenshots
        .into_iter()
        .map(|bytes| tokio::spawn(app::domain::gallery_thumbs::fetch_and_make(async move { Ok(bytes) })));
    // Each MCP call holds its downloaded file while it waits (it downloads before taking the permit): a copy each
    let diffs = (0..3).map(|_| tokio::spawn(app::mcp::images::prepare_off_thread(diff.clone(), None, 1200)));
    let (thumbs, diffs) = (thumbs.collect::<Vec<_>>(), diffs.collect::<Vec<_>>());
    for t in thumbs {
        assert!(t.await.expect("a thumbnail task").expect("a thumbnail").is_ok());
    }
    for d in diffs {
        d.await.expect("a diff task").expect("a diff's image");
    }
    let peak = status("VmHWM").saturating_sub(before);
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let after = status("VmRSS").saturating_sub(before);
    eprintln!("memory: before {} MiB, burst peak +{} MiB, 3 s after +{} MiB", before / MIB, peak / MIB, after / MIB);
    // Measured 9 Dec 2026 (1440 × 2921 noise, 12 MiB PNGs, 16 MiB decodes): one job at a time peaked at +51 MiB
    // (release) and +54 MiB (debug), with glibc and jemalloc alike; two at a time +66 MiB; twelve +221 MiB. The bound
    // catches decodes running in parallel, with room for a coverage build's own overhead.
    assert!(peak < 100 * MIB, "the burst's peak was +{} MiB", peak / MIB);
    assert!(after < 48 * MIB, "+{} MiB still held 3 s after the burst", after / MIB);
}
