//! Peak memory of an image comparison, for tall full-page screenshots (VISUALCI-PROD-SERVER-6).
//!
//! `cargo run --release -p visualci-core --example compare_memory -- gen <dir> [width] [height]` writes base.png and
//! head.png (a screenshot-like page and the same page with a small change); `... -- run <base.png> <head.png>
//! [repeats] [exact|browser]` compares them `repeats` times, each on another of eight threads (as the server's
//! blocking pool does), and prints the peak resident memory (VmHWM). Run it under `MALLOC_ARENA_MAX=2` or with
//! another allocator preloaded to compare allocators.

use std::io::Cursor;

use image::{Rgb, RgbImage};
use visualci_core::diff::DiffOptions;

fn status(field: &str) -> String {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find(|l| l.starts_with(field))
        .map(|l| l.split_whitespace().nth(1).unwrap_or("").to_string())
        .unwrap_or_default()
}

fn mib(kb: &str) -> String {
    format!("{:.0} MiB", kb.parse::<f64>().unwrap_or(0.0) / 1024.0)
}

/// A page: white, with lines of dark "words", a few coloured blocks and a gradient band.
fn page(width: u32, height: u32) -> RgbImage {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    let mut y = 40;
    while y + 30 < height {
        if rand() % 9 == 0 {
            let (h, c) = (120 + (rand() % 200) as u32, Rgb([(rand() % 255) as u8, (rand() % 255) as u8, 200]));
            for yy in y..(y + h).min(height) {
                for x in 80..width - 80 {
                    img.put_pixel(x, yy, if (x / 7 + yy / 5) % 11 == 0 { Rgb([255, 255, 255]) } else { c });
                }
            }
            y += h + 30;
            continue;
        }
        let mut x = 80 + (rand() % 40) as u32;
        while x + 60 < width - 80 {
            let w = 20 + (rand() % 90) as u32;
            for yy in y..y + 14 {
                for xx in x..x + w {
                    let v = 30 + ((xx * 31 + yy * 17) % 50) as u8;
                    img.put_pixel(xx, yy, Rgb([v, v, v.saturating_add(10)]));
                }
            }
            x += w + 10 + (rand() % 8) as u32;
        }
        y += 28;
    }
    img
}

fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn compare(base: &[u8], head: &[u8], options: DiffOptions) -> (u64, usize) {
    let (outcome, overlay) = visualci_core::diff::diff_files(base, head, options, &Default::default()).unwrap();
    // OVERLAY_OUT=<path> keeps the overlay and the result, to check two versions give the same pixels.
    if let (Ok(path), Some(png)) = (std::env::var("OVERLAY_OUT"), &overlay) {
        std::fs::write(&path, png).unwrap();
        std::fs::write(format!("{path}.json"), serde_json::to_string(&outcome).unwrap()).unwrap();
    }
    (outcome.changed_pixels, overlay.map_or(0, |p| p.len()))
}

