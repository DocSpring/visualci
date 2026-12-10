//! `visualci review` of a run `visualci fetch` brought from CI. Its results folder may be a fork's, so nothing in it
//! is shown as fact: only its new files are taken, checked against their recorded hashes and compared here with this
//! checkout's references, and approving writes those bytes. A tracked results folder, a checkout at another commit, an
//! image with more pages than one, a document with no file, an image too large and names that differ only in case
//! are refused; the run's removals are approved only by name.
#![cfg(unix)]

mod common;
use common::{git, init, png};
#[path = "common/pdf.rs"]
mod fake_pdf;
use fake_pdf::{fake_mutool, pdf};
#[path = "common/server.rs"]
mod server;
use server::{BUILD_PATH, Server, serve_with, sign_in, snapshots};

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

/// A CI run's results as `visualci fetch` leaves them: a plain `visualci verify` (only what needs approval copied)
/// in a checkout whose new files aren't here, with `fetched.json` beside the manifest.
struct Ci {
    _dir: tempfile::TempDir,
    root: PathBuf,
    path: String,
    /// The new files CI's tests wrote.
    home: Vec<u8>,
    invoice: Vec<u8>,
}

fn ci_run() -> Ci {
    let dir = tempfile::tempdir().unwrap();
    let (root, bin, pages) = (dir.path().join("repo"), dir.path().join("bin"), dir.path().join("pages"));
    std::fs::create_dir_all(&bin).unwrap();
    fake_mutool(&bin);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    init(&root, "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n      complete: true\n");
    let (white, blue, dirty) = (pages.join("white.png"), pages.join("blue.png"), pages.join("dirty.png"));
    png(&white, [255, 255, 255], 0);
    png(&blue, [0, 0, 255], 0);
    png(&dirty, [0, 0, 255], 9);
    png(&root.join("refs/home.png"), [255, 255, 255], 0);
    png(&root.join("refs/old.png"), [0, 255, 0], 0);
    pdf(&root.join("refs/invoice.pdf"), &[&white, &blue]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "references"]);
    // "CI": the tests write their files and verify compares them, copying only the changed pages
    png(&root.join("out/home.png"), [255, 255, 255], 9);
    pdf(&root.join("out/invoice.pdf"), &[&white, &dirty]);
    let verify = Command::new(env!("CARGO_BIN_EXE_visualci"))
        .arg("verify")
        .current_dir(&root)
        .env("PATH", &path)
        .env("VISUALCI_CACHE_DIR", dir.path().join("cache"))
        .output()
        .unwrap();
    assert_eq!(verify.status.code(), Some(1), "{}", String::from_utf8_lossy(&verify.stderr));
    let ci = |p: &str| std::fs::read(root.join(p)).unwrap();
    let (home, invoice) = (ci("out/home.png"), ci("out/invoice.pdf"));
    std::fs::remove_dir_all(root.join("out")).unwrap();
    let head = git(&root, &["rev-parse", "HEAD"]);
    fetched(
        &root,
        &json!({ "run": "https://ci.test/runs/7", "commit": head.trim(), "artifacts": ["visualci-results"], "trusted": true }),
    );
    Ci { _dir: dir, root, path, home, invoice }
}

fn fetched(root: &Path, value: &Value) {
    std::fs::write(root.join(".visualci/fetched.json"), value.to_string()).unwrap();
}

/// The fetched manifest, changed by `f`, written back.
fn doctor(root: &Path, f: impl FnOnce(&mut Value)) {
    let path = root.join(".visualci/manifest.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    f(&mut m);
    std::fs::write(&path, m.to_string()).unwrap();
}

/// The snapshot in a manifest with this name.
fn entry<'a>(m: &'a mut Value, name: &str) -> &'a mut Value {
    m["snapshots"].as_array_mut().unwrap().iter_mut().find(|e| e["name"] == name).unwrap()
}

fn review(ci: &Ci, args: &[&str]) -> Server {
    serve_with(&ci.root, args, &[("PATH", &ci.path)])
}

