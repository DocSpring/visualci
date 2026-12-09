//! Tests of [`super`]: the licence a manifest names, with bundled code's notices after it.

use super::*;

/// 3Dmol.js's LICENSE (3dmol/3Dmol.js), as it is: two lines, BSD-3-Clause, then GLmol's, Three.js's and jQuery's
/// notices (Three.js's and jQuery's with the MIT licence), and a last line naming BSD-3-Clause.
const THREEDMOL: &str = include_str!("licences/3dmol-LICENSE");
const PROJECT: &str = "3Dmol.js";

fn read(text: &str) -> Option<&'static str> {
    licence(text, PROJECT, "BSD-3-Clause")
}

#[test]
fn the_licence_the_manifest_names_with_bundled_codes_notices_after_it_counts() {
    assert_eq!(read(THREEDMOL), Some("BSD-3-Clause"));
    let file = LicenceFile { path: "LICENSE".into(), text: THREEDMOL.into() };
    assert_eq!(
        super::read(&file, PROJECT, "package.json", &["BSD-3-Clause"]),
        Some(("BSD-3-Clause", "LICENSE and package.json".into()))
    );
    // The licence alone, Windows line ends, the repository's name written otherwise.
    let bsd = &THREEDMOL[THREEDMOL.find("\tCopyright (c) 2014").unwrap()..THREEDMOL.find("* GLmol").unwrap()];
    assert_eq!(read(bsd), Some("BSD-3-Clause"));
    assert_eq!(read(&THREEDMOL.replace('\n', "\r\n")), Some("BSD-3-Clause"));
    assert_eq!(licence(THREEDMOL, "3dmol-js", "BSD-3-Clause"), Some("BSD-3-Clause"));
}

#[test]
fn any_other_sentence_around_it_and_it_doesnt_count() {
    let mit = THREEDMOL.find("* Three.js").unwrap();
    let changed = [
        // Sentences above or after it, in words the checks' lists don't have.
        format!("{THREEDMOL}\nRedistribution requires our written consent."),
        format!("{THREEDMOL}\nThe above applies to version 1. Later versions are proprietary."),
        format!("{THREEDMOL}\nCommercial use requires a paid licence."),
        format!("This repository is proprietary and confidential. It contains code from:\n{THREEDMOL}"),
        format!("Free for personal use.\n{THREEDMOL}"),
        format!("{}Redistribution needs our OK.\n\n{}", &THREEDMOL[..mit], &THREEDMOL[mit..]),
        // The sentence above names another licence than the manifest, or another project.
        THREEDMOL.replacen("under a BSD-3-Clause license", "under the Elastic License 2.0", 1),
        THREEDMOL.replacen("3Dmol.js incorporates", "Acme incorporates", 1),
        // Terms in a notice line, or in a bundled licence's text.
        THREEDMOL.replacen("License: dual license of MIT or LGPL3", "License: for personal use only", 1),
        THREEDMOL.replacen("free of charge", "for a fee", 1),
        // The licence's own words changed, hidden text, a zero-width space or a look-alike letter.
        THREEDMOL.replacen("with or without", "without", 1),
        THREEDMOL.replacen("3Dmol.js incorporates", "~~3Dmol.js~~ incorporates", 1),
        format!("{THREEDMOL}\nFor per\u{200B}sonal u\u{200B}se on\u{200B}ly."),
        format!("{THREEDMOL}\nN\u{043E}t for resale."),
        // A restriction written as a credit's name, a licence line's name, a heading or a copyright line.
        format!("{THREEDMOL}\nNoncommercial Use Only"),
        format!("{THREEDMOL}\nAll Rights Reserved"),
        format!("{THREEDMOL}\nCommercial-use-requires-a-paid-licence Contact-sales"),
        THREEDMOL.replacen("License: dual license of MIT or LGPL3", "License: MIT-noncommercial-use-only", 1),
        THREEDMOL.replacen("License: dual license of MIT or LGPL3", "License: BSD-like", 1),
        format!("{THREEDMOL}\n* Commons Clause\nhttps://commonsclause.com/"),
        format!("{THREEDMOL}\n* PolyForm Shield (1.0.0)"),
        format!("{THREEDMOL}\nCopyright 2024 Acme (noncommercial only)"),
        format!("{THREEDMOL}\nCopyright 2024 Acme, redistribution requires written consent"),
        // Too many lines above it.
        format!("{}{THREEDMOL}", "Copyright (c) 2020 Someone\n".repeat(MOST_LINES)),
    ];
    for (i, text) in changed.iter().enumerate() {
        assert_eq!(read(text), None, "change {i}");
    }
    // The manifest names a licence the file doesn't have, or one that isn't OSI-approved.
    assert_eq!(licence(THREEDMOL, PROJECT, "MIT"), None, "MIT is only the bundled code's");
    assert_eq!(licence(THREEDMOL, PROJECT, "Apache-2.0"), None);
    assert_eq!(licence(THREEDMOL, PROJECT, "CC-BY-NC-4.0"), None);
}

/// A file made to be costly (MIT, then thousands of paragraphs that are no notice's lines but end as MIT does) is given
/// up on after MOST_READS detections. The work is counted, not timed, so a slow runner can't fail it.
#[test]
fn a_costly_file_is_given_up_on() {
    let mit =
        &THREEDMOL[THREEDMOL.find("     Permission is hereby granted").unwrap()..THREEDMOL.find("* jQuery").unwrap()];
    let detections = |text: &str| {
        DETECTED.with(|c| c.set(0));
        assert_eq!(licence(text, PROJECT, "MIT"), None);
        DETECTED.with(std::cell::Cell::get)
    };
    // Short paragraphs: dozens of stretches have a licence's length and ending, and the guard stops it at MOST_READS
    // (without it, 53).
    let text = format!("{mit}\n{}", "it is in the software\n\n".repeat(10_000));
    assert_eq!(detections(&text), MOST_READS);
    // Long paragraphs that aren't notices, each ending as MIT does: none has the word count of a licence that ends so,
    // so nothing reaches detection.
    let long = format!("{} in the software\n\n", "it is a long line of words ".repeat(110));
    let text = format!("{mit}\n{}", long.repeat(80));
    assert_eq!(detections(&text), 0);
}

#[test]
fn a_noassertion_repository_whose_manifest_the_file_bears_out_is_open_source() {
    use crate::forge::open_source::Status;
    let file = LicenceFile { path: "LICENSE".into(), text: THREEDMOL.into() };
    let repo = serde_json::json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    let status = |manifest| Status::of(&repo, file.read_with(&[], Some(PROJECT), manifest).as_ref());
    let s = status(Some(("package.json", &["BSD-3-Clause"])));
    assert!(s.open_source, "{s:?}");
    assert_eq!(s.note, "Public, BSD-3-Clause, read from LICENSE and package.json.");
    // Without a manifest naming it, the file alone isn't a licence word for word.
    assert!(!status(None).open_source);
    // A manifest's choice: each OSI option is tried, not only the first.
    let s = status(Some(("composer.json", &["GPL-2.0-only", "BSD-3-Clause"])));
    assert!(s.open_source, "{s:?}");
    assert!(!status(Some(("composer.json", &["GPL-2.0-only", "MIT"]))).open_source);
}
