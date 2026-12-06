//! Tests of [`super`]: a licence file that offers a choice of licences.

use serde_json::json;

use super::*;
use crate::forge::open_source::Status;

/// Slint's LICENSE.md (slint-ui/slint) and its LICENSES/GPL-3.0-only.txt, as they are.
const SLINT: &str = include_str!("licences/slint-LICENSE.md");
const GPL3: &str = include_str!("licences/slint-GPL-3.0-only.txt");

fn file(path: &str, text: &str) -> LicenceFile {
    LicenceFile { path: path.into(), text: text.into() }
}

fn status(text: &str, beside: &[LicenceFile]) -> Status {
    let noassertion = json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    let read = file("LICENSE.md", text).read_with(beside).expect("the licence texts load");
    Status::of(&noassertion, Some(&read))
}

#[test]
fn a_choice_of_licences_with_an_osi_one_in_the_repository_is_open_source() {
    let paths: Vec<String> = options("LICENSE.md", SLINT).unwrap().into_iter().map(|c| c.path).collect();
    assert_eq!(
        paths,
        [
            "LICENSES/LicenseRef-Slint-Royalty-free-2.0.md",
            "LICENSES/GPL-3.0-only.txt",
            "LICENSES/LicenseRef-Slint-Software-3.0.md"
        ]
    );
    let gpl = [file("LICENSES/GPL-3.0-only.txt", GPL3)];
    let s = status(SLINT, &gpl);
    assert!(s.open_source, "{s:?}");
    assert_eq!(
        s.note,
        "Public, GPL-3.0-only, read from the choice of licences in LICENSE.md, with GPL-3.0-only's text in \
         LICENSES/GPL-3.0-only.txt."
    );
    // A licence file in a folder links from there.
    assert_eq!(options("docs/LICENSE.md", SLINT).unwrap()[1].path, "docs/LICENSES/GPL-3.0-only.txt");
}

#[test]
fn without_an_osi_option_whose_text_is_there_and_adds_nothing_it_doesnt_count() {
    let gpl = [file("LICENSES/GPL-3.0-only.txt", GPL3)];
    let cases = [
        // The OSI option's text isn't in the repository, or isn't the licence word for word.
        (SLINT.to_string(), Vec::new()),
        (SLINT.to_string(), vec![file("LICENSES/GPL-3.0-only.txt", &GPL3.replacen("convey", "sell", 3))]),
        // Its item narrows it.
        (SLINT.replacen("as well as for embedded systems.", "for non-commercial use only.", 1), gpl.to_vec()),
        (
            SLINT.replacen("Permits use in **open source", "Permits use, except by companies, in **open source", 1),
            gpl.to_vec(),
        ),
        // Not a choice: all of them, or no choice sentence.
        (
            SLINT.replacen(
                "under ***any*** of the following licenses, at your choice:",
                "under all of these licenses:",
                1,
            ),
            gpl.to_vec(),
        ),
        // The link leaves the repository.
        (SLINT.replacen("(LICENSES/GPL-3.0-only.txt)", "(https://www.gnu.org/licenses/gpl-3.0.txt)", 1), gpl.to_vec()),
        (SLINT.replacen("(LICENSES/GPL-3.0-only.txt)", "(../LICENSES/GPL-3.0-only.txt)", 1), gpl.to_vec()),
        // Hidden text.
        (format!("<!-- not really -->\n{SLINT}"), gpl.to_vec()),
    ];
    for (n, (text, beside)) in cases.into_iter().enumerate() {
        let s = status(&text, &beside);
        assert!(!s.open_source, "case {n}: {s:?}");
    }
    // Only the OSI option counts: a choice of two licences that aren't OSI doesn't, whatever their files hold.
    let two = "You may use it under either of the following licenses, at your option:\n\n\
        1. [Ours](LICENSES/ours.md) - free.\n2. [Commercial](LICENSES/commercial.md) - paid.\n";
    assert_eq!(options("LICENSE.md", two).map(|o| o.len()), Some(2));
    assert!(!status(two, &[file("LICENSES/ours.md", "Do what you like, but not commercially.")]).open_source);
}
