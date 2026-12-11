use std::path::Path;

use image::{Rgba, RgbaImage};

use super::*;

fn png(color: [u8; 4], dirty: u32) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(40, 30, Rgba(color));
    for x in 0..dirty {
        img.put_pixel(x, 0, Rgba([255, 0, 0, 255]));
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn write(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn variants_are_numbered_from_two() {
    assert_eq!(split_variant("payment.v2"), ("payment", Some(2)));
    assert_eq!(split_variant("payment.v17"), ("payment", Some(17)));
    assert_eq!(split_variant("page-1.v3"), ("page-1", Some(3)));
    for stem in ["payment", "payment.v1", "payment.v0", "payment.v02", "payment.v", ".v2", "payment.vx", "a.v2b"] {
        assert_eq!(split_variant(stem), (stem, None), "{stem}");
    }
}

#[test]
fn variants_sit_beside_their_reference() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let a = png([255; 4], 0);
    let reference = write(root, "Tests/Invoice.verified.png", &a);
    write(root, "Tests/Invoice.verified.v3.png", &a);
    write(root, "Tests/Invoice.verified.v2.png", &a);
    write(root, "Tests/Invoice.verified.v2.jpg", &a);
    write(root, "Tests/Other.verified.v2.png", &a);
    let found = variants(&reference);
    assert_eq!(found.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(next_variant(&found), Some(4));
    assert_eq!(next_variant(&[]), Some(2));
    assert_eq!(next_variant(&[(u32::MAX, reference.clone())]), None);
    assert_eq!(variant_path(&reference, 4), root.join("Tests/Invoice.verified.v4.png"));
    assert!(variants(&root.join("missing/x.png")).is_empty());
}

#[test]
fn mappings_are_two_pairs_of_keys() {
    let files = Mapping { new: Some("out/{path}".into()), reference: Some("refs/{path}".into()), ..Mapping::default() };
    assert!(matches!(files.compile(), Ok(Compiled::Files { .. })));
    let git = Mapping {
        references: Some("tests/**/*-snapshots/**/*.png".into()),
        against: Some("git".into()),
        ..Mapping::default()
    };
    assert!(matches!(git.compile(), Ok(Compiled::Git { .. })));
    let bad = [
        Mapping { new: Some("out/{path}".into()), ..Mapping::default() },
        Mapping { references: Some("a/*.png".into()), ..Mapping::default() },
        Mapping { references: Some("a/*.png".into()), against: Some("main".into()), ..Mapping::default() },
        Mapping { references: Some("a/{name}.png".into()), against: Some("git".into()), ..Mapping::default() },
        Mapping { new: Some("out/{path}".into()), reference: Some("refs/{name}".into()), ..Mapping::default() },
        Mapping { new: Some("../out/{path}".into()), reference: Some("refs/{path}".into()), ..Mapping::default() },
        Mapping {
            new: Some("o/{name}.png".into()),
            reference: Some("{dir}/r/{name}.png".into()),
            complete: true,
            ..Mapping::default()
        },
        Mapping {
            references: Some("a/*.png".into()),
            against: Some("git".into()),
            complete: true,
            ..Mapping::default()
        },
    ];
    let complete = Mapping {
        new: Some("o/{path}".into()),
        reference: Some("r/{path}".into()),
        complete: true,
        ..Mapping::default()
    };
    assert!(matches!(complete.compile(), Ok(Compiled::Files { complete: Some(_), .. })));
    for m in bad {
        assert!(m.compile().is_err(), "{m:?}");
    }
    let config = Config::from_yaml("local:\n  snapshots:\n    - new: out/{path}\n      reference: ../{path}\n");
    assert!(config.is_ok(), "a template is checked when it's filled, since `{{dir}}/..` is fine");
    for yaml in ["local: {results: ../x}\n", "local: {results: /tmp/x}\n", "local: {snapshots: [{new: a}]}\n"] {
        assert!(Config::from_yaml(yaml).is_err(), "{yaml}");
    }
}

#[test]
fn compare_page_prefers_the_reference_then_variants() {
    let (white, black, dirty) = (png([255; 4], 0), png([0, 0, 0, 255], 0), png([255; 4], 5));
    let exact = DiffOptions::EXACT;
    let none = ImageMask::default();

    let refs = [Accepted { variant: None, bytes: &white }, Accepted { variant: Some(2), bytes: &black }];
    let r = compare_page(&white, &refs, exact, &none, None).unwrap().0;
    assert_eq!((r.state, r.variant), (State::Unchanged, None));
    let r = compare_page(&black, &refs, exact, &none, None).unwrap().0;
    assert_eq!((r.state, r.variant), (State::Variant, Some(2)));

    let r = compare_page(&dirty, &refs, exact, &none, None).unwrap().0;
    assert_eq!(r.state, State::Changed);
    assert_eq!(r.diff.as_ref().unwrap().changed_pixels, 5, "the diff is against the reference, not the variant");
    let (_, overlay) = compare_page(&dirty, &refs, exact, &none, None).unwrap();
    assert!(overlay.is_some_and(|png| png.starts_with(b"\x89PNG")), "a change has its overlay");

    let r = compare_page(&dirty, &refs, exact, &none, Some(MaxChanged::Pixels(5))).unwrap().0;
    assert_eq!(r.state, State::WithinTolerance);
    assert_eq!(r.diff.unwrap().changed_pixels, 5, "a page that passes by a diff carries it");

    let r = compare_page(&white, &[], exact, &none, None).unwrap().0;
    assert_eq!(r.state, State::Added);
}

#[test]
fn rules_follow_the_file_then_the_kind() {
    assert_eq!(Rules::default().options("a", Kind::Image).threshold, DiffOptions::SCREENSHOT.threshold);
    assert!(Rules::default().options("a", Kind::Image).ignore_anti_aliasing);
    assert_eq!(Rules::default().options("a", Kind::Pdf).threshold, 0.0);
    let config = Config::from_yaml(
        "threshold: {\"pdfs/**\": 0.2}\nmax_changed: 10px\nlocal: {results: out}\n\
         ignore: [{snapshots: \"a\", region: {top: 4}}]\n",
    )
    .unwrap();
    let rules = Rules { config: Some(&config) };
    assert!((rules.options("pdfs/x", Kind::Pdf).threshold - 0.2).abs() < 1e-9);
    assert_eq!(rules.options("other", Kind::Pdf).threshold, 0.0);
    assert_eq!(rules.max_changed("x"), Some(MaxChanged::Pixels(10)));
    assert_eq!(rules.screenshot_max_changed("x"), MaxChanged::Pixels(10));
    // A screenshot with no tolerance set gets the few pixels the hosted service allows; a PDF none.
    assert_eq!(Rules::default().screenshot_max_changed("x"), crate::tolerance::SCREENSHOT_DEFAULT);
    assert_eq!(Rules::default().max_changed("x"), None);
    assert_eq!(rules.mask("a").resolve(40, 30).len(), 1);
    assert!(rules.mask("b").resolve(40, 30).is_empty());
    assert_eq!(config.local.unwrap().results.as_deref(), Some("out"));
}

#[test]
fn snapshot_state_needs_approval_when_any_page_does() {
    use State::*;
    assert_eq!(snapshot_state(&[Unchanged, Unchanged]), Unchanged);
    assert_eq!(snapshot_state(&[Unchanged, Masked]), Masked);
    assert_eq!(snapshot_state(&[Variant, Masked]), Variant);
    assert_eq!(snapshot_state(&[Unchanged, Added]), Changed);
    assert_eq!(snapshot_state(&[Added, Added]), Added);
    assert_eq!(snapshot_state(&[Removed]), Removed);
    assert!(!Changed.passes() && WithinTolerance.passes());
}

#[cfg(unix)]
#[test]
fn refuse_links_finds_a_link_anywhere_on_the_way() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("refs");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    assert!(refuse_links(&root, &root.join("a/new.png")).is_ok(), "a file that doesn't exist yet");
    assert!(refuse_links(&root, &root.join("missing/dir/new.png")).is_ok());
    std::os::unix::fs::symlink(outside.join("bashrc"), root.join("a/page.png")).unwrap();
    assert!(refuse_links(&root, &root.join("a/page.png")).unwrap_err().contains("symbolic link"));
    std::os::unix::fs::symlink(&outside, root.join("linked.pdf")).unwrap();
    assert!(refuse_links(&root, &root.join("linked.pdf/page-1.png")).is_err(), "a linked folder on the way");
    assert!(refuse_links(&root, &outside.join("x.png")).unwrap_err().contains("isn't in"));
    assert!(refuse_links(&root, &root.join("../outside/x.png")).unwrap_err().contains("isn't in"), "`..` climbs out");
    let linked_root = dir.path().join("refs-link");
    std::os::unix::fs::symlink(&root, &linked_root).unwrap();
    assert!(refuse_links(&linked_root, &linked_root.join("a/new.png")).is_err(), "the root itself");
    std::fs::write(root.join("a/real.png"), b"x").unwrap();
    std::os::unix::fs::symlink(outside.join("bashrc"), root.join("a/real.v2.png")).unwrap();
    assert!(variants(&root.join("a/real.png")).is_empty(), "a linked variant is left out");
}
