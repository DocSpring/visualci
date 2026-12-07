//! Tests of [`super`]: the licence a manifest names, borne out by the licence file.

use super::*;

/// 3Dmol.js's LICENSE (3dmol/3Dmol.js), as it is: two lines, BSD-3-Clause, then GLmol's, Three.js's and jQuery's
/// notices (Three.js's and jQuery's with the MIT licence), and a last line naming BSD-3-Clause.
const THREEDMOL: &str = include_str!("licences/3dmol-LICENSE");

#[test]
fn a_manifest_names_one_osi_licence() {
    assert_eq!(declared("package.json", r#"{"name": "3dmol", "license": "BSD-3-Clause"}"#), Some("BSD-3-Clause"));
    assert_eq!(declared("composer.json", r#"{"license": ["MIT"]}"#), Some("MIT"));
    assert_eq!(declared("package.json", r#"{"license": {"type": "MIT"}}"#), Some("MIT"));
    assert_eq!(declared("Cargo.toml", "[package]\nname = \"a\"\nlicense = \"Apache-2.0\"\n"), Some("Apache-2.0"));
    assert_eq!(declared("pyproject.toml", "[project]\nlicense = { text = \"MIT\" }\n"), Some("MIT"));
    assert_eq!(declared("pyproject.toml", "[tool.poetry]\nlicense = \"BSD-2-Clause\"\n"), Some("BSD-2-Clause"));
    assert_eq!(declared("a.gemspec", "  spec.license = 'MIT'\n"), Some("MIT"));
    assert_eq!(declared("a.gemspec", "  s.licenses = [\"MIT\"]\n"), Some("MIT"));
    // Not one OSI licence: an expression, a licence that isn't OSI-approved, none, another section's.
    assert_eq!(declared("package.json", r#"{"license": "MIT OR Apache-2.0"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "CC-BY-NC-4.0"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "SEE LICENSE IN LICENSE"}"#), None);
    assert_eq!(declared("package.json", r#"{"name": "a"}"#), None);
    assert_eq!(declared("Cargo.toml", "[dependencies]\nlicense = \"MIT\"\n"), None);
    assert_eq!(declared("a.gemspec", "  s.license = 'MIT'\n  s.license = 'GPL-3.0'\n"), None);
}

#[test]
fn the_licence_the_manifest_names_with_bundled_codes_notices_after_it_counts() {
    assert_eq!(licence(THREEDMOL, "BSD-3-Clause"), Some("BSD-3-Clause"));
    let file = LicenceFile { path: "LICENSE".into(), text: THREEDMOL.into() };
    assert_eq!(read(&file, "package.json", "BSD-3-Clause"), Some(("BSD-3-Clause", "LICENSE and package.json".into())));
    // The licence alone, Windows line ends.
    let bsd = &THREEDMOL[THREEDMOL.find("\tCopyright (c) 2014").unwrap()..THREEDMOL.find("* GLmol").unwrap()];
    assert_eq!(licence(bsd, "BSD-3-Clause"), Some("BSD-3-Clause"));
    assert_eq!(licence(&THREEDMOL.replace('\n', "\r\n"), "BSD-3-Clause"), Some("BSD-3-Clause"));
}

#[test]
fn a_file_that_doesnt_bear_the_manifest_out_doesnt_count() {
    let changed = [
        // Terms added after it, before it, or in a bundled licence's text.
        format!("{THREEDMOL}\nCommercial use requires a paid licence."),
        format!("Free for personal use.\n{THREEDMOL}"),
        THREEDMOL.replacen("License: dual license of MIT or LGPL3", "Not for use in weapons.", 1),
        THREEDMOL.replacen("free of charge", "for a fee", 1),
        // The licence's own words changed, or hidden text.
        THREEDMOL.replacen("with or without", "without", 1),
        THREEDMOL.replacen("3Dmol.js incorporates", "~~3Dmol.js~~ incorporates", 1),
        // Too many lines above it.
        format!("{}{THREEDMOL}", "A line.\n".repeat(MOST_LINES)),
    ];
    for (i, text) in changed.iter().enumerate() {
        assert_eq!(licence(text, "BSD-3-Clause"), None, "change {i}");
    }
    // The manifest names a licence the file doesn't have, or one that isn't OSI-approved.
    assert_eq!(licence(THREEDMOL, "MIT"), None, "MIT is only the bundled code's");
    assert_eq!(licence(THREEDMOL, "Apache-2.0"), None);
    assert_eq!(licence(THREEDMOL, "CC-BY-NC-4.0"), None);
}

#[test]
fn a_noassertion_repository_whose_manifest_the_file_bears_out_is_open_source() {
    use crate::forge::open_source::Status;
    let file = LicenceFile { path: "LICENSE".into(), text: THREEDMOL.into() };
    let repo = serde_json::json!({ "private": false, "visibility": "public", "license": { "spdx_id": "NOASSERTION" } });
    let status = |manifest| Status::of(&repo, file.read_with(&[], Some("3Dmol.js"), manifest).as_ref());
    let s = status(Some(("package.json", "BSD-3-Clause")));
    assert!(s.open_source, "{s:?}");
    assert_eq!(s.note, "Public, BSD-3-Clause, read from LICENSE and package.json.");
    // Without a manifest naming it, the file alone isn't a licence word for word.
    assert!(!status(None).open_source);
}
