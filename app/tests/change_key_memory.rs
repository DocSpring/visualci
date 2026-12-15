//! A build's change keys (`domain::change_groups::key_in_files`) and moved-block checks
//! (`domain::matching::same_moved_in_files`) read tall screenshots a row at a time. Build 6524's 2880 x 30366 pages
//! changed in 27 regions of about 1280 x 550: copying those regions' pixels took 222 MB a key, and two keys at once
//! took a worker's 512 MB, on each of its three tries.
//!
//! Its own test binary: the counting allocator ([`counting`]) counts every allocation in the process, and this is its
//! only test.

use app::domain::{change_groups::key_in_files, matching::same_moved_in_files};
use visualci_core::diff::{DiffOptions, Region, diff_files};

#[path = "support/counting.rs"]
mod counting;

const WIDTH: u32 = 2880;
const HEIGHT: u32 = 30_366;
const MIB: usize = 1024 * 1024;

/// A tall page of lines of text, as an RGB PNG written a row at a time. `changed`: each 1,040-row band's first 520 rows
/// draw something else between x 800 and 2080, as the emails page's previews did.
fn page(changed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let mut stream = writer.stream_writer().unwrap();
    let mut row = vec![0u8; WIDTH as usize * 3];
    for y in 0..HEIGHT {
        for (x, px) in (0..).zip(row.as_chunks_mut::<3>().0) {
            let ink = (y / 16) % 3 == 0 && (x / 7) % 5 != 0 && (300..2560).contains(&x);
            let mut v = if ink { 40 } else { 255 };
            if changed && y % 1040 < 520 && (800..2080).contains(&x) {
                v = ((x * 7 + y * 13) % 251) as u8;
            }
            px.fill(v);
        }
        std::io::Write::write_all(&mut stream, &row).unwrap();
    }
    stream.finish().unwrap();
    writer.finish().unwrap();
    out
}

#[test]
fn a_tall_pages_change_key_and_moved_blocks_take_a_few_rows() {
    let (base, head) = (page(false), page(true));
    let mask = visualci_core::config::ImageMask::default();
    let (result, _) = diff_files(&base, &head, DiffOptions::EXACT, &mask).unwrap();
    let changed: u64 = result.regions.iter().map(|r| u64::from(r.width) * u64::from(r.height)).sum();
    assert!(changed * 4 > 64 * MIB as u64, "the regions hold {} MiB of pixels a side", changed * 4 / MIB as u64);
    let (peak, key) = counting::peak_of(|| key_in_files(&base, &head, &result.regions, &result.moved));
    eprintln!(
        "{} regions, {} MiB of pixels a side: the key took {} MiB",
        result.regions.len(),
        changed * 4 / MIB as u64,
        peak / MIB
    );
    assert!(key.is_some());
    assert!(peak < 8 * MIB, "the change key held {} MiB", peak / MIB);
    // A block as tall as most of the page, compared where it is in each file.
    let block = Region { x: 0, y: 0, width: WIDTH, height: HEIGHT - 100 };
    let lower = Region { y: 100, ..block };
    let (peak, same) = counting::peak_of(|| same_moved_in_files(&head, &head, &[(block, block), (block, lower)]));
    eprintln!("the moved blocks took {} MiB", peak / MIB);
    assert_eq!(same, [true, false]);
    assert!(peak < 8 * MIB, "the moved blocks held {} MiB", peak / MIB);
}
