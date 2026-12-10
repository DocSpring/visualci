//! Approving writes the bytes the comparison read, or nothing (security review F1 of #714).

use visualci_core::local::{Kind, State};

use super::*;

fn snapshot(sha_of: &[u8]) -> Snapshot {
    Snapshot {
        name: "refs/home".into(),
        kind: Kind::Image,
        state: State::Changed,
        mapping: 0,
        reference: "refs/home.png".into(),
        source: Some("out/home.png".into()),
        source_sha256: Some(visualci_core::sha256_hex(sha_of)),
        result: None,
        pages: Vec::new(),
    }
}

#[test]
fn approving_writes_only_the_bytes_the_comparison_read() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("out")).unwrap();
    std::fs::create_dir_all(base.join("refs")).unwrap();
    std::fs::write(base.join("refs/home.png"), b"old").unwrap();
    // The tests wrote the file again after the comparison read "compared"
    std::fs::write(base.join("out/home.png"), b"rewritten").unwrap();
    let error = accept(&snapshot(b"compared"), base, false).unwrap_err();
    assert_eq!(error.downcast_ref::<Changed>().map(|c| c.0.as_str()), Some("out/home.png"));
    assert_eq!(std::fs::read(base.join("refs/home.png")).unwrap(), b"old", "nothing written");
    let error = accept(&snapshot(b"compared"), base, true).unwrap_err();
    assert!(error.downcast_ref::<Changed>().is_some(), "in place too: {error}");

    let touched = accept(&snapshot(b"rewritten"), base, false).unwrap();
    assert_eq!(touched, [(base.join("refs/home.png"), Some(b"rewritten".to_vec()))]);
    assert_eq!(std::fs::read(base.join("refs/home.png")).unwrap(), b"rewritten");
}

#[test]
fn a_new_file_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("refs/home.v2.png");
    write(dir.path(), &to, b"one", true).unwrap();
    assert!(write(dir.path(), &to, b"two", true).is_err());
    assert_eq!(std::fs::read(&to).unwrap(), b"one");
    write(dir.path(), &to, b"three", false).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"three");
}

#[test]
fn staging_records_the_checked_bytes_whatever_the_file_holds_now() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    super::super::find::git(base, &["init", "-q"]).unwrap();
    std::fs::create_dir_all(base.join("refs")).unwrap();
    // The working tree moved on after the check: the index still gets what was checked
    std::fs::write(base.join("refs/home.png"), b"rewritten meanwhile").unwrap();
    std::fs::write(base.join("refs/gone.png"), b"x").unwrap();
    let items = vec![(base.join("refs/home.png"), Some(b"checked".to_vec())), (base.join("refs/gone.png"), None)];
    let staging = stage_exact(base, &items);
    assert!(staging.ok);
    assert_eq!(staging.differs, ["refs/home.png"], "the working tree's file isn't what was staged");
    let staged = super::super::find::git(base, &["show", ":refs/home.png"]).unwrap();
    assert_eq!(staged, b"checked");
    let listed = super::super::find::git(base, &["ls-files", "--", "refs/gone.png"]).unwrap();
    assert_eq!(listed, b"refs/gone.png\n", "a path without bytes is staged as the working tree has it");
    assert!(!stage_exact(&base.join("not-a-repo-in-here"), &items).ok, "a failure says so");
}

#[test]
fn a_snapshot_with_no_recorded_hash_is_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("out")).unwrap();
    std::fs::write(base.join("out/home.png"), b"new").unwrap();
    let mut e = snapshot(b"new");
    e.source_sha256 = None;
    assert!(accept(&e, base, false).unwrap_err().downcast_ref::<Changed>().is_some());
    assert!(!base.join("refs/home.png").exists());
}

#[test]
fn a_reference_is_replaced_whole_through_a_file_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("refs/home.png");
    write(dir.path(), &to, b"old", false).unwrap();
    write(dir.path(), &to, b"new", false).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"new");
    let left: Vec<_> = std::fs::read_dir(dir.path().join("refs")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["home.png"], "no temporary file is left");
}

#[test]
fn a_new_file_that_cant_be_placed_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("refs/home.v2.png");
    write(dir.path(), &to, b"theirs", true).unwrap();
    assert!(write(dir.path(), &to, b"mine", true).is_err());
    assert_eq!(std::fs::read(&to).unwrap(), b"theirs", "never replaced");
    let left: Vec<_> = std::fs::read_dir(dir.path().join("refs")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["home.v2.png"], "and no temporary file is left");
}

#[cfg(unix)]
#[test]
fn replacing_a_reference_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("refs/run.png");
    write(dir.path(), &to, b"old", false).unwrap();
    std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(dir.path(), &to, b"new", false).unwrap();
    assert_eq!(std::fs::metadata(&to).unwrap().permissions().mode() & 0o777, 0o755);
}
