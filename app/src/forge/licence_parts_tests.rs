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
    // Long notices above a later part: the window is counted from where they end.
    let notices = "Copyright 2015-2026 Many Other Kind People of Many Places\n".repeat(8)
        + "Copyright 2015 The Chromium Authors\n";
    assert_eq!(
        parts(&CANVAS.replacen("Copyright 2015 The Chromium Authors\n", &notices, 1)),
        Some(vec!["MIT", "BSD-3-Clause"])
    );
    // A BSD licence alone, its holder named in its clauses as Chromium's is.
    assert_eq!(parts(bsd), Some(vec!["BSD-3-Clause"]));
    assert_eq!(status(bsd).note, "Public, BSD-3-Clause, read from LICENSE.");
    // The licence's own words where it names its holder, and a name of several words with connectors.
    let template = bsd.replace("Google LLC", "the copyright holder").replace("COPYRIGHT OWNER", "COPYRIGHT HOLDER");
    assert_eq!(parts(&template), Some(vec!["BSD-3-Clause"]));
    for name in ["the Regents of the University of California", "Google Inc.", "John Q. Public", "Smith & Wesson"] {
        assert_eq!(parts(&bsd.replace("Google LLC", name)), Some(vec!["BSD-3-Clause"]), "{name}");
    }
    // A heading naming the licence under it by its own name.
    let named = CANVAS.replacen("used under the Chromium license:", "used under the BSD license:", 1);
    assert_eq!(parts(&named), Some(vec!["MIT", "BSD-3-Clause"]));
}

/// Words anywhere that aren't the licences, their notices, separators or a plain heading could restrict them: the file
/// doesn't count.
/// The canvas file with Chromium's BSD licence naming another holder.
fn holder_as(name: &str) -> String {
    CANVAS.replacen("Neither the name of Google LLC", &format!("Neither the name of {name}"), 1)
}

/// The canvas file with its heading replaced.
fn heading_as(heading: &str) -> String {
    let from = CANVAS.find("src/svg_doc").unwrap();
    let to = CANVAS.find("license:").unwrap() + "license:".len();
    format!("{}{heading}{}", &CANVAS[..from], &CANVAS[to..])
}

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
        // What the review found (6 Dec 2026): terms in a heading that avoid the terms words, a heading above the first
        // part (the project's own code then under no licence), a sentence where a BSD licence names its holder,
        // look-alike letters, and a line of symbols with no words.
        format!("src/x.png requires a royalty per copy to Acme, used under the MIT license:\n\n{CANVAS}"),
        format!("The logo in assets/logo.png, used under the MIT license:\n\n{CANVAS}"),
        CANVAS.replacen("used under the Chromium license:", "used under the Chromium license (royalty per copy):", 1),
        CANVAS.replacen(
            "Neither the name of Google LLC",
            "Neither the name of Acme who requires royalties from redistributors",
            1,
        ),
        CANVAS.replacen("PROVIDED BY THE COPYRIGHT HOLDERS", "PROVIDED BY ACME TO STUDENTS", 1),
        CANVAS.replacen("is Chromium's broken-image icon", "is, for n\u{43e}n-c\u{43e}mmercial us\u{435}, an icon", 1),
        CANVAS.replacen(
            "Neither the name of Google LLC",
            "Neither the name of ACME FOR N\u{41e}NC\u{41e}MMERCIAL US\u{415}",
            1,
        ),
        CANVAS.replacen("---\n", "---\n\u{1f6ab}\u{1f4b0}\n\n", 1),
        // The second review (6 Dec 2026): terms shaped as paths, headings and names in words neither list had,
        // a heading of another shape, capitalised prose and a sentence where the holder is named, and a disclaimer
        // naming someone other than the copyright holder.
        heading_as("only-for-students/x.png is an icon, used under the Chromium license:"),
        heading_as("Not/for/commercial/use is an icon, used under the Chromium license:"),
        heading_as("src/a.png is noncommercial.only, used under the Chromium license:"),
        heading_as("src/a.png needs payment on redistribution, used under the Chromium license:"),
        heading_as(
            "src/a.png is an icon (redistribution needs written consent of Acme), used under the Chromium license:",
        ),
        heading_as("src/a.png is an icon, used under the Acme Proprietary Evaluation license:"),
        CANVAS.replacen(
            "Neither the name of Google LLC",
            "Neither the name of Acme Demanding Payment On Each Redistribution",
            1,
        ),
        CANVAS.replacen(
            "Neither the name of Google LLC",
            "Neither the name of Acme. Redistribution Needs Written Consent.",
            1,
        ),
        CANVAS.replacen("PROVIDED BY THE COPYRIGHT HOLDERS", "PROVIDED BY ACME AGAINST PAYMENT", 1),
        CANVAS.replacen("SHALL THE COPYRIGHT\nOWNER", "SHALL ACME, STUDENTS AND CHARITIES. OTHERS OWE PAYMENT", 1),
        // The third review: a sentence after other punctuation or on the next line where the holder is named, and
        // headings that restrict in other words or name a licence other than the one under them.
        holder_as("Acme; Redistribution Banned In Russia"),
        holder_as("Acme! Redistribution Banned In Russia"),
        holder_as("Acme . Redistribution Banned In Russia"),
        holder_as("Acme (Redistribution Banned In Russia)"),
        holder_as("Acme\nRedistribution Banned In Russia"),
        holder_as("Acme Co. Redistribution Banned In Russia"),
        heading_as("src/a.png is banned in Russia, used under the Chromium license:"),
        heading_as("src/a.png is unlicensed outside Europe, used under the Chromium license:"),
        heading_as("everything/else is all rights reserved, used under the Chromium license:"),
        heading_as("src/a.png is an icon, used under the Server Side Public license:"),
        heading_as("src/a.png is an icon, used under the Elastic license:"),
        // The final review: a copyright line repeating a heading's licence name isn't the licence's project.
        heading_as("src/a.png is an icon, used under the Elastic license:").replacen(
            "Copyright 2015 The Chromium Authors",
            "Copyright 2015 Elastic",
            1,
        ),
        // Struck-out text.
        CANVAS.replacen("---", "~~ Redistribution is permitted ~~\n\n---", 1),
    ];
    for text in changed {
        assert_eq!(parts(&text), None, "{text}");
        assert!(!status(&text).open_source);
    }
    // Never a panic: a lone carriage return with a non-ASCII line (`without_notices` drops what `lines` reads as one).
    assert_eq!(parts("\u{e9}\r\r\nx"), None);
    // Fast whatever the file: many parts, or one licence then a long tail.
    let mit = &CANVAS[..CANVAS.find("---").unwrap()];
    let started = std::time::Instant::now();
    assert_eq!(parts(&format!("{mit}\n").repeat(200)), None);
    assert_eq!(parts(&format!("{mit}\n{}", "x\n".repeat(100_000))), None);
    assert_eq!(parts(&format!("{mit}\n{}\n", "x ".repeat(115_000))), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
    // A holder's place in a licence that isn't BSD isn't free.
    assert_eq!(parts(&CANVAS.replacen("AUTHORS OR COPYRIGHT HOLDERS", "ACME OR CONTRIBUTORS", 1)), None);
}
