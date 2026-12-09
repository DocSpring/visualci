//! Tests of [`super`]: the licence a package manifest names.

use super::*;

fn one(name: &str, text: &str) -> Option<&'static str> {
    match declared(name, text).as_slice() {
        [id] => Some(id),
        [] => None,
        many => panic!("more than one: {many:?}"),
    }
}

#[test]
fn a_manifest_names_one_osi_licence() {
    assert_eq!(one("package.json", r#"{"name": "3dmol", "license": "BSD-3-Clause"}"#), Some("BSD-3-Clause"));
    assert_eq!(one("composer.json", r#"{"license": ["MIT"]}"#), Some("MIT"));
    assert_eq!(one("package.json", r#"{"license": {"type": "MIT"}}"#), Some("MIT"));
    assert_eq!(one("Cargo.toml", "[package]\nname = \"a\"\nlicense = \"Apache-2.0\"\n"), Some("Apache-2.0"));
    assert_eq!(one("pyproject.toml", "[project]\nlicense = { text = \"MIT\" }\n"), Some("MIT"));
    assert_eq!(one("pyproject.toml", "[tool.poetry]\nlicense = \"BSD-2-Clause\"\n"), Some("BSD-2-Clause"));
    assert_eq!(one("a.gemspec", "  spec.license = 'MIT'\n"), Some("MIT"));
    assert_eq!(one("a.gemspec", "  s.licenses = [\"MIT\"]\n"), Some("MIT"));
    // Not an OSI licence: licences that all apply, a licence that isn't OSI-approved, none, another section's,
    // commented out.
    assert_eq!(one("package.json", r#"{"license": "MIT AND CC-BY-NC-4.0"}"#), None);
    assert_eq!(one("package.json", r#"{"license": "GPL-2.0-only WITH Classpath-exception-2.0"}"#), None);
    assert_eq!(one("package.json", r#"{"license": "CC-BY-NC-4.0"}"#), None);
    assert_eq!(one("package.json", r#"{"license": "UNLICENSED"}"#), None);
    assert_eq!(one("package.json", r#"{"license": "SEE LICENSE IN LICENSE"}"#), None);
    assert_eq!(one("package.json", r#"{"name": "a"}"#), None);
    assert_eq!(one("Cargo.toml", "[dependencies]\nlicense = \"MIT\"\n"), None);
    assert_eq!(one("Cargo.toml", "[package]\nlicense.workspace = true\n"), None);
    assert_eq!(one("a.gemspec", "  s.license = 'MIT'\n  s.license = 'GPL-3.0'\n"), None);
    assert_eq!(one("a.gemspec", "  # spec.license = 'MIT'\n"), None);
}

#[test]
fn a_choice_of_licences_names_each_osi_option() {
    let ids = |name: &str, text: &str| declared(name, text);
    assert_eq!(ids("package.json", r#"{"license": "MIT OR Apache-2.0"}"#), ["MIT", "Apache-2.0"]);
    assert_eq!(ids("package.json", r#"{"license": "(CC-BY-NC-4.0 OR Apache-2.0)"}"#), ["Apache-2.0"]);
    assert_eq!(ids("package.json", r#"{"license": "MIT OR Proprietary"}"#), ["MIT"]);
    assert_eq!(ids("composer.json", r#"{"license": ["GPL-2.0-only", "MIT"]}"#), ["GPL-2.0-only", "MIT"]);
    assert_eq!(ids("Cargo.toml", "[package]\nlicense = \"MIT OR Apache-2.0\"\n"), ["MIT", "Apache-2.0"]);
    assert_eq!(ids("a.gemspec", "  s.licenses = ['Ruby', 'BSD-2-Clause']\n"), ["BSD-2-Clause"]);
    // Prawn's gemspec (prawnpdf/prawn), as it is: a choice of its own terms, GPLv2 or GPLv3.
    assert_eq!(ids("prawn.gemspec", include_str!("licences/prawn.gemspec")), ["GPL-2.0-only", "GPL-3.0-only"]);
    // Free text isn't read word by word; no OSI option, or licences that all apply, name none.
    assert!(ids("package.json", r#"{"license": "Proprietary, includes MIT code"}"#).is_empty());
    assert!(ids("package.json", r#"{"license": "Proprietary MIT"}"#).is_empty());
    assert!(ids("package.json", r#"{"license": "CC-BY-NC-4.0 OR UNLICENSED"}"#).is_empty());
    assert!(ids("composer.json", r#"{"license": ["MIT", "CC-BY-NC-4.0 AND MIT"]}"#).is_empty());
    assert!(ids("a.gemspec", "  s.licenses = %w[Nonstandard]\n").is_empty());
}