/// Each changed page of a `download_build` archive (unpacked in `dir`, with its manifest.json), compared in exact and
/// browser mode with the page's masked areas: one JSON line each with the changed pixels, the regions, the overlay's
/// SHA-256, and whether it's the overlay production stored (the archive's diff.png).
fn replay(dir: &std::path::Path) {
    use visualci_core::config::{ImageMask, Rect};
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    for s in manifest["snapshots"].as_array().unwrap() {
        for page in s["pages"].as_array().unwrap() {
            let files: Vec<String> =
                page["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect();
            let find = |side: &str| files.iter().find(|f| f.ends_with(&format!("/{side}.png"))).map(|f| dir.join(f));
            let (Some(base), Some(head)) = (find("base"), find("head")) else { continue };
            let stored = find("diff").map(|d| visualci_core::sha256_hex(&std::fs::read(d).unwrap()));
            let (base, head) = (std::fs::read(base).unwrap(), std::fs::read(head).unwrap());
            let rects = page["masked"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| Rect {
                    x: r["x"].as_u64().unwrap() as u32,
                    y: r["y"].as_u64().unwrap() as u32,
                    width: r["width"].as_u64().unwrap() as u32,
                    height: r["height"].as_u64().unwrap() as u32,
                })
                .collect();
            let mask = ImageMask { rects, ..Default::default() };
            for (mode, options) in [("exact", DiffOptions::EXACT), ("browser", DiffOptions::BROWSER)] {
                let (r, overlay) = visualci_core::diff::diff_files(&base, &head, options, &mask).unwrap();
                let sha = overlay.as_ref().map(|o| visualci_core::sha256_hex(o));
                println!(
                    "{}",
                    serde_json::json!({
                        "snapshot": s["name"], "page": page["position"], "mode": mode,
                        "canvas": format!("{}x{}", r.width, r.height), "size_changed": r.size_changed,
                        "changed_pixels": r.changed_pixels, "anti_aliased": r.anti_aliased_pixels,
                        "regions": r.regions, "fingerprint": r.fingerprint, "overlay_sha256": sha,
                        "production_overlay": sha.is_some() && sha == stored,
                    })
                );
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gen") => {
            let dir = std::path::Path::new(&args[1]);
            let width = args.get(2).map_or(2880, |a| a.parse().unwrap());
            let height = args.get(3).map_or(14_000, |a| a.parse().unwrap());
            let base = page(width, height);
            let mut head = base.clone();
            // A changed button near the bottom and a one-pixel nudge near the top.
            for y in height - 900..height - 860 {
                for x in 200..600 {
                    head.put_pixel(x, y, Rgb([220, 40, 40]));
                }
            }
            head.put_pixel(300, 300, Rgb([0, 0, 0]));
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("base.png"), png(&base)).unwrap();
            std::fs::write(dir.join("head.png"), png(&head)).unwrap();
        }
        Some("run") => {
            let base = std::fs::read(&args[1]).unwrap();
            let head = std::fs::read(&args[2]).unwrap();
            let repeats: usize = args.get(3).map_or(1, |a| a.parse().unwrap());
            let options = if args.get(4).map(String::as_str) == Some("exact") {
                DiffOptions::EXACT
            } else {
                DiffOptions::BROWSER
            };
            println!("files: {} + {} bytes; start VmHWM {}", base.len(), head.len(), mib(&status("VmHWM:")));
            let (base, head) = (std::sync::Arc::new(base), std::sync::Arc::new(head));
            let started = std::time::Instant::now();
            // Eight long-lived threads, as tokio's blocking pool keeps; each compare runs on the next one.
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    let (tx, rx) = std::sync::mpsc::channel::<(std::sync::mpsc::Sender<(u64, usize)>,)>();
                    let (base, head) = (base.clone(), head.clone());
                    std::thread::spawn(move || {
                        for (reply,) in rx {
                            reply.send(compare(&base, &head, options)).unwrap();
                        }
                    });
                    tx
                })
                .collect();
            for i in 0..repeats {
                let (tx, rx) = std::sync::mpsc::channel();
                workers[i % 8].send((tx,)).unwrap();
                let (changed, overlay) = rx.recv().unwrap();
                println!(
                    "compare {i}: {changed} changed pixels, overlay {overlay} bytes, VmRSS {}, VmHWM {}",
                    mib(&status("VmRSS:")),
                    mib(&status("VmHWM:"))
                );
            }
            println!(
                "{repeats} compares in {:.1}s; peak VmHWM {}",
                started.elapsed().as_secs_f64(),
                mib(&status("VmHWM:"))
            );
        }
        Some("replay") => replay(std::path::Path::new(&args[1])),
        Some("same") => {
            let a = image::open(&args[1]).unwrap().to_rgba8();
            let b = image::open(&args[2]).unwrap().to_rgba8();
            println!("same pixels: {}", a.dimensions() == b.dimensions() && a.as_raw() == b.as_raw());
        }
        _ => eprintln!(
            "usage: compare_memory gen <dir> [width] [height] | run <base> <head> [repeats] [exact|browser] | same <a.png> <b.png>"
        ),
    }
}