/// What `visualci review` says when it refuses to start.
fn refused(ci: &Ci, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_visualci"))
        .args(["review", "--port", "0", "--no-open"])
        .args(args)
        .current_dir(&ci.root)
        .env("PATH", &ci.path)
        .env("VISUALCI_CACHE_DIR", ci.root.join("../cache"))
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stdout));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_fetched_run_is_compared_here_and_approved_from_its_copies() {
    let ci = ci_run();
    // A cache of its own, so review draws the documents rather than reusing the "CI" run's pages
    let (log, cache) = (ci.root.join("../draws.log"), ci.root.join("../review-cache"));
    let envs = [
        ("PATH", ci.path.as_str()),
        ("FAKE_LOG", log.to_str().unwrap()),
        ("VISUALCI_CACHE_DIR", cache.to_str().unwrap()),
    ];
    let server = serve_with(&ci.root, &[], &envs);
    let s = sign_in(&server);
    let rows = snapshots(&s);
    let row =
        |name: &str| rows.iter().find(|r| r["name"] == name).unwrap_or_else(|| panic!("{name} in {rows:?}")).clone();
    assert_eq!(row("refs/home")["state"], "changed", "the fetched file, not a comparison of an empty out/");
    assert_eq!(row("refs/old")["state"], "removed");
    let id = row("refs/invoice")["id"].as_str().unwrap().to_string();
    let pages = &s.json(&format!("{BUILD_PATH}/snapshots/{id}"))["pages"];
    assert_eq!(
        (pages[0]["state"].as_str(), pages[1]["state"].as_str()),
        (Some("unchanged"), Some("changed")),
        "{pages}"
    );
    // The engine's own size limits too, whatever the page sizes said
    let draws = std::fs::read_to_string(&log).unwrap();
    // Letter pages: 792 points tall, at 140 DPI plus 2%, drawn in bands
    assert!(!draws.is_empty() && draws.lines().all(|d| d.contains("-w 1571 -h 1571 -B 256")), "{draws}");
    let info = s.json("/api/local/info");
    assert_eq!((info["fetched"]["fork"].as_bool(), info["fetched"]["head"].as_str()), (Some(false), None), "{info}");

    // A copy that isn't what was compared is refused, and nothing is written
    let copy = ci.root.join(".visualci/files/0001/1-new.png");
    std::fs::write(&copy, b"not the file").unwrap();
    let all = json!({ "action": "approve" });
    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), all.clone());
    assert_ne!(r.status().as_u16(), 200);
    assert_ne!(std::fs::read(ci.root.join("refs/home.png")).unwrap(), ci.home);
    std::fs::write(&copy, &ci.home).unwrap();

    // Approving everything writes CI's files, and leaves the run's removal for the person to name
    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), all);
    assert_eq!(r.status().as_u16(), 200, "{}", r.text().unwrap_or_default());
    assert_eq!(std::fs::read(ci.root.join("refs/home.png")).unwrap(), ci.home);
    assert_eq!(std::fs::read(ci.root.join("refs/invoice.pdf")).unwrap(), ci.invoice);
    assert!(ci.root.join("refs/old.png").exists(), "a removal isn't part of approving everything");
    assert_eq!(git(&ci.root, &["diff", "--cached", "--name-only"]), "refs/home.png\nrefs/invoice.pdf\n");
    let old = json!({ "action": "approve", "snapshot_ids": [row("refs/old")["id"]] });
    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), old);
    assert_eq!(r.status().as_u16(), 200, "{}", r.text().unwrap_or_default());
    assert!(!ci.root.join("refs/old.png").exists(), "named, it's approved");
}

/// What the run claims (states, its page pictures, what it was compared with) isn't what the page shows: a document
/// the run says passed, whose page pictures say nothing changed, shows the change its file draws, and an "added"
/// snapshot whose reference is here is changed.
#[test]
fn what_the_run_claims_isnt_shown() {
    let ci = ci_run();
    let blue = std::fs::read(ci.root.join("../pages/blue.png")).unwrap();
    doctor(&ci.root, |m| {
        entry(m, "refs/home")["state"] = json!("added");
        // Marked passed, with its file: compared like any other, not left out
        entry(m, "refs/invoice")["state"] = json!("unchanged");
        for page in entry(m, "refs/invoice")["pages"].as_array().unwrap() {
            if let Some(file) = page["new_file"].as_str() {
                std::fs::write(ci.root.join(".visualci").join(file), &blue).unwrap();
            }
        }
    });
    let server = review(&ci, &[]);
    let s = sign_in(&server);
    let rows = snapshots(&s);
    let row = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap().clone();
    assert_eq!(
        (row("refs/home")["state"].as_str(), row("refs/invoice")["state"].as_str()),
        (Some("changed"), Some("changed"))
    );
    let id = row("refs/invoice")["id"].as_str().unwrap().to_string();
    let r = s.get(&format!("/api/local/images/{id}/1/head")).send().unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let shown = image::load_from_memory(&r.bytes().unwrap()).unwrap().to_rgb8();
    assert_eq!(shown.get_pixel(0, 3).0, [0, 0, 0], "page 2 as new.pdf draws it here, not the run's picture of it");
}

