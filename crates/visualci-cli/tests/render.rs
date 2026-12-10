//! `visualci render`: the engine it runs and its arguments (visualci-core's, as the renderer builds them), the pages it
//! writes and prints, and what it says when the engine isn't installed. A fake engine on PATH stands in for MuPDF.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use visualci_core::render_args;

/// A fake engine: records its arguments (one per line) in `<bin>/args`, then writes two pages where `-o` (mutool)
/// or `-outputPrefix` (PDFBox) says, or fails as a real engine does when FAKE_FAIL is set.
fn fake(bin: &Path, name: &str, png: &Path) {
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$@" > '{log}'
if [ -n "$FAKE_FAIL" ]; then echo "error: cannot open document" >&2; exit 1; fi
prev=""; for a in "$@"; do
  [ "$prev" = "-o" ] && dir=$(dirname "$a")
  [ "$prev" = "-outputPrefix" ] && dir=$(dirname "$a")
  prev="$a"
done
cp '{png}' "$dir/page-1.png"; cp '{png}' "$dir/page-2.png"
"#,
        log = bin.join("args").display(),
        png = png.display()
    );
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Setup {
    _dir: tempfile::TempDir,
    bin: PathBuf,
    pdf: PathBuf,
    out: PathBuf,
}

fn setup(engine: Option<&str>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let png = dir.path().join("fixture.png");
    image::RgbaImage::from_pixel(12, 20, image::Rgba([255, 255, 255, 255])).save(&png).unwrap();
    if let Some(name) = engine {
        fake(&bin, name, &png);
    }
    let pdf = dir.path().join("invoice.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let out = dir.path().join("pages");
    Setup { bin, pdf, out, _dir: dir }
}

fn run(s: &Setup, extra: &[&str], env: &[(&str, &str)]) -> Output {
    // The fake engine first, then the system's tools for its script (sh, cp, dirname).
    let path = format!("{}:/usr/bin:/bin", s.bin.display());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_visualci"));
    cmd.arg("render").arg(&s.pdf).arg("--out").arg(&s.out).args(extra).env("PATH", path).env_remove("PDFBOX_CMD");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

/// The arguments the fake engine got, and the folder it was told to draw into.
fn recorded(s: &Setup) -> Vec<String> {
    std::fs::read_to_string(s.bin.join("args")).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn draws_with_mutool_and_the_renderers_arguments_then_names_and_prints_the_pages() {
    let s = setup(Some("mutool"));
    let output = run(&s, &[], &[]);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let args = recorded(&s);
    let dir = Path::new(&args[5]).parent().unwrap().to_path_buf();
    assert!(dir.starts_with(&s.out), "the engine draws into a folder inside --out: {dir:?}");
    assert_eq!(args, render_args::mutool(140, &dir, &s.pdf), "the same arguments as the server's renderer");
    assert!(!dir.exists(), "the engine's folder is removed afterwards");

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["engine"], "mutool");
    assert_eq!(json["dpi"], 140);
    let pages = json["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    for (i, page) in pages.iter().enumerate() {
        let file = s.out.join(format!("invoice-page-{}.png", i + 1));
        assert_eq!(page["page"], i + 1);
        assert_eq!(page["file"], file.to_str().unwrap());
        assert_eq!((page["width"].as_u64(), page["height"].as_u64()), (Some(12), Some(20)));
        assert!(file.is_file());
    }
}

#[test]
fn pdfbox_runs_pdfbox_cmd_with_the_renderers_arguments() {
    let s = setup(Some("fake-pdfbox"));
    let output = run(&s, &["--engine", "pdfbox", "--dpi", "72"], &[("PDFBOX_CMD", "fake-pdfbox VisualciRender")]);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let args = recorded(&s);
    assert_eq!(args[0], "VisualciRender");
    let prefix = Path::new(&args[8]);
    assert_eq!(args[1..], render_args::pdfbox(72, prefix.parent().unwrap(), &s.pdf));
    assert!(s.out.join("invoice-page-2.png").is_file());
}

#[test]
fn a_missing_engine_says_how_to_install_it() {
    let s = setup(None);
    // Only the empty folder on PATH, so a mutool this machine has installed isn't found either
    let empty = s.bin.to_str().unwrap().to_string();
    let output = run(&s, &[], &[("PATH", &empty)]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("MuPDF's mutool, which isn't installed"), "{stderr}");
    let install = if cfg!(target_os = "macos") { "brew install mupdf" } else { "sudo apt install mupdf-tools" };
    assert!(stderr.contains(install), "{stderr}");

    let output = run(&s, &["--engine", "pdfbox"], &[("PATH", &empty)]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Set PDFBOX_CMD"));
}

#[test]
fn an_engine_failure_or_a_bad_dpi_exits_2_with_the_reason() {
    let s = setup(Some("mutool"));
    let output = run(&s, &[], &[("FAKE_FAIL", "1")]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("mutool couldn't draw") && stderr.contains("cannot open document"), "{stderr}");
    assert!(output.stdout.is_empty());

    let output = run(&s, &["--dpi", "20"], &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--dpi must be 36 to 600"));
}
