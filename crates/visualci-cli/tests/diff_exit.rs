//! `visualci diff`'s exit status: 0 when the two images are the same, 1 when they differ, 2 on an error, with the
//! JSON result printed either way.

use std::path::Path;
use std::process::Command;

use image::{Rgba, RgbaImage};

fn png(dir: &Path, name: &str, f: impl Fn(u32, u32) -> Rgba<u8>) -> String {
    let path = dir.join(name);
    RgbaImage::from_fn(16, 16, f).save(&path).unwrap();
    path.to_str().unwrap().to_string()
}

fn diff(args: &[&str]) -> (Option<i32>, serde_json::Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_visualci")).arg("diff").args(args).output().unwrap();
    let json = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    (out.status.code(), json, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn same_images_exit_0_and_changed_ones_exit_1_with_the_json_either_way() {
    let dir = tempfile::tempdir().unwrap();
    let white = |_, _| Rgba([255, 255, 255, 255]);
    let base = png(dir.path(), "base.png", white);
    let same = png(dir.path(), "same.png", white);
    let dot =
        png(
            dir.path(),
            "dot.png",
            |x, y| if (x, y) == (3, 4) { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 255]) },
        );

    let (code, json, _) = diff(&[&base, &same]);
    assert_eq!(code, Some(0));
    assert_eq!(json["changed_pixels"], 0);

    let overlay = dir.path().join("overlay.png");
    let (code, json, _) = diff(&[&base, &dot, "--overlay", overlay.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert_eq!(json["changed_pixels"], 1);
    assert!(overlay.exists(), "the overlay is written before exiting 1");

    // A size change alone counts as changed.
    let wide = dir.path().join("wide.png");
    RgbaImage::from_pixel(17, 16, Rgba([255, 255, 255, 255])).save(&wide).unwrap();
    let (code, json, _) = diff(&[&base, wide.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert_eq!(json["size_changed"], true);
}

#[test]
fn an_image_it_cant_read_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let base = png(dir.path(), "base.png", |_, _| Rgba([255, 255, 255, 255]));
    let (code, json, stderr) = diff(&[&base, dir.path().join("missing.png").to_str().unwrap()]);
    assert_eq!(code, Some(2));
    assert!(json.is_null(), "no JSON on an error");
    assert!(stderr.contains("missing.png"), "{stderr}");
    let (code, _, _) = diff(&[&base]);
    assert_eq!(code, Some(2), "a usage error exits 2 too");
}
