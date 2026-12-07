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
    let read = file("LICENSE.md", text).read_with(beside, None, None).expect("the licence texts load");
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
    // Words that only contain a retracting one, a registered trademark and an exception don't refuse it.
    let ordinary = format!(
        "{SLINT}\nSlint is a registered trademark of SixtyFPS GmbH. The standalone viewer keeps its font exception.\n"
    );
    assert!(status(&ordinary, &gpl).open_source);
    // A link naming the family with a version, or as a word.
    let mit = [file("LICENSES/MIT.txt", include_str!("licences/pdfmake-LICENSE"))];
    for name in ["MIT", "MITv2 terms", "The MIT License"] {
        let one = format!(
            "You can use Acme under any of the following licenses, at your choice:\n\n1. [{name}](LICENSES/MIT.txt) - free.\n"
        );
        assert!(status(&one, &mit).open_source, "{name}");
    }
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
        // The review (6 Dec 2026): the choice offered for part of the project or by nobody, taken back after the list,
        // narrowed on an item's next line or paragraph or in other words, words hidden as HTML references, a link
        // naming another licence, and terms added to the GPL's text before its sections or after them.
        (
            SLINT.replacen("You can use the Slint framework under", "The icons in assets/ may be used under", 1),
            gpl.to_vec(),
        ),
        (SLINT.replacen("You can use the Slint framework under", "You can use assets/icons under", 1), gpl.to_vec()),
        (SLINT.replacen("You can use the Slint framework", "Nobody may use this software", 1), gpl.to_vec()),
        (
            SLINT.replacen(
                "### What This Means",
                "Notwithstanding the above, the GPL option is for registered non-profits alone.\n\n### What This Means",
                1,
            ),
            gpl.to_vec(),
        ),
        (
            SLINT.replacen("as well as for embedded systems.", "as well as\nfor non-profits, never commercially.", 1),
            gpl.to_vec(),
        ),
        (
            SLINT.replacen(
                "as well as for embedded systems.",
                "as well as for embedded systems.\n\n   Not for companies.",
                1,
            ),
            gpl.to_vec(),
        ),
        (
            SLINT.replacen(
                "as well as for embedded systems.",
                "for personal and academic use, with the additional terms in [TERMS.md](TERMS.md).",
                1,
            ),
            gpl.to_vec(),
        ),
        (SLINT.replacen("as well as for embedded systems.", "N&#79;T for business use.", 1), gpl.to_vec()),
        (SLINT.replacen("[GNU GPLv3]", "[Acme Source-Available License]", 1), gpl.to_vec()),
        (
            SLINT.to_string(),
            vec![file(
                "LICENSES/GPL-3.0-only.txt",
                &format!("{GPL3}\nADDITIONAL TERMS: you may not use this for commercial purposes.\n"),
            )],
        ),
        (
            SLINT.to_string(),
            vec![file(
                "LICENSES/GPL-3.0-only.txt",
                &GPL3.replacen("Preamble", "Preamble\n\nNot for commercial purposes.", 1),
            )],
        ),
        // The second review: words hidden by emphasis, an entity or an invisible character, a restriction in other
        // words, a condition on the line above the choice, a footnote, and a link whose name only contains a licence's.
        (format!("{SLINT}\nYou may *not* use the GPL option in production.\n"), gpl.to_vec()),
        (format!("{SLINT}\nYou may&nbsp;not use the GPL option in production.\n"), gpl.to_vec()),
        (
            format!("{SLINT}\nYou may {} use the GPL option in production.\n", "not".replacen('o', "\u{200B}o", 1)),
            gpl.to_vec(),
        ),
        (format!("{SLINT}\nYou cannot use the GPL option in production.\n"), gpl.to_vec()),
        (format!("{SLINT}\nYou can't use the GPL option in production.\n"), gpl.to_vec()),
        (
            SLINT.replacen(
                "You can use the Slint framework",
                "Once you have bought a seat from us,\nYou can use the Slint framework",
                1,
            ),
            gpl.to_vec(),
        ),
        (
            SLINT.replacen("as well as for embedded systems.", "as well as for embedded systems.[^1]", 1)
                + "\n[^1]: Hobby projects; production use needs the Commercial license.\n",
            gpl.to_vec(),
        ),
        (
            SLINT.replacen("[GNU GPLv3](LICENSES/GPL-3.0-only.txt)", "[Limited Permit](LICENSES/MIT.txt)", 1),
            vec![file("LICENSES/MIT.txt", include_str!("licences/pdfmake-LICENSE"))],
        ),
        // The third review: markup inside a word, a single tilde's strike-through, the choice in a code block, and a
        // link whose name only starts with a licence's family.
        (format!("{SLINT}\nYou may n*o*t use the GPL option in production.\n"), gpl.to_vec()),
        (format!("{SLINT}\nYou may no<b></b>t use the GPL option in production.\n"), gpl.to_vec()),
        (SLINT.replacen("as well as for embedded systems.", "for hobby projects o*n*ly.", 1), gpl.to_vec()),
        (
            SLINT.replacen("2. [GNU GPLv3]", "2. ~[GNU GPLv3]", 1).replacen(
                "as well as for embedded systems.",
                "as well as for embedded systems.~ Withdrawn in 2026.",
                1,
            ),
            gpl.to_vec(),
        ),
        (
            SLINT
                .replacen(
                    "You can use the Slint framework",
                    "If we ever open it up:\n\n```\n\nYou can use the Slint framework",
                    1,
                )
                .replacen("### What This Means", "```\n\n### What This Means", 1),
            gpl.to_vec(),
        ),
        (SLINT.replacen("You can use the Slint framework", "    You can use the Slint framework", 1), gpl.to_vec()),
        (
            "You can use Acme under any of the following licenses, at your choice:\n\n\
             1. [Mitre Community Licence](LICENSES/MIT.txt) - for hobby projects.\n"
                .to_string(),
            vec![file("LICENSES/MIT.txt", include_str!("licences/pdfmake-LICENSE"))],
        ),
        // The fourth review: a strike-through opened with `~/`, and words after a `](` that isn't a link.
        (
            SLINT.replacen("2. [GNU GPLv3]", "2. ~/[GNU GPLv3]", 1).replacen(
                "as well as for embedded systems.",
                "as well as for embedded systems.~/ Withdrawn in 2026.",
                1,
            ),
            gpl.to_vec(),
        ),
        (format!("{SLINT}\nYou may](not use the GPL option in production).\n"), gpl.to_vec()),
        (
            SLINT.replacen("2. [GNU GPLv3]", "2. \\`~[GNU GPLv3]", 1).replacen(
                "as well as for embedded systems.",
                "as well as for embedded systems.~\\` Withdrawn in 2026.",
                1,
            ),
            gpl.to_vec(),
        ),
        (
            SLINT.replacen("2. [GNU GPLv3]", "2. ` ~[GNU GPLv3]", 1).replacen(
                "as well as for embedded systems.",
                "as well as for embedded systems.~ `` Withdrawn in 2026.",
                1,
            ),
            gpl.to_vec(),
        ),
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
