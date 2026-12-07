//! Tests of [`super`]: an OSI licence under a line saying so.

use serde_json::json;

use super::*;
use crate::forge::open_source::Status;

/// alphaTab's LICENSE (CoderLine/alphaTab), as it is: three lines, then the Mozilla Public License 2.0.
const ALPHATAB: &str = include_str!("licences/alphatab-LICENSE");

/// [`licence`] for alphaTab's repository.
fn read(text: &str) -> Option<&'static str> {
    licence(text, "alphatab")
}

fn status(text: &str) -> Status {
    let file = LicenceFile { path: "LICENSE".into(), text: text.into() };
    let noassertion = json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    Status::of(&noassertion, Some(&file.read_with(&[], Some("alphatab"), None).expect("the licence texts load")))
}

#[test]
fn an_osi_licence_under_a_line_saying_so_is_open_source() {
    assert_eq!(read(ALPHATAB), Some("MPL-2.0"));
    let s = status(ALPHATAB);
    assert!(s.open_source, "{s:?}");
    assert_eq!(s.note, "Public, MPL-2.0, read from LICENSE, under a line saying so.");
    // The licence named in full, the lines below it instead, Windows line ends.
    let (above, mpl) = ALPHATAB.split_at(ALPHATAB.find("Mozilla Public License Version 2.0").unwrap());
    // Its MPL-2.0 is word for word but for Exhibit A's `http://` link (SPDX's has `https://`).
    assert!(detect(mpl).expect("the licence texts load").exact);
    let full = ALPHATAB.replacen("under MPL-2.0.", "under the Mozilla Public License 2.0.", 1);
    assert_eq!(read(&full), Some("MPL-2.0"));
    let below = above.replace("Copyright © 2025, Daniel Kuschny and Contributors, All rights reserved.\n", "");
    assert_eq!(read(&format!("{mpl}\n{below}")), Some("MPL-2.0"));
    assert_eq!(read(&ALPHATAB.replace('\n', "\r\n")), Some("MPL-2.0"));
    // Other pointers of the same shape.
    // The repository's name however it's written.
    assert_eq!(licence(ALPHATAB, "alpha-tab"), Some("MPL-2.0"));
    assert_eq!(licence(ALPHATAB, "alphaTab.js"), None, "another name");
    // Other pointers of the same shape count; one naming a free path, or not for details, doesn't.
    for (pointer, counts) in [
        ("See the LICENSE file for more details.", true),
        ("Please refer to the LICENSE files of each module for more information.", true),
        ("See the LICENSE file in packages/core/ for more details.", false),
        ("Check the LICENSE files in commercial/ for further details.", false),
        ("Read the COPYING files for details.", false),
    ] {
        let text =
            ALPHATAB.replacen("Check the LICENSE files of the individual packages for further details.", pointer, 1);
        assert_eq!(read(&text).is_some(), counts, "{pointer}");
    }
}

#[test]
fn a_line_that_adds_or_changes_anything_and_it_doesnt_count() {
    let pointer = "Check the LICENSE files of the individual packages for further details.";
    let changed = [
        // The line saying so adds terms, or names another licence than the one below it.
        ALPHATAB.replacen("under MPL-2.0.", "under MPL-2.0 for non-commercial use.", 1),
        ALPHATAB.replacen("under MPL-2.0.", "under MIT.", 1),
        ALPHATAB.replacen("alphaTab is licensed", "alphaTab Personal Edition is licensed", 1),
        // The line names someone or something other than the project: a group, an edition.
        ALPHATAB.replacen("alphaTab is licensed", "Students are licensed", 1),
        ALPHATAB.replacen("alphaTab is licensed", "Nobody is licensed", 1),
        ALPHATAB.replacen("alphaTab is licensed", "Version 1.0 is licensed", 1),
        // Another sentence anywhere around it, or a pointer to files of another kind.
        ALPHATAB.replacen(pointer, &format!("{pointer}\nCommercial use requires a paid licence."), 1),
        ALPHATAB.replacen(pointer, "Check the LICENSE files of the commercial packages for further details.", 1),
        format!("{ALPHATAB}\nNot for use in weapons."),
        // No line saying which licence: only the pointer and the copyright.
        ALPHATAB.replacen("alphaTab is licensed under MPL-2.0.\n", "", 1),
        // The licence's words changed, or hidden text.
        ALPHATAB.replacen("means each individual or legal entity", "means each company", 1),
        ALPHATAB.replacen("under MPL-2.0.", "under MPL-2.0. ~~or not~~", 1),
    ];
    for (i, text) in changed.iter().enumerate() {
        assert_eq!(read(text), None, "change {i}");
        assert!(!status(text).open_source, "change {i}");
    }
    // Too many lines around it.
    let many = format!("{}{ALPHATAB}", format!("{pointer}\n").repeat(MOST_LINES));
    assert_eq!(read(&many), None);
}
