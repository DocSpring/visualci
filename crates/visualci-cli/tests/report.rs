//! `visualci report`: what holds with or without the screens built in (CI's crate tests build without them; the local
//! journey, scripts/screenshots/journeys-local.mjs, opens real reports in a browser).
#![cfg(unix)]

mod common;
use common::{init, png};

use std::path::Path;
use std::process::{Command, Output};

fn visualci(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_visualci"))
        .args(args)
        .current_dir(root)
        .env("VISUALCI_CACHE_DIR", root.join("../cache"))
        .output()
        .unwrap()
}

const FOLDERS: &str = "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n";

#[test]
fn with_no_results_it_says_to_verify_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    init(&root, FOLDERS);
    let out = visualci(&root, &["report"]);
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("visualci verify") || said.contains("report screens"), "{said}");
}

#[test]
fn verify_report_never_changes_the_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    init(&root, FOLDERS);
    png(&root.join("refs/home.png"), [255, 255, 255], 0);
    png(&root.join("out/home.png"), [255, 255, 255], 9);
    let out = visualci(&root, &["verify", "--report"]);
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stderr);
    // With the screens built in it writes the page; without, it warns, and the check's result stands either way
    if root.join(".visualci/report.html").is_file() {
        assert!(said.contains("wrote the report"), "{said}");
        let html = std::fs::read_to_string(root.join(".visualci/report.html")).unwrap();
        assert!(html.contains(r#"<script id="visualci-report" type="application/json">"#));
        assert!(html.contains("data:image/png;base64,"));
        assert!(!html.contains(r#""can_review":true"#));
    } else {
        assert!(said.contains("couldn't write the report"), "{said}");
    }
}
