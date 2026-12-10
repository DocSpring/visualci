//! `visualci verify`: Local VisualCI's check against the references a repository keeps, where visualci.yml's
//! `local.snapshots` says. The three kinds of mapping (beside the reference, two folders, in place against git), exit
//! statuses, `--update` and git staging, variants, removed snapshots, PDFs compared with PDFs (a fake mutool on PATH
//! draws their pages), and the symbolic-link and stay-inside protections.
#![cfg(unix)]

use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
}

fn git(root: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(root).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn repo(yml: &str) -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "user.name", "Test"]);
    std::fs::write(root.join("visualci.yml"), yml).unwrap();
    fake_mutool(&bin);
    Repo { _dir: dir, root, bin }
}

const FOLDERS: &str =
    "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n      complete: true\n";

/// A 40x30 image of one colour, with `dirty` black pixels in its fourth row.
fn png(path: &Path, rgb: [u8; 3], dirty: u32) {
    let mut img = image::RgbImage::from_pixel(40, 30, image::Rgb(rgb));
    for x in 0..dirty {
        img.put_pixel(x, 3, image::Rgb([0, 0, 0]));
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    img.save(path).unwrap();
}

/// A fake `mutool`: `-v` prints a version; `draw` copies each image the "PDF" lists, one path a line, to `page-<n>.png`
/// where `-o` says, and logs a line to `$FAKE_LOG`.
fn fake_mutool(bin: &Path) {
    let script = r#"#!/bin/sh
if [ "$1" = "-v" ]; then echo "mutool version 9.9.9" >&2; exit 0; fi
prev=""; for a in "$@"; do [ "$prev" = "-o" ] && dir=$(dirname "$a"); prev="$a"; last="$a"; done
[ -n "$FAKE_LOG" ] && echo draw >> "$FAKE_LOG"
n=0; while IFS= read -r line; do case "$line" in %*) continue;; esac; n=$((n+1)); cp "$line" "$dir/page-$n.png"; done < "$last"
"#;
    let mut file =
        std::fs::OpenOptions::new().create_new(true).write(true).mode(0o755).open(bin.join("mutool")).unwrap();
    std::io::Write::write_all(&mut file, script.as_bytes()).unwrap();
}

