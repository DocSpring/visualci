//! `--verbose` prints how long each step takes, on the commands that run here as well as those that call the API:
//! finding and comparing files, drawing PDFs, writing results, and each offline command's own work.
#![cfg(unix)]

mod common;
use common::{git, init, png};
#[path = "common/pdf.rs"]
mod fake_pdf;
use fake_pdf::{fake_mutool, pdf};

use std::path::Path;
use std::process::Command;

const FOLDERS: &str = "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n";

/// Runs visualci with `args` in `root`, the fake mutool first on PATH, and returns what it printed on stderr.
fn stderr_of(root: &Path, bin: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_visualci"))
        .args(args)
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("VISUALCI_CACHE_DIR", root.join("../cache"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A timing line: `visualci: <step> (<n> ms)`.
fn timed(said: &str, step: &str) -> bool {
    said.lines().any(|l| {
        l.strip_prefix("visualci: ")
            .and_then(|l| l.strip_prefix(step))
            .and_then(|rest| rest.strip_prefix(" ("))
            .and_then(|rest| rest.strip_suffix(" ms)"))
            .is_some_and(|ms| ms.parse::<u128>().is_ok())
    })
}

#[test]
fn the_help_says_what_verbose_does_everywhere() {
    for command in ["verify", "review", "fetch", "render", "upload"] {
        let o = Command::new(env!("CARGO_BIN_EXE_visualci")).args([command, "-h"]).output().unwrap();
        let help = String::from_utf8_lossy(&o.stdout);
        let line = help.lines().find(|l| l.trim_start().starts_with("--verbose")).unwrap_or_default();
        assert_eq!(
            line.split_whitespace().collect::<Vec<_>>().join(" "),
            "--verbose Print how long each step takes",
            "{command}: {help}"
        );
    }
}

#[test]
fn offline_commands_print_their_steps_times() {
    let dir = tempfile::tempdir().unwrap();
    let (root, bin) = (dir.path().join("repo"), dir.path().join("bin"));
    std::fs::create_dir_all(&bin).unwrap();
    fake_mutool(&bin);
    init(&root, FOLDERS);
    let (white, dirty) = (root.join("p/white.png"), root.join("p/dirty.png"));
    png(&white, [255, 255, 255], 0);
    png(&dirty, [255, 255, 255], 9);
    png(&root.join("refs/home.png"), [255, 255, 255], 0);
    pdf(&root.join("refs/invoice.pdf"), &[&white, &white]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "references"]);
    png(&root.join("out/home.png"), [255, 255, 255], 9);
    pdf(&root.join("out/invoice.pdf"), &[&white, &dirty]);

    let said = stderr_of(&root, &bin, &["verify", "--verbose"]);
    for step in
        ["found 2 files to compare", "compared refs/home.png", "compared refs/invoice.pdf", "drew 2 pages with mutool"]
    {
        assert!(timed(&said, step), "verify: no timing for {step:?}:\n{said}");
    }
    assert!(timed(&said, &format!("wrote {}", root.join(".visualci/manifest.json").display())), "{said}");

    let said = stderr_of(&root, &bin, &["render", "--verbose", "out/invoice.pdf", "--out", "../pages"]);
    assert!(timed(&said, "drew 2 pages with mutool"), "render:\n{said}");

    let said = stderr_of(&root, &bin, &["diff", "--verbose", "refs/home.png", "out/home.png"]);
    assert!(timed(&said, "compared 40x30 pixels"), "diff:\n{said}");

    let said = stderr_of(&root, &bin, &["fingerprint", "--verbose", "out/invoice.pdf"]);
    assert!(timed(&said, "fingerprinted out/invoice.pdf"), "fingerprint:\n{said}");

    let said = stderr_of(&root, &bin, &["compare-runs", "--verbose", "refs", "out"]);
    assert!(timed(&said, "fingerprinted both runs' invoice.pdf"), "compare-runs:\n{said}");

    let said = stderr_of(&root, &bin, &["comment", "--verbose", "--out", "../comment"]);
    assert!(timed(&said, "wrote the comment and its images"), "comment:\n{said}");

    let said = stderr_of(&root, &bin, &["init", "--verbose", "--print"]);
    assert!(timed(&said, "looked through the repository's images and PDFs"), "init:\n{said}");
}

#[test]
fn without_verbose_nothing_is_timed() {
    let dir = tempfile::tempdir().unwrap();
    let (root, bin) = (dir.path().join("repo"), dir.path().join("bin"));
    std::fs::create_dir_all(&bin).unwrap();
    init(&root, FOLDERS);
    png(&root.join("out/home.png"), [255, 255, 255], 0);
    let said = stderr_of(&root, &bin, &["verify"]);
    assert!(!said.contains(" ms)"), "{said}");
}
