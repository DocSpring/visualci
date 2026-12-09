//! Tests of [`super`]: the licence a package manifest names.

use super::*;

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
    // Not an OSI licence: licences that all apply, a licence that isn't OSI-approved, none, another section's,
    // commented out.
    assert_eq!(declared("package.json", r#"{"license": "MIT AND CC-BY-NC-4.0"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "GPL-2.0-only WITH Classpath-exception-2.0"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "CC-BY-NC-4.0"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "UNLICENSED"}"#), None);
    assert_eq!(declared("package.json", r#"{"license": "SEE LICENSE IN LICENSE"}"#), None);
    assert_eq!(declared("package.json", r#"{"name": "a"}"#), None);
    assert_eq!(declared("Cargo.toml", "[dependencies]\nlicense = \"MIT\"\n"), None);
    assert_eq!(declared("Cargo.toml", "[package]\nlicense.workspace = true\n"), None);
    assert_eq!(declared("a.gemspec", "  s.license = 'MIT'\n  s.license = 'GPL-3.0'\n"), None);
    assert_eq!(declared("a.gemspec", "  # spec.license = 'MIT'\n"), None);
}

#[test]
fn a_choice_of_licences_names_its_first_osi_option() {
    assert_eq!(declared("package.json", r#"{"license": "MIT OR Apache-2.0"}"#), Some("MIT"));
    assert_eq!(declared("package.json", r#"{"license": "(CC-BY-NC-4.0 OR Apache-2.0)"}"#), Some("Apache-2.0"));
    assert_eq!(declared("composer.json", r#"{"license": ["CC-BY-NC-4.0", "LGPL-2.1-only"]}"#), Some("LGPL-2.1-only"));
    assert_eq!(declared("Cargo.toml", "[package]\nlicense = \"MIT OR Apache-2.0\"\n"), Some("MIT"));
    assert_eq!(declared("a.gemspec", "  s.licenses = ['Ruby', 'BSD-2-Clause']\n"), Some("BSD-2-Clause"));
    // Prawn's gemspec (prawnpdf/prawn), as it is: a choice of its own terms, GPLv2 or GPLv3.
    assert_eq!(declared("prawn.gemspec", include_str!("licences/prawn.gemspec")), Some("GPL-2.0-only"));
    // No OSI option.
    assert_eq!(declared("package.json", r#"{"license": "CC-BY-NC-4.0 OR UNLICENSED"}"#), None);
    assert_eq!(declared("a.gemspec", "  s.licenses = %w[Nonstandard]\n"), None);
}
