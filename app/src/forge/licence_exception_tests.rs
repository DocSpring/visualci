//! Tests of [`super`]: an OSI licence with an exception beside it.

use serde_json::json;

use super::*;
use crate::forge::open_source::Status;

/// OpenSCAD's COPYING (openscad/openscad), as it is: a CGAL linking exception in a box, then the GNU GPLv2.
const OPENSCAD: &str = include_str!("licences/openscad-COPYING");

fn status(text: &str) -> Status {
    let file = LicenceFile { path: "COPYING".into(), text: text.into() };
    let noassertion = json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    Status::of(&noassertion, Some(&file.read().expect("the licence texts load")))
}

#[test]
fn an_osi_licence_with_an_exception_that_grants_more_is_open_source() {
    let (licence, exception) = parts(OPENSCAD).expect("read");
    assert_eq!(exception, "CGAL-linking-exception");
    let s = status(OPENSCAD);
    assert!(s.open_source, "{s:?}");
    assert_eq!(s.note, format!("Public, {licence}, read from COPYING, with the CGAL-linking-exception."));
    // The exception below the licence, with Windows line ends, and SPDX's own wording (its link, "this library").
    let at = OPENSCAD.find("\t\t    GNU GENERAL").unwrap();
    let (boxed, gpl) = OPENSCAD.split_at(at);
    assert_eq!(parts(&format!("{gpl}\n{boxed}")).map(|p| p.1), Some("CGAL-linking-exception"));
    assert!(parts(&OPENSCAD.replace('\n', "\r\n")).is_some());
    let spdx = spdx::exception_id("CGAL-linking-exception").unwrap().text();
    assert!(parts(&format!("{spdx}\n\n{gpl}")).is_some());
    // The FSF's GPLv2 of today (its new address, "Lesser"), as git's COPYING has it.
    let fsf = include_str!("licences/fsf-gpl-2.0.txt");
    assert_eq!(parts(&format!("{boxed}{fsf}")), Some(("GPL-2.0-only", "CGAL-linking-exception")));
}

#[test]
fn an_exception_changed_or_anything_else_and_it_doesnt_count() {
    let changed = [
        // The exception's words changed: a condition added, a permission narrowed.
        OPENSCAD.replacen("and distribute executables", "and distribute executables for non-commercial use", 1),
        OPENSCAD.replacen("you have permission to link", "you have no permission to link", 1),
        // Another sentence in the box, or between the exception and the licence.
        OPENSCAD.replacen("aside from CGAL.", "aside from CGAL. Commercial use needs a licence.", 1),
        OPENSCAD.replacen("\t\t    GNU GENERAL", "Not for commercial use.\n\n\t\t    GNU GENERAL", 1),
        // The licence's words changed, or hidden text.
        OPENSCAD.replacen("Everyone is permitted to copy", "Nobody is permitted to copy", 1),
        OPENSCAD.replacen("aside from CGAL.", "aside from CGAL. ~~ok~~", 1),
        // A sentence in the GPL's preamble, where an older edition's wording is allowed.
        OPENSCAD.replacen(
            "You can apply it to\nyour programs, too.",
            "You can apply it to\nyour programs, too. Not for sale.",
            1,
        ),
        // Not an exception at all: some other text in a box.
        OPENSCAD.replacen(
            "As a special exception, you have permission to link this program",
            "As a special condition, you may not link this program",
            1,
        ),
    ];
    for text in changed {
        assert_eq!(parts(&text), None, "{}", &text[..400]);
        assert!(!status(&text).open_source);
    }
    // An exception that restricts (FreeRTOS's bans benchmarks), or one beside a licence it isn't written for.
    let gpl = &OPENSCAD[OPENSCAD.find("\t\t    GNU GENERAL").unwrap()..];
    let freertos = spdx::exception_id("freertos-exception-2.0").unwrap().text();
    assert_eq!(parts(&format!("{freertos}\n*****\n{gpl}")), None);
    let mit = include_str!("licences/pdfmake-LICENSE");
    let cgal = spdx::exception_id("CGAL-linking-exception").unwrap().text();
    assert_eq!(parts(&format!("{cgal}\n*****\n{mit}")), None);
    let llgpl = spdx::exception_id("LLGPL").unwrap().text();
    assert_eq!(parts(&format!("{llgpl}\n*****\n{mit}")), None);
    // Every exception allowed is one SPDX has.
    for (id, _) in ALLOWED {
        assert!(spdx::exception_id(id).is_some_and(|e| !exception_words(e.text()).is_empty()), "{id}");
    }
    // The licence alone is read as it was.
    assert_eq!(parts(gpl), None);
    // Fast whatever the file.
    let started = std::time::Instant::now();
    assert_eq!(parts(&"*\nx\n".repeat(50_000)), None);
    assert_eq!(parts(&format!("x\n{}", "*\n".repeat(100_000))), None);
    let boxed = &OPENSCAD[..OPENSCAD.find("\t\t    GNU GENERAL").unwrap()];
    let broken = gpl.replacen("Everyone", "Someone", 1);
    assert_eq!(parts(&format!("{boxed}{}{broken}", "*\nx\n".repeat(200))), None);
    assert_eq!(parts(&"59 Temple Place Suite 330 Boston MA 02111 1307 USA\n".repeat(4_000)), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
}
