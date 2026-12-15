//! Tests of [`super`]: change keys from two files, and grouping snapshots by them.

use std::collections::{BTreeSet, HashMap};

use image::{Rgba, RgbaImage};
use visualci_core::diff::{DiffOptions, diff};

use super::*;

const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);

fn encoded(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// A page `height` tall with a 20 × 6 block at `top`, drawn in `ink`.
fn page(height: u32, top: u32, ink: Rgba<u8>) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(64, height, WHITE);
    for y in top..top + 6 {
        for x in 10..30 {
            img.put_pixel(x, y, ink);
        }
    }
    img
}

/// The change key of `base` to `head`, as processing works it out from their files.
fn key_of(base: &RgbaImage, head: &RgbaImage) -> Option<String> {
    let (result, _) = diff(base, head, DiffOptions::EXACT);
    key_in_files(&encoded(base), &encoded(head), &result.regions, &result.moved)
}

#[test]
fn the_same_change_at_another_height_has_the_same_key() {
    // A footer that turned red: near the top of a short page, lower down on a taller one.
    let short = key_of(&page(64, 10, BLACK), &page(64, 10, RED));
    let tall = key_of(&page(200, 150, BLACK), &page(200, 150, RED));
    assert!(short.is_some());
    assert_eq!(short, tall);
}

#[test]
fn other_new_pixels_or_another_change_beside_it_make_another_key() {
    let red = key_of(&page(64, 10, BLACK), &page(64, 10, RED));
    let blue = key_of(&page(64, 10, BLACK), &page(64, 10, Rgba([0, 0, 200, 255])));
    assert_ne!(red, blue);
    // The same red footer, and one more pixel changed far from it: a region more.
    let mut more = page(64, 10, RED);
    more.put_pixel(60, 60, BLACK);
    assert_ne!(red, key_of(&page(64, 10, BLACK), &more));
}

#[test]
fn nothing_to_compare_by_has_no_key() {
    let same = page(64, 10, BLACK);
    assert_eq!(key_of(&same, &same), None);
    // Not an image.
    let region = Region { x: 0, y: 0, width: 4, height: 4 };
    assert_eq!(key_in_files(b"not a png", &encoded(&same), &[region], &[]), None);
}

/// Keys are stored on diffs and compared with later builds' keys, so a key is worked out the same way in every release:
/// these are the keys the first one stored.
#[test]
fn keys_are_the_ones_stored_before() {
    let regions = [Region { x: 8, y: 8, width: 32, height: 16 }, Region { x: 40, y: 40, width: 16, height: 16 }];
    let mut head = page(64, 10, RED);
    head.put_pixel(45, 50, BLACK);
    head.put_pixel(50, 47, Rgba([0, 0, 200, 255]));
    let moved = [visualci_core::moves::Moved { x: 2, y: 28, width: 60, height: 8, dy: 3, fraction: Some(-2) }];
    let key = |moved: &[_]| key_in_files(&encoded(&page(64, 10, BLACK)), &encoded(&head), &regions, moved);
    assert_eq!(key(&[]).as_deref(), Some("da7f9328f0fe4e4e0fa4d841195158e89f024a3ccc0009274a4ec4cdf63592bd"));
    assert_eq!(key(&moved).as_deref(), Some("53f8ad751aaac37d04de6468f89d06e4587ed64e298d6d36c5cc88d722911de3"));
}

fn member(name: &str, keys: &[&str], unkeyed: bool) -> Member {
    Member {
        name: name.into(),
        platform: "chromium".into(),
        reviewed: name.ends_with("reviewed"),
        keys: keys.iter().map(|k| (*k).to_string()).collect::<BTreeSet<_>>(),
        unkeyed,
    }
}

#[test]
fn snapshots_with_the_same_keys_are_a_group_the_largest_first() {
    let snapshots = HashMap::from([
        (1, member("header/home", &["h"], false)),
        (2, member("header/about", &["h"], false)),
        (3, member("header/pricing reviewed", &["h"], false)),
        (4, member("footer/a", &["f"], false)),
        (5, member("footer/b", &["f"], false)),
        // The header change and one of its own: not the header's group.
        (6, member("header/blog", &["h", "x"], false)),
        // A page whose key isn't worked out: in no group, whatever its other pages' keys.
        (7, member("header/docs", &["h"], true)),
        // Alone with its change.
        (8, member("other", &["o"], false)),
    ]);
    let g = grouped(snapshots);
    assert_eq!(g.groups.len(), 2);
    assert_eq!(g.groups[0].snapshot_ids, [2, 1, 3]);
    assert_eq!(g.groups[0].unreviewed, 2);
    assert_eq!(g.groups[1].snapshot_ids, [4, 5]);
    assert_eq!(g.of_snapshot.len(), 5);
    assert!(![6, 7, 8].iter().any(|id| g.of_snapshot.contains_key(id)));
    // The id comes from the keys alone: the same change has the same id in another build.
    let again = grouped(HashMap::from([(9, member("x", &["h"], false)), (10, member("y", &["h"], false))]));
    assert_eq!(again.groups[0].id, g.groups[0].id);
    assert_eq!(g.find(&g.groups[1].id), Some(&g.groups[1]));
    assert_eq!(g.find("nope"), None);
}
