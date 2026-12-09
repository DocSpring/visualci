//! The bad visualci.yml files in `tests/fixtures/config-errors` and the error each one gives (`expected.json`).
//! `visualci config check` (crates/visualci-cli) and the MCP server's `check_config` (app/tests) read the same files and
//! the same answers, so the two can't drift apart.

use std::collections::BTreeMap;
use std::path::Path;

use visualci_core::config::Config;

#[test]
fn each_bad_config_gives_its_error() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/config-errors");
    let expected: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "yml"))
        .collect();
    files.sort();
    let mut actual = BTreeMap::new();
    for path in &files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let error = Config::from_yaml(&std::fs::read_to_string(path).unwrap()).expect_err(&name);
        actual.insert(name, error);
    }
    assert_eq!(actual, expected, "\n{}", serde_json::to_string_pretty(&actual).unwrap());
}

#[test]
fn an_empty_file_is_the_defaults() {
    assert_eq!(
        serde_json::to_value(Config::from_yaml(" \n").unwrap()).unwrap(),
        serde_json::to_value(Config::default()).unwrap()
    );
}