/// A "PDF" for the fake mutool: its pages are these images.
fn pdf(path: &Path, pages: &[&Path]) {
    let mut text = String::from("%PDF-1.4\n");
    for p in pages {
        text.push_str(&format!("{}\n", p.display()));
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn verify(r: &Repo, args: &[&str], env: &[(&str, &str)]) -> Output {
    let path = format!("{}:/usr/bin:/bin", r.bin.display());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_visualci"));
    cmd.arg("verify")
        .args(args)
        .current_dir(&r.root)
        .env("PATH", path)
        .env("VISUALCI_CACHE_DIR", r.root.join("../cache"));
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn out(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn manifest(r: &Repo) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(r.root.join(".visualci/manifest.json")).unwrap()).unwrap()
}

#[test]
fn two_folders_new_then_update_then_match_then_removed() {
    let r = repo(FOLDERS);
    png(&r.root.join("out/home.png"), [255, 255, 255], 0);
    png(&r.root.join("out/nav/menu.png"), [0, 0, 255], 0);

    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("2 snapshots, 2 new") && out(&o).contains("new      refs/nav/menu"), "{}", out(&o));
    let m = manifest(&r);
    assert_eq!(m["snapshots"][0]["reference"], "refs/home.png");
    assert_eq!(m["snapshots"][0]["source"], "out/home.png");
    assert_eq!(m["snapshots"][0]["pages"][0]["new_file"], "files/0001/1-new.png");
    assert!(r.root.join(".visualci/files/0001/1-new.png").is_file());

    let o = verify(&r, &["--update"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(
        git(&r.root, &["diff", "--cached", "--name-status", "--", "refs"]),
        "A\trefs/home.png\nA\trefs/nav/menu.png\n"
    );

    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(out(&o).contains("2 snapshots match their references"), "{}", out(&o));
    assert!(!r.root.join(".visualci/files").exists(), "an earlier run's files are cleared");
    assert_eq!(std::fs::read_to_string(r.root.join(".visualci/.gitignore")).unwrap(), "*\n");

    png(&r.root.join("refs/nav/menu.v2.png"), [0, 0, 255], 0);
    std::fs::remove_file(r.root.join("out/nav/menu.png")).unwrap();
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(out(&o).contains("removed  refs/nav/menu"), "{}", out(&o));
    assert_eq!(manifest(&r)["snapshots"][1]["pages"][0]["reference_file"], "files/0002/1-reference.png");
    let o = verify(&r, &["--update"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert!(!r.root.join("refs/nav/menu.png").exists() && !r.root.join("refs/nav/menu.v2.png").exists());
    assert!(r.root.join("refs/home.png").exists());
}

#[test]
fn beside_the_reference_a_change_fails_and_a_variant_accepts_it() {
    let yml = "local:\n  snapshots:\n    - new: \"**/{name}.received.{ext}\"\n      reference: \"{dir}/{name}.verified.{ext}\"\n";
    let r = repo(yml);
    png(&r.root.join("Tests/Home.verified.png"), [255, 255, 255], 0);
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(0), "no received file means it matched: {}", out(&o));
    assert!(out(&o).contains("nothing changed"), "{}", out(&o));

    png(&r.root.join("Tests/Home.received.png"), [255, 255, 255], 12);
    let o = verify(&r, &["--json"], &[]);
    assert_eq!(o.status.code(), Some(1));
    let m: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let home = &m["snapshots"][0];
    assert_eq!((home["name"].as_str(), home["state"].as_str()), (Some("Tests/Home.verified"), Some("changed")));
    let page = &home["pages"][0];
    assert_eq!(page["diff"]["changed_pixels"], 12);
    for key in ["new_file", "reference_file", "diff_file"] {
        assert!(r.root.join(".visualci").join(page[key].as_str().unwrap()).is_file(), "{key}");
    }

    png(&r.root.join("Tests/Home.verified.v3.png"), [255, 255, 255], 12);
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(out(&o).contains("1 matched a variant"), "{}", out(&o));
}

#[test]
fn in_place_against_git() {
    let r = repo("local:\n  snapshots:\n    - references: \"tests/**/*-snapshots/*.png\"\n      against: git\n");
    let shots = r.root.join("tests/home.spec.ts-snapshots");
    png(&shots.join("hero.png"), [255, 255, 255], 0);
    png(&shots.join("gone.png"), [255, 255, 255], 0);
    png(&shots.join("same.png"), [9, 9, 9], 0);
    git(&r.root, &["add", "-A"]);
    git(&r.root, &["commit", "-qm", "references"]);

    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));

    png(&shots.join("hero.png"), [255, 255, 255], 7);
    png(&shots.join("new.png"), [1, 1, 1], 0);
    std::fs::remove_file(shots.join("gone.png")).unwrap();
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    let text = out(&o);
    for line in [
        "removed  tests/home.spec.ts-snapshots/gone",
        "changed  tests/home.spec.ts-snapshots/hero (7 pixels",
        "new      tests/home.spec.ts-snapshots/new",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(!text.contains("same"), "{text}");
    let m = manifest(&r);
    assert_eq!(m["against"].as_str().map(str::len), Some(40));
    let hero = &m["snapshots"][1]["pages"][0];
    let old = std::fs::read(r.root.join(".visualci").join(hero["reference_file"].as_str().unwrap())).unwrap();
    assert_ne!(old, std::fs::read(shots.join("hero.png")).unwrap(), "the reference is HEAD's");

    let o = verify(&r, &["--update"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let staged = git(&r.root, &["diff", "--cached", "--name-status"]);
    assert_eq!(
        staged,
        "D\ttests/home.spec.ts-snapshots/gone.png\nM\ttests/home.spec.ts-snapshots/hero.png\nA\ttests/home.spec.ts-snapshots/new.png\n"
    );

    let o = verify(&r, &["--against", "no-such-branch"], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(out(&o).contains("which this repository doesn't have"), "{}", out(&o));
}

#[test]
fn pdfs_are_compared_with_pdfs_page_by_page() {
    let r = repo(FOLDERS);
    let (white, dirty, blue) = (r.root.join("p/white.png"), r.root.join("p/dirty.png"), r.root.join("p/blue.png"));
    png(&white, [255, 255, 255], 0);
    png(&dirty, [255, 255, 255], 9);
    png(&blue, [0, 0, 255], 0);
    let log = r.root.join("draws.log");
    let env = [("FAKE_LOG", log.to_str().unwrap())];
    let draws = || std::fs::read_to_string(&log).map_or(0, |s| s.lines().count());

    pdf(&r.root.join("refs/invoice.pdf"), &[&white, &blue]);
    std::fs::create_dir_all(r.root.join("out")).unwrap();
    std::fs::copy(r.root.join("refs/invoice.pdf"), r.root.join("out/invoice.pdf")).unwrap();
    let o = verify(&r, &[], &env);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(draws(), 0, "the same bytes aren't drawn");

    pdf(&r.root.join("out/invoice.pdf"), &[&white, &dirty]);
    let o = verify(&r, &[], &env);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("changed  refs/invoice (page 2 changed)"), "{}", out(&o));
    assert_eq!(manifest(&r)["renderer"], "mutool 9.9.9 140dpi");
    assert_eq!(draws(), 2);
    let o = verify(&r, &[], &env);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(draws(), 2, "both PDFs' pages come from the cache");

    pdf(&r.root.join("out/invoice.pdf"), &[&white]);
    let o = verify(&r, &[], &env);
    assert!(out(&o).contains("changed  refs/invoice (page 2 removed)"), "{}", out(&o));
    let o = verify(&r, &["--update"], &env);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(
        std::fs::read(r.root.join("refs/invoice.pdf")).unwrap(),
        std::fs::read(r.root.join("out/invoice.pdf")).unwrap()
    );
    assert!(!r.root.join(".visualci/cache").exists(), "no drawings in the repository");
    let cache = std::fs::read_dir(r.root.join("../cache")).unwrap().count();
    assert_eq!(cache, 3, "each PDF drawn once, kept in the user's cache");
}

#[test]
fn refuses_what_it_shouldnt_touch_or_cant_find() {
    let r = repo(FOLDERS);
    png(&r.root.join("out/home.png"), [255, 255, 255], 0);
    std::fs::create_dir_all(r.root.join(".visualci")).unwrap();
    std::fs::write(r.root.join(".visualci/notes.txt"), "mine").unwrap();
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(out(&o).contains("isn't a results folder"), "{}", out(&o));
    assert!(r.root.join(".visualci/notes.txt").exists());
    std::fs::remove_dir_all(r.root.join(".visualci")).unwrap();

    let cases = [
        ("uploads: [{path: out}]\n", "run `visualci init`"),
        ("local:\n  snapshots:\n    - new: out/{path}.png\n      reference: refs/{path}.pdf\n", "images with images"),
        ("local:\n  snapshots:\n    - new: out/{path}\n      reference: out/{path}\n", "its own reference"),
        ("local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/a.png\n", "are both the snapshot refs/a"),
    ];
    png(&r.root.join("out/two.png"), [1, 2, 3], 0);
    for (yml, expected) in cases {
        std::fs::write(r.root.join("visualci.yml"), yml).unwrap();
        let o = verify(&r, &[], &[]);
        assert_eq!(o.status.code(), Some(2), "{yml}: {}", out(&o));
        assert!(out(&o).contains(expected), "{yml}: {}", out(&o));
    }
    std::fs::remove_file(r.root.join("visualci.yml")).unwrap();
    let o = verify(&r, &[], &[]);
    assert!(out(&o).contains("there's no visualci.yml"), "{}", out(&o));
}

#[test]
fn two_files_one_reference_is_an_error() {
    let r = repo("local:\n  snapshots:\n    - new: \"out/*/{name}.png\"\n      reference: refs/{name}.png\n");
    png(&r.root.join("out/a/home.png"), [255, 255, 255], 0);
    png(&r.root.join("out/b/home.png"), [255, 255, 255], 0);
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(out(&o).contains("are both the snapshot refs/home"), "{}", out(&o));
}

#[test]
fn never_reads_or_writes_through_a_symbolic_link() {
    let r = repo(FOLDERS);
    let outside = r.root.join("../bashrc");
    std::fs::write(&outside, "export PS1=mine\n").unwrap();
    std::fs::create_dir_all(r.root.join("refs")).unwrap();
    std::os::unix::fs::symlink(&outside, r.root.join("refs/home.png")).unwrap();
    png(&r.root.join("out/home.png"), [255, 255, 255], 0);
    let o = verify(&r, &["--update"], &[]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(out(&o).contains("symbolic link"), "{}", out(&o));
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "export PS1=mine\n");
    std::fs::remove_file(r.root.join("refs/home.png")).unwrap();

    let elsewhere = r.root.join("../elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.root.join("refs/linked")).unwrap();
    png(&r.root.join("out/linked/a.png"), [255, 255, 255], 0);
    let o = verify(&r, &["--update"], &[]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none(), "nothing written through the linked folder");
    std::fs::remove_file(r.root.join("refs/linked")).unwrap();

    std::fs::remove_dir_all(r.root.join(".visualci")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.root.join(".visualci")).unwrap();
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none(), "no results through a linked folder");
}

#[test]
fn every_path_stays_inside_the_repository() {
    let r = repo(FOLDERS);
    let outside = r.root.join("../outside");
    png(&outside.join("a.png"), [1, 2, 3], 0);
    png(&r.root.join("out/a.png"), [255, 255, 255], 0);
    let before = std::fs::read(outside.join("a.png")).unwrap();
    let mapping =
        |reference: &str| format!("local:\n  snapshots:\n    - new: out/{{path}}\n      reference: \"{reference}\"\n");
    for (yml, expected) in [
        (
            "local: {results: ../outside, snapshots: [{new: \"out/{path}\", reference: \"refs/{path}\"}]}\n"
                .to_string(),
            "stay inside the repository",
        ),
        (mapping("../outside/{path}"), "leaves the repository"),
        (mapping("refs/../../outside/{path}"), "leaves the repository"),
        (mapping("/tmp/visualci-elsewhere/{path}"), "must be a relative path"),
        (
            "local:\n  snapshots:\n    - new: ../outside/{path}\n      reference: refs/{path}\n".to_string(),
            "can't use `.` or `..`",
        ),
    ] {
        std::fs::write(r.root.join("visualci.yml"), &yml).unwrap();
        let o = verify(&r, &["--update"], &[]);
        assert_eq!(o.status.code(), Some(2), "{yml}: {}", out(&o));
        assert!(out(&o).contains(expected), "{yml}: {}", out(&o));
        assert_eq!(std::fs::read(outside.join("a.png")).unwrap(), before, "{yml}: a.png survives");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1, "{yml}: nothing written beside it");
    }
}

#[test]
fn a_planted_link_in_the_results_folder_is_removed_not_followed() {
    let r = repo(FOLDERS);
    png(&r.root.join("out/home.png"), [255, 255, 255], 0);
    let checkout = r.root.join("../other-checkout");
    std::fs::create_dir_all(checkout.join("src")).unwrap();
    std::fs::write(checkout.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir_all(r.root.join(".visualci")).unwrap();
    std::fs::write(r.root.join(".visualci/manifest.json"), "{}").unwrap();
    std::os::unix::fs::symlink(r.root.join(".."), r.root.join(".visualci/cache")).unwrap();
    std::os::unix::fs::symlink(&checkout, r.root.join(".visualci/files")).unwrap();
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(checkout.join("src/main.rs").is_file(), "nothing deleted through the links");
    assert!(std::fs::symlink_metadata(r.root.join(".visualci/cache")).is_err(), "the link itself is gone");
}

#[test]
fn most_references_gone_is_a_warning() {
    let r = repo(FOLDERS);
    for name in ["a", "b", "c", "d", "e", "f"] {
        png(&r.root.join(format!("refs/{name}.png")), [255, 255, 255], 0);
    }
    png(&r.root.join("out/a.png"), [255, 255, 255], 0);
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(out(&o).contains("5 of the 6 references of local.snapshots[0] have no new file"), "{}", out(&o));
}

#[test]
fn git_lfs_references_are_compared_as_their_images() {
    let has_lfs = Command::new("git").args(["lfs", "version"]).output().is_ok_and(|o| o.status.success());
    if !has_lfs {
        // CI installs git-lfs (ci.yml's test job), so there it's a failure; elsewhere, a note
        assert!(std::env::var_os("CI").is_none(), "git-lfs isn't installed, and this test needs it in CI");
        eprintln!("git_lfs_references_are_compared_as_their_images: not run, as git-lfs isn't installed here");
        return;
    }
    let r = repo("local:\n  snapshots:\n    - references: \"shots/*.png\"\n      against: git\n");
    git(&r.root, &["lfs", "install", "--local"]);
    git(&r.root, &["lfs", "track", "*.png"]);
    png(&r.root.join("shots/home.png"), [255, 255, 255], 0);
    git(&r.root, &["add", "-A"]);
    git(&r.root, &["commit", "-qm", "references in LFS"]);
    let stored = git(&r.root, &["cat-file", "-p", "HEAD:shots/home.png"]);
    assert!(stored.starts_with("version https://git-lfs"), "the commit holds a pointer: {stored}");

    png(&r.root.join("shots/home.png"), [255, 255, 255], 7);
    let o = verify(&r, &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("changed  shots/home (7 pixels"), "compared with the image, not its pointer: {}", out(&o));
}
