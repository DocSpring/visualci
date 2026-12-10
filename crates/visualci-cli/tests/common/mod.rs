//! What the CLI's integration tests share.

use std::path::Path;
use std::process::Command;

/// A 40x30 image of one colour, with `dirty` black pixels in its fourth row.
pub fn png(path: &Path, rgb: [u8; 3], dirty: u32) {
    let mut img = image::RgbImage::from_pixel(40, 30, image::Rgb(rgb));
    for x in 0..dirty {
        img.put_pixel(x, 3, image::Rgb([0, 0, 0]));
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    img.save(path).unwrap();
}

/// Runs git in `root`, failing the test if it fails, and returns what it printed.
pub fn git(root: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(root).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A new git repository at `root`, with a committer and `yml` as its visualci.yml.
pub fn init(root: &Path, yml: &str) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "user.name", "Test"]);
    std::fs::write(root.join("visualci.yml"), yml).unwrap();
}
