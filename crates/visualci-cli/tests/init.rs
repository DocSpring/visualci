//! `visualci init`: from each fixture's repository layout (tests/fixtures/init, one per detector, from the real
//! tools' defaults), the visualci.yml it writes, and that it changes nothing else. Then what it writes working with
//! `visualci verify`, and an existing visualci.yml.
#![cfg(unix)]

mod common;
use common::{git, init, png};

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/init");

/// A fixture's layout, built and committed, and the visualci.yml it should get.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    expected: String,
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    if path.extension().is_some_and(|e| e == "png" || e == "jpg") {
        png(&path, [40, 90, 200], 0);
    } else if path.extension().is_some_and(|e| e == "pdf") {
        std::fs::write(&path, "%PDF-1.4\n%%EOF\n").unwrap();
    } else {
        std::fs::write(&path, text).unwrap();
    }
}

/// Builds the fixture `name` (see the folder's README): `---` files committed unless its .gitignore ignores them,
/// `+++` files written after the commit.
fn fixture(name: &str) -> Fixture {
    let text = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let (layout, expected) = text.split_once("=== visualci.yml\n").expect("a `=== visualci.yml` section");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    init(&root, "");
    std::fs::remove_file(root.join("visualci.yml")).unwrap();
    let mut files: Vec<(bool, String, String)> = Vec::new();
    for line in layout.lines().skip(1) {
        if let Some(path) = line.strip_prefix("--- ") {
            files.push((false, path.into(), String::new()));
        } else if let Some(path) = line.strip_prefix("+++ ") {
            files.push((true, path.into(), String::new()));
        } else {
            let (_, _, body) = files.last_mut().expect("a line before the first file");
            body.push_str(line);
            body.push('\n');
        }
    }
    for (_, path, body) in files.iter().filter(|(after, ..)| !after) {
        write(&root, path, body);
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "layout"]);
    for (_, path, body) in files.iter().filter(|(after, ..)| *after) {
        write(&root, path, body);
    }
    Fixture { _dir: dir, root, expected: expected.to_string() }
}

fn visualci(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_visualci")).args(args).current_dir(root).output().unwrap()
}

fn status(root: &Path) -> String {
    git(root, &["status", "--porcelain", "--untracked-files=all", "--ignored"])
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn each_fixture_gets_its_mappings_and_nothing_else_changes() {
    let mut names: Vec<String> = std::fs::read_dir(FIXTURES)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".txt"))
        .collect();
    names.sort();
    assert!(names.len() >= 16, "{names:?}");
    for name in names {
        let f = fixture(&name);
        let before = status(&f.root);
        let o = visualci(&f.root, &["init"]);
        assert!(o.status.success(), "{name}: {}", text(&o));
        let written = std::fs::read_to_string(f.root.join("visualci.yml")).unwrap();
        assert_eq!(written, f.expected, "{name}: {}", text(&o));
        let after = status(&f.root);
        assert_eq!(after.replace("?? visualci.yml\n", ""), before, "{name} changed more than visualci.yml");
        let check = visualci(&f.root, &["config", "check"]);
        assert!(check.status.success(), "{name}: {}", text(&check));
    }
}

#[test]
fn a_project_with_no_references_gets_them_from_verify_update() {
    let f = fixture("solidcraft.txt");
    let o = visualci(&f.root, &["init"]);
    let out = text(&o);
    assert!(out.contains("renders/: 14 new files"), "{out}");
    assert!(out.contains("`visualci verify --update` copies these files to visualci/references/"), "{out}");
    assert_eq!(visualci(&f.root, &["verify"]).status.code(), Some(1), "everything is new");
    let o = visualci(&f.root, &["verify", "--update"]);
    assert!(o.status.success(), "{}", text(&o));
    let staged = git(&f.root, &["diff", "--cached", "--name-only"]);
    assert_eq!(staged.lines().filter(|l| l.starts_with("visualci/references/corpus/")).count(), 12, "{staged}");
    assert!(staged.contains("visualci/references/rib-tub-iso.png"), "{staged}");
    let o = visualci(&f.root, &["verify"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn references_updated_in_place_are_compared_with_git() {
    let f = fixture("playwright.txt");
    assert!(visualci(&f.root, &["init"]).status.success());
    assert_eq!(visualci(&f.root, &["verify"]).status.code(), Some(0));
    // The tests ran with --update-snapshots=changed and rewrote one reference.
    png(&f.root.join("tests/home.spec.ts-snapshots/home-1-chromium-linux.png"), [40, 90, 200], 30);
    let o = visualci(&f.root, &["verify"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
}

#[test]
fn an_existing_visualci_yml_keeps_what_it_has() {
    let f = fixture("laravel-rust.txt");
    std::fs::write(f.root.join("visualci.yml"), "# hosted uploads\nuploads:\n  - path: out\n").unwrap();
    let o = visualci(&f.root, &["init"]);
    assert!(o.status.success(), "{}", text(&o));
    let written = std::fs::read_to_string(f.root.join("visualci.yml")).unwrap();
    let block = f.expected.split_once('\n').unwrap().1;
    assert_eq!(written, format!("# hosted uploads\nuploads:\n  - path: out\n\n{block}"));

    // Run again, it leaves the file alone and prints what it would write.
    let o = visualci(&f.root, &["init"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("visualci.yml already has `local:`"), "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains(block), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(f.root.join("visualci.yml")).unwrap(), written);
}

#[test]
fn capybara_says_which_of_its_files_git_should_ignore() {
    let f = fixture("capybara-no-gitignore.txt");
    let out = text(&visualci(&f.root, &["init", "--print"]));
    assert!(out.contains("Add *.base.png, *.diff.png, *.attempt_*.png to .gitignore"), "{out}");
    let f = fixture("capybara.txt");
    let out = text(&visualci(&f.root, &["init", "--print"]));
    assert!(out.contains("Run your tests as they are"), "{out}");
}

#[test]
fn print_writes_nothing() {
    let f = fixture("verify-dotnet.txt");
    let o = visualci(&f.root, &["init", "--print"]);
    assert!(o.status.success(), "{}", text(&o));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("Verify: 2 references, 1 new file"), "{out}");
    assert!(out.contains(f.expected.split_once('\n').unwrap().1), "{out}");
    assert!(!f.root.join("visualci.yml").exists());
}

#[test]
fn from_a_subfolder_it_writes_at_the_top() {
    let f = fixture("cypress-screenshots.txt");
    let o = visualci(&f.root.join("cypress/e2e"), &["init"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(f.root.join("visualci.yml")).unwrap(), f.expected);
}

#[test]
fn nothing_found_or_no_git_says_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let o = visualci(&root, &["init"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("isn't in a git repository"), "{}", text(&o));

    init(&root, "");
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    let o = visualci(&root, &["init"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        text(&o).contains("run your tests so they write their files, then run `visualci init` again"),
        "{}",
        text(&o)
    );
    assert_eq!(std::fs::read_to_string(root.join("visualci.yml")).unwrap(), "", "an empty visualci.yml is left alone");
}