#[test]
fn a_tracked_results_folder_is_refused() {
    let ci = ci_run();
    git(&ci.root, &["add", "-f", ".visualci"]);
    git(&ci.root, &["commit", "-qm", "results"]);
    let head = git(&ci.root, &["rev-parse", "HEAD"]);
    fetched(&ci.root, &json!({ "run": "r", "commit": head.trim() }));
    assert!(refused(&ci, &[]).contains("git tracks files in"));
}

#[test]
fn another_commit_is_refused_unless_asked_and_the_page_says_so() {
    let ci = ci_run();
    let run = git(&ci.root, &["rev-parse", "HEAD"]);
    std::fs::write(ci.root.join("README"), "x").unwrap();
    git(&ci.root, &["add", "README"]);
    git(&ci.root, &["commit", "-qm", "later"]);
    fetched(&ci.root, &json!({ "run": "https://ci.test/\u{1b}[31mred", "commit": run.trim(), "fork": true }));
    assert!(refused(&ci, &[]).contains("--any-commit"));
    // A fork's documents are drawn here only when a person says so: no terminal, no yes
    assert!(refused(&ci, &["--any-commit"]).contains("A person must decide"));
    let server = review(&ci, &["--any-commit", "--trust-fork"]);
    let info = sign_in(&server).json("/api/local/info");
    let head = git(&ci.root, &["rev-parse", "HEAD"]);
    assert_eq!(info["fetched"]["head"].as_str(), Some(head.trim()));
    assert_eq!(info["fetched"]["fork"].as_bool(), Some(true));
    assert_eq!(info["fetched"]["run"].as_str(), Some("https://ci.test/[31mred"), "no terminal escapes");
}

/// A change to the fetched manifest (and the files beside it, in the checkout given).
type Doctor = fn(&mut Value, &Path);

#[test]
fn files_the_run_cant_vouch_for_are_refused() {
    let cases: [(&str, Doctor); 5] = [
        ("an image has one page", |m, root| {
            let home = entry(m, "refs/home");
            let page = json!({ "page": 2, "state": "changed", "new_file": "files/0001/2-new.png" });
            std::fs::copy(root.join(".visualci/files/0001/1-new.png"), root.join(".visualci/files/0001/2-new.png"))
                .unwrap();
            home["pages"].as_array_mut().unwrap().push(page);
        }),
        ("Update visualci in CI", |m, _| {
            entry(m, "refs/invoice").as_object_mut().unwrap().remove("result");
        }),
        ("larger than a fetched image may be", |m, root| {
            let path = root.join(".visualci/files/0001/1-new.png");
            image::RgbImage::new(20_000, 1).save(&path).unwrap();
            let sha = visualci_core::sha256_hex(&std::fs::read(&path).unwrap());
            entry(m, "refs/home")["source_sha256"] = json!(sha);
        }),
        ("pages can't be read", |m, root| {
            let invoice = entry(m, "refs/invoice");
            let path = root.join(".visualci").join(invoice["result"].as_str().unwrap());
            std::fs::write(&path, b"%PDF-1.4\nnot a document").unwrap();
            invoice["source_sha256"] = json!(visualci_core::sha256_hex(&std::fs::read(&path).unwrap()));
        }),
        ("letter case aside", |m, _| {
            let mut twin = entry(m, "refs/home").clone();
            twin["name"] = json!("refs/Home");
            twin["reference"] = json!("refs/Home.png");
            twin["source"] = json!("out/Home.png");
            m["snapshots"].as_array_mut().unwrap().push(twin);
        }),
    ];
    for (expected, f) in cases {
        let ci = ci_run();
        let root = ci.root.clone();
        doctor(&root, |m| f(m, &root));
        let said = refused(&ci, &[]);
        assert!(said.contains(expected), "{expected}: {said}");
    }
}

