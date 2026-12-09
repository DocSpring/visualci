//! Tests of [`super`]: a choice of the GPL beside the project's own terms, in Ruby's shape.

use super::*;

/// Prawn's LICENSE, COPYING, GPLv2 and GPLv3 (prawnpdf/prawn), as they are.
const PRAWN: &str = include_str!("licences/prawn-LICENSE");
const PRAWN_COPYING: &str = include_str!("licences/prawn-COPYING");
const GPL2: &str = include_str!("licences/prawn-GPLv2");
const GPL3: &str = include_str!("licences/prawn-GPLv3");

fn file(path: &str, text: &str) -> LicenceFile {
    LicenceFile { path: path.into(), text: text.into() }
}

fn prawn() -> LicenceFile {
    file("LICENSE", PRAWN)
}

#[test]
fn prawns_licence_offers_gplv2_or_gplv3_with_their_texts_beside_it() {
    assert_eq!(grant(PRAWN), Some(vec!["GPL-2.0", "GPL-3.0"]));
    let beside = [file("COPYING", PRAWN_COPYING), file("GPLv2", GPL2), file("GPLv3", GPL3)];
    let (id, via) = read(&prawn(), &beside).unwrap();
    assert_eq!(id, "GPL-2.0-only");
    assert_eq!(via, "the choice of the GPL in LICENSE, with GPL-2.0-only's text in GPLv2");
    // GPLv3's text alone is enough: one OSI choice.
    assert_eq!(read(&prawn(), &beside[2..]).map(|(id, _)| id), Some("GPL-3.0-only"));
    // Through the whole reader, as the daily check reads it.
    let found = prawn().read_with(&beside, Some("prawn"), None).unwrap();
    assert_eq!((found.found.id, found.found.exact), ("GPL-2.0-only", true));
}

#[test]
fn the_offer_counts_only_with_a_gpls_text_in_the_repository() {
    assert!(read(&prawn(), &[]).is_none());
    assert!(read(&prawn(), &[file("COPYING", PRAWN_COPYING)]).is_none());
    // Another licence's text, or a GPL changed, isn't it.
    let mit = file("GPLv2", spdx::license_id("MIT").unwrap().text());
    assert!(read(&prawn(), &[mit]).is_none());
    let changed = GPL2.replacen("You may charge a fee", "You may not charge a fee", 1);
    assert_ne!(changed, GPL2, "the GPL's wording changed");
    assert!(read(&prawn(), &[file("GPLv2", &changed)]).is_none());
    // An offer of only GPLv3 doesn't take GPLv2's text.
    let only3 = PRAWN.replacen("GPLv2\nor GPLv3 (see GPLv2 and GPLv3 files)", "GPLv3 (see GPLv3 file)", 1);
    assert_ne!(only3, PRAWN, "Prawn's wording changed");
    assert_eq!(grant(&only3), Some(vec!["GPL-3.0"]));
    assert!(read(&file("LICENSE", &only3), &[file("GPLv2", GPL2)]).is_none());
}

#[test]
fn rubys_wordings_offer_the_gpl() {
    let offer =
        |s: &str| grant(&format!("Copyright Someone.\n\nYou can redistribute it and/or modify it {s}:\n\n  1. …"));
    assert_eq!(
        offer("under either the terms of the GPL (see the file COPYING), or the conditions below"),
        Some(vec!["GPL-2.0", "GPL-3.0"])
    );
    assert_eq!(
        offer("under either the terms of the GPL version 2 (see the file GPL), or the conditions below"),
        Some(vec!["GPL-2.0"])
    );
    // Anything but a GPL among the options, or another sentence: none.
    assert_eq!(offer("under either the terms of the 2-clause BSDL (see the file BSDL), or the conditions below"), None);
    assert_eq!(offer("under either the terms of the GPLv2 for nonprofits, or the conditions below"), None);
    assert_eq!(offer("under the conditions below"), None);
    // Further down, after a project's own terms, it quotes a bundled library's offer.
    let terms = "Acme Viewer may be used only by licensees of Acme under their agreement with Acme. ".repeat(10);
    assert_eq!(grant(&format!("{terms}\n\n{PRAWN}")), None);
    // Struck out, it's taken back.
    assert_eq!(grant(&format!("~~{PRAWN}~~")), None);
}
