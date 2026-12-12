use image::{Rgba, RgbaImage};

use super::{Cause, cause, cause_of_files};

fn fixture(dir: &str, name: &str) -> RgbaImage {
    let path = format!("{}/tests/fixtures/{dir}/{name}.png", env!("CARGO_MANIFEST_DIR"));
    image::open(&path).expect("the fixture").to_rgba8()
}

#[test]
fn a_thumbnail_caught_before_it_loaded_is_likely_an_image_that_hadnt_loaded() {
    // VisualCI's change-group-open/1440-light: build 5740 had the thumbnail, the merge queue's 5743 its grey placeholder
    let (loaded, placeholder) = (fixture("unstable", "thumbnail-b"), fixture("unstable", "thumbnail-a"));
    assert_eq!(cause(&placeholder, &loaded), Some(Cause::ImageNotLoaded));
    assert_eq!(cause(&loaded, &placeholder), Some(Cause::ImageNotLoaded), "either way round");
}

#[test]
fn a_video_players_buffered_bar_gets_no_cause() {
    // docspring/fleetlayer build 5175, pages-review-chat-light-1440: the bar is a flat strip in both captures
    assert_eq!(cause(&fixture("unstable", "player-bar-a"), &fixture("unstable", "player-bar-b")), None);
}

#[test]
fn a_change_with_detail_on_both_sides_gets_no_cause() {
    // A glyph that changed (the faint fixtures): text on both sides
    assert_eq!(cause(&fixture("faint", "glyph-base"), &fixture("faint", "glyph-head")), None);
}

#[test]
fn only_every_region_agreeing_names_a_cause() {
    let (mut a, mut b) = (fixture("unstable", "thumbnail-a"), fixture("unstable", "thumbnail-b"));
    assert_eq!(cause(&a, &b), Some(Cause::ImageNotLoaded));
    // A second region where both sides have detail (a stripe pattern shifted by a pixel) makes it unclear
    for y in 0..32 {
        for x in 300..340 {
            let stripe = |x: u32| if x % 4 < 2 { 20 } else { 220 };
            a.put_pixel(x, y, Rgba([stripe(x), stripe(x), stripe(x), 255]));
            b.put_pixel(x, y, Rgba([stripe(x + 1), stripe(x + 1), stripe(x + 1), 255]));
        }
    }
    assert_eq!(cause(&a, &b), None);
}

#[test]
fn identical_tiny_or_differently_sized_captures_get_no_cause() {
    let a = fixture("unstable", "thumbnail-a");
    assert_eq!(cause(&a, &a), None);
    let mut dot = a.clone();
    dot.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
    assert_eq!(cause(&a, &dot), None, "a few pixels say nothing");
    assert_eq!(cause(&a, &RgbaImage::new(10, 10)), None);
}

#[test]
fn causes_read_back_by_name() {
    assert_eq!(Cause::parse(Cause::ImageNotLoaded.as_str()), Some(Cause::ImageNotLoaded));
    assert_eq!(Cause::parse("video"), None);
    assert!(Cause::ImageNotLoaded.advice().starts_with("Likely"));
}

#[test]
fn files_are_read_only_when_they_are_images_small_enough_to_decode() {
    let read = |name: &str| {
        std::fs::read(format!("{}/tests/fixtures/unstable/{name}.png", env!("CARGO_MANIFEST_DIR")))
            .expect("the fixture")
    };
    assert_eq!(cause_of_files(&read("thumbnail-a"), &read("thumbnail-b")), Some(Cause::ImageNotLoaded));
    assert_eq!(cause_of_files(b"not an image", &read("thumbnail-b")), None);
    let mut tall = std::io::Cursor::new(Vec::new());
    RgbaImage::new(2000, 2000).write_to(&mut tall, image::ImageFormat::Png).unwrap();
    assert_eq!(cause_of_files(tall.get_ref(), tall.get_ref()), None, "past what's decoded whole");
}
