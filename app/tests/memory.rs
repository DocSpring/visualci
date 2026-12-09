//! The web process's memory through a burst of image work, in a test binary of its own (so no other test's memory
//! counts) with the app binary's allocator, jemalloc: a dozen gallery thumbnails and three MCP diffs of a tall page,
//! all asked for at once, as on 9 Dec 2026 when a web pod rose from 183 to 481 MiB in one step, never fell, and was
//! OOM-killed by the next diff. The image work queues on one permit ([`app::image_work`]), so the peak stays near one
//! decode's worth, and freed pages go back to the system soon after.

#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[allow(non_upper_case_globals)]
#[unsafe(export_name = "_rjem_malloc_conf")]
pub static malloc_conf: &[u8] = b"background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:1000\0";

const MIB: u64 = 1024 * 1024;

/// A field of /proc/self/status in bytes (`VmRSS`, `VmHWM`).
fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("this test reads /proc/self/status (Linux only)");
    let line = status.lines().find(|l| l.starts_with(field)).unwrap_or_else(|| panic!("no {field} in /proc"));
    let kb: u64 = line.split_whitespace().nth(1).and_then(|n| n.parse().ok()).expect("a number of kB");
    kb * 1024
}

/// A screenshot as PNG whose every pixel differs, so nothing compresses it away: a whole decode is width × height × 4.
fn busy_png(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(width, height, |x, y| {
        let v = x.wrapping_mul(2_654_435_761).wrapping_add(y.wrapping_mul(40_503)).wrapping_add(seed);
        image::Rgba([v as u8, (v >> 8) as u8, (v >> 16) as u8, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("a PNG");
    out.into_inner()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_thumbnails_and_diffs_stays_bounded_and_gives_memory_back() {
    let screenshots: Vec<Vec<u8>> = (0..12).map(|i| busy_png(1440, 2921, i)).collect();
    let diff = busy_png(1440, 2921, 99);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let before = status("VmRSS");
    // Reset the high-water mark to now, so the peak is the burst's own.
    std::fs::write("/proc/self/clear_refs", "5").expect("resetting the peak (Linux 4.0 or later)");

    let thumbs = screenshots
        .into_iter()
        .map(|bytes| tokio::spawn(app::domain::gallery_thumbs::fetch_and_make(async move { Ok(bytes) })));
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
    // One 1440 × 2921 decode is 16 MiB as RGBA: one job at a time peaked at +53 to +56 MiB with its PNG, a copy and
    // the encode (glibc or jemalloc alike); two at a time reached +78 MiB, and twelve +231 MiB.
    assert!(peak < 68 * MIB, "the burst's peak was +{} MiB", peak / MIB);
    assert!(after < 48 * MIB, "+{} MiB still held 3 s after the burst", after / MIB);
}
