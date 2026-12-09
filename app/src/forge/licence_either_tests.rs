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
    assert_eq!(grant(PRAWN, Some("prawn")), Some(vec!["GPL-2.0", "GPL-3.0"]));
    let beside = [file("COPYING", PRAWN_COPYING), file("GPLv2", GPL2), file("GPLv3", GPL3)];
    let (id, via) = read(&prawn(), &beside, Some("prawn")).unwrap();
    assert_eq!(id, "GPL-2.0-only");
    assert_eq!(via, "the choice of the GPL in LICENSE, with GPL-2.0-only's text in GPLv2");
    // GPLv3's text alone is enough: one OSI choice.
    assert_eq!(read(&prawn(), &beside[2..], Some("prawn")).map(|(id, _)| id), Some("GPL-3.0-only"));
    // Through the whole reader, as the daily check reads it.
    let found = prawn().read_with(&beside, Some("prawn"), None).unwrap();
    assert_eq!((found.found.id, found.found.exact), ("GPL-2.0-only", true));
}

#[test]
fn the_offer_counts_only_with_a_gpls_text_in_the_repository() {
    assert!(read(&prawn(), &[], Some("prawn")).is_none());
    assert!(read(&prawn(), &[file("COPYING", PRAWN_COPYING)], Some("prawn")).is_none());
    // Another licence's text, or a GPL changed, isn't it.
    let mit = file("GPLv2", spdx::license_id("MIT").unwrap().text());
    assert!(read(&prawn(), &[mit], Some("prawn")).is_none());
    let changed = GPL2.replacen("You may charge a fee", "You may not charge a fee", 1);
    assert_ne!(changed, GPL2, "the GPL's wording changed");
    assert!(read(&prawn(), &[file("GPLv2", &changed)], Some("prawn")).is_none());
    // An offer of only GPLv3 doesn't take GPLv2's text.
    let only3 = PRAWN.replacen("GPLv2\nor GPLv3 (see GPLv2 and GPLv3 files)", "GPLv3 (see GPLv3 file)", 1);
    assert_ne!(only3, PRAWN, "Prawn's wording changed");
    assert_eq!(grant(&only3, Some("prawn")), Some(vec!["GPL-3.0"]));
    assert!(read(&file("LICENSE", &only3), &[file("GPLv2", GPL2)], Some("prawn")).is_none());
}

#[test]
fn rubys_wordings_offer_the_gpl() {
    let offer = |s: &str| {
        grant(&format!("Copyright Someone.\n\nYou can redistribute it and/or modify it {s}:\n\n  1. …"), None)
    };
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
    assert_eq!(grant(&format!("{terms}\n\n{PRAWN}"), Some("prawn")), None);
    // Struck out, it's taken back.
    assert_eq!(grant(&format!("~~{PRAWN}~~"), Some("prawn")), None);
}

#[test]
fn the_offer_opens_the_file_and_offers_the_project_itself() {
    let offer = "You can redistribute foo and/or modify it under either the terms of the GPLv2 (see COPYING), or the \
        conditions below:";
    let foo = |before: &str| grant(&format!("{before}{offer}"), Some("foo"));
    assert_eq!(foo(""), Some(vec!["GPL-2.0"]));
    assert_eq!(foo("Foo\n\nCopyright (c) 2020 Jane Doe\n\n"), Some(vec!["GPL-2.0"]));
    // A reservation or an exception before it isn't an opening.
    assert_eq!(foo("All rights reserved except vendor/foo. "), None);
    assert_eq!(foo("Foo may be used only by Acme's customers. "), None);
    // The subject is "it" or the repository's name, not another thing.
    assert_eq!(grant(offer, Some("bar")), None);
    assert_eq!(grant(offer, None), None);
    let vendored = offer.replace("redistribute foo", "redistribute vendor foo");
    assert_eq!(grant(&vendored, Some("foo")), None);
    // Prawn's siblings name themselves the same way: PDF::Core in prawnpdf/pdf-core.
    let pdf_core = PRAWN.replacen("redistribute Prawn", "redistribute PDF::Core", 1);
    assert_eq!(grant(&pdf_core, Some("pdf-core")), Some(vec!["GPL-2.0", "GPL-3.0"]));
}

#[test]
fn the_gpls_text_may_follow_the_offer_in_the_same_file() {
    let both = file("LICENSE", &format!("{PRAWN}\n\n{GPL3}"));
    let (id, via) = read(&both, &[], Some("prawn")).unwrap();
    assert_eq!(
        (id, via.as_str()),
        ("GPL-3.0-only", "the choice of the GPL in LICENSE, with GPL-3.0-only's text in LICENSE")
    );
}
