//! Tests of [`super`]: a licence file that is several licences one after another.

use serde_json::json;

use super::*;
use crate::forge::open_source::Status;

/// @napi-rs/canvas's LICENSE (Brooooooklyn/canvas), as it is: MIT, "---", a heading, Chromium's BSD-3-Clause.
const CANVAS: &str = include_str!("licences/napi-rs-canvas-LICENSE");

fn status(text: &str) -> Status {
    let file = LicenceFile { path: "LICENSE".into(), text: text.into() };
    let noassertion = json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    Status::of(&noassertion, Some(&file.read().expect("the licence texts load")))
}

#[test]
fn a_licence_file_of_two_osi_licences_one_after_another_is_open_source() {
    assert_eq!(parts(CANVAS), Some(vec!["MIT", "BSD-3-Clause"]));
    let s = status(CANVAS);
    assert!(s.open_source, "{s:?}");
    assert_eq!(s.note, "Public, MIT, read from LICENSE, which holds MIT, then BSD-3-Clause one after another.");
    // With Windows line ends, and with no separator or heading: blank lines between are enough.
    assert_eq!(parts(&CANVAS.replace('\n', "\r\n")), Some(vec!["MIT", "BSD-3-Clause"]));
    let mit = &CANVAS[..CANVAS.find("---").unwrap()];
    let bsd = &CANVAS[CANVAS.find("Copyright 2015").unwrap()..];
    assert_eq!(parts(&format!("{mit}\n\n{bsd}")), Some(vec!["MIT", "BSD-3-Clause"]));
    assert_eq!(parts(&format!("{mit}\n***\n\n{mit}")), Some(vec!["MIT", "MIT"]));
    // A BSD licence alone, its holder named in its clauses as Chromium's is.
    assert_eq!(parts(bsd), Some(vec!["BSD-3-Clause"]));
    assert!(status(bsd).note.contains("its copyright holder named in its clauses"));
}

/// Words anywhere that aren't the licences, their notices, separators or a plain heading could restrict them: the file
/// doesn't count.
#[test]
fn anything_else_in_the_file_and_it_doesnt_count() {
    let changed = [
        // A condition between the parts, or after the last.
        CANVAS.replacen("---\n", "---\n\nCommercial use of this software is prohibited.\n\n", 1),
        format!("{CANVAS}\nThis software may not be used by companies.\n"),
        // A heading that adds a condition, or that names no licence.
        CANVAS.replacen(
            "used under the Chromium license:",
            "used under the Chromium license, for personal use only:",
            1,
        ),
        CANVAS.replacen("used under the Chromium license:", "which you may not redistribute:", 1),
        CANVAS.replacen(
            "is Chromium's broken-image icon",
            "is, for personal use only, Chromium's broken-image icon",
            1,
        ),
        // A licence's words changed.
        CANVAS.replacen("Redistributions in binary form", "Redistributions in no form", 1),
        CANVAS.replacen("to deal\nin the Software without restriction", "to deal\nin the Software", 1),
        // The holder's place holding terms, or too many words.
        CANVAS.replacen("Neither the name of Google LLC", "Neither the name of Google LLC for noncommercial use", 1),
        CANVAS.replacen(
            "Neither the name of Google LLC",
            "Neither the name of Google LLC or of its parents subsidiaries affiliates officers or agents",
            1,
        ),
        // Struck-out text.
        CANVAS.replacen("---", "~~ Redistribution is permitted ~~\n\n---", 1),
    ];
    for text in changed {
        assert_eq!(parts(&text), None, "{text}");
        assert!(!status(&text).open_source);
    }
    // A holder's place in a licence that isn't BSD isn't free.
    assert_eq!(parts(&CANVAS.replacen("AUTHORS OR COPYRIGHT HOLDERS", "ACME OR CONTRIBUTORS", 1)), None);
}