/// Each review compares into a folder of its own, gone when it ends, so another review or fetch can't change the
/// pictures one is showing.
#[test]
fn each_review_has_its_own_folder() {
    let ci = ci_run();
    let folders = || -> Vec<String> {
        let dir = ci.root.join(".visualci/compared");
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|d| d.filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned())).collect())
            .unwrap_or_default();
        names.retain(|n| n.starts_with("review-"));
        names
    };
    let mut first = review(&ci, &[]);
    let mut second = review(&ci, &[]);
    assert_eq!(folders().len(), 2, "{:?}", folders());
    assert_eq!(first.stop().0, Some(0));
    assert_eq!(second.stop().0, Some(0));
    assert!(folders().is_empty(), "{:?}", folders());
}

/// `visualci report` of a fetched run shows the comparison made here, not what the run claims, and asks as review
/// does before drawing a fork's documents.
#[test]
fn a_report_of_a_fetched_run_is_compared_here() {
    let ci = ci_run();
    doctor(&ci.root, |m| entry(m, "refs/home")["state"] = json!("added"));
    let report = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_visualci"))
            .arg("report")
            .args(args)
            .current_dir(&ci.root)
            .env("PATH", &ci.path)
            .env("VISUALCI_CACHE_DIR", ci.root.join("../cache"))
            .output()
            .unwrap()
    };
    let out = report(&[]);
    let said = String::from_utf8_lossy(&out.stderr);
    if said.contains("without its report screens") {
        return;
    }
    assert!(out.status.success(), "{said}");
    let html = std::fs::read_to_string(ci.root.join(".visualci/report.html")).unwrap();
    let data = html.split("type=\"application/json\">").nth(1).and_then(|d| d.split("</script>").next()).unwrap();
    let answers: Value = serde_json::from_str(data).unwrap();
    let build = answers.as_object().unwrap().iter().find(|(k, _)| k.ends_with("/builds/1")).unwrap().1;
    let home = build["snapshots"].as_array().unwrap().iter().find(|r| r["name"] == "refs/home").unwrap();
    assert_eq!(home["state"], "changed", "{home}");
    let head = git(&ci.root, &["rev-parse", "HEAD"]);
    fetched(&ci.root, &json!({ "run": "r", "commit": head.trim(), "fork": true }));
    let out = report(&[]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--trust-fork"));
    assert!(report(&["--trust-fork"]).status.success());
}

/// A run fetch didn't record as this repository's own (an older fetch, or a provider that didn't say) is treated as a
/// fork's, and its documents aren't opened, not even to read their pages, before a person says yes.
#[test]
fn a_run_not_recorded_as_trusted_is_a_forks() {
    let ci = ci_run();
    let head = git(&ci.root, &["rev-parse", "HEAD"]);
    fetched(&ci.root, &json!({ "run": "r", "commit": head.trim() }));
    doctor(&ci.root, |m| {
        let invoice = entry(m, "refs/invoice");
        let path = ci.root.join(".visualci").join(invoice["result"].as_str().unwrap());
        std::fs::write(&path, b"%PDF-1.4\nnot a document").unwrap();
        invoice["source_sha256"] = json!(visualci_core::sha256_hex(&std::fs::read(&path).unwrap()));
    });
    let said = refused(&ci, &[]);
    assert!(said.contains("may be from a fork") && said.contains("A person must decide"), "{said}");
    assert!(refused(&ci, &["--trust-fork"]).contains("pages can't be read"), "read only once trusted");
}

/// Only MuPDF draws within limits that don't depend on reading the pages right: with another engine, a fork's
/// documents are refused unless a person passes `--trust-fork` (a terminal's yes isn't asked for).
#[test]
fn another_engine_refuses_a_forks_documents() {
    let ci = ci_run();
    let yml = std::fs::read_to_string(ci.root.join("visualci.yml")).unwrap();
    std::fs::write(ci.root.join("visualci.yml"), format!("pdf:\n  engine: pdfbox\n{yml}")).unwrap();
    git(&ci.root, &["commit", "-qam", "pdfbox"]);
    let head = git(&ci.root, &["rev-parse", "HEAD"]);
    fetched(&ci.root, &json!({ "run": "r", "commit": head.trim(), "fork": true }));
    let said = refused(&ci, &[]);
    assert!(said.contains("its 1 new document wasn't drawn here: anyone may have made it,"), "{said}");
    assert!(said.contains("PDF engine draws without size limits") && said.contains("--trust-fork"), "{said}");
}
