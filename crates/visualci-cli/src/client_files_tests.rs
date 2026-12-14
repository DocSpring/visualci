//! Tests of `client::files`.

use super::*;

/// A file in a folder is named with `/` between its parts on every OS, and so is a prefix written with `\` (CI's
/// action-os job runs this on Windows and macOS).
#[test]
fn a_file_in_a_folder_is_named_with_slashes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("charts/dark")).unwrap();
    std::fs::write(dir.path().join("charts/dark/bar.png"), b"\x89PNG").unwrap();
    let (found, _) = super::collect(&[dir.path().to_path_buf()], "app/", false).unwrap();
    let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["app/charts/dark/bar"]);
    // A prefix written with backslashes, as on Windows, too
    let (found, _) = super::collect(&[dir.path().to_path_buf()], "crate\\snapshots\\", false).unwrap();
    let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["crate/snapshots/charts/dark/bar"]);
}

/// A prefix is the folder its names go in, so `prefix: screenshots` with a `screenshots/**` threshold matches (10 Dec
/// 2026, stranger run 6: it named `home.png` `screenshotshome`); one that ends in a separator is kept as written.
#[test]
fn a_prefix_is_a_folder_unless_it_ends_in_a_separator() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("home.png"), b"\x89PNG").unwrap();
    for (prefix, name) in [
        ("screenshots", "screenshots/home"),
        ("screenshots/", "screenshots/home"),
        ("app\\shots", "app/shots/home"),
        ("v2-", "v2-home"),
        ("v2_", "v2_home"),
        ("v2.", "v2.home"),
        ("", "home"),
    ] {
        let (found, _) = super::collect(&[dir.path().to_path_buf()], prefix, false).unwrap();
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, [name], "prefix {prefix:?}");
    }
    // Twice is the same as once: visualci.yml's upload prefix goes after the command line's
    assert_eq!(super::folder_prefix(&super::folder_prefix("shots")), "shots/");
}

#[test]
fn files_that_differ_only_by_extension_clash_unless_extensions_are_kept() {
    let dir = std::env::temp_dir().join(format!("visualci-clash-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("emails")).unwrap();
    std::fs::write(dir.join("emails/welcome.html"), "<p>Hi</p>").unwrap();
    std::fs::write(dir.join("emails/welcome.txt"), "Hi").unwrap();
    let snaps = |keep: bool| -> Vec<Snapshot> {
        collect(std::slice::from_ref(&dir), "e/", keep)
            .unwrap()
            .0
            .into_iter()
            .map(|(name, path)| Snapshot {
                name,
                platform: String::new(),
                path,
                threshold: None,
                engine: None,
                format: None,
                content: None,
                ignore: None,
                meta: None,
                error: None,
                kind: None,
            })
            .collect()
    };
    let err = check_unique(&snaps(false)).unwrap_err().to_string();
    assert!(err.contains("e/emails/welcome:") && err.contains("welcome.html") && err.contains("welcome.txt"), "{err}");
    assert!(err.contains("--keep-extension"), "{err}");
    let kept = snaps(true);
    check_unique(&kept).unwrap();
    let mut names: Vec<&str> = kept.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["e/emails/welcome.html", "e/emails/welcome.txt"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sends_text_of_any_kind_and_skips_binaries_with_a_reason() {
    let dir = std::env::temp_dir().join(format!("visualci-collect-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/guide.md"), "# Guide\n").unwrap();
    std::fs::write(dir.join("config.yaml"), "a: 1\n").unwrap();
    std::fs::write(dir.join("icon.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("data.bin"), [0u8, 159, 146, 150]).unwrap();
    std::fs::write(dir.join(".DS_Store"), "x").unwrap();
    std::fs::write(dir.join("utf8.txt"), "caf\u{e9} ✓").unwrap();
    // An Office document is binary, but sent: the renderer converts it (sc-12360)
    std::fs::write(dir.join("report.docx"), b"PK\x03\x04\0\0").unwrap();
    let (sent, skipped) = collect(std::slice::from_ref(&dir), "", false).unwrap();
    let names: Vec<&str> = sent.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["config", "docs/guide", "icon", "report", "utf8"]);
    let reasons: Vec<(String, &str)> =
        skipped.iter().map(|(p, r)| (p.file_name().unwrap().to_string_lossy().into_owned(), r.as_str())).collect();
    assert_eq!(reasons.len(), 2);
    assert!(reasons.iter().any(|(n, r)| n == ".DS_Store" && *r == "hidden file"));
    assert!(reasons.iter().any(|(n, r)| n == "data.bin" && r.starts_with("binary")));
    std::fs::remove_dir_all(&dir).unwrap();
    // A multi-byte character cut off at the end of the sample is still text.
    assert!(!looks_binary(&"✓".as_bytes()[..2]));
}

/// A symbolic link to a file outside the folder (`out/key.png -> ~/.ssh/id_ed25519`) is never sent, nor read as a
/// framework's snapshot file; one to a file inside it is. A link to a folder is never walked, so one back to a parent
/// doesn't loop.
#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(out.join("nested")).unwrap();
    std::fs::write(dir.path().join("secret.png"), b"\x89PNG private").unwrap();
    std::fs::write(dir.path().join("secret.snap"), "exports[`a 1`] = `private`;\n").unwrap();
    std::fs::write(out.join("home.png"), b"\x89PNG").unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret.png"), out.join("key.png")).unwrap();
    std::os::unix::fs::symlink(dir.path(), out.join("nested/up")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret.snap"), out.join("leak.snap")).unwrap();
    std::os::unix::fs::symlink(out.join("home.png"), out.join("alias.png")).unwrap();
    std::os::unix::fs::symlink(&out, out.join("nested/self")).unwrap();
    let (found, skipped) = super::collect(std::slice::from_ref(&out), "", false).unwrap();
    let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["alias", "home"], "a link inside the folder is fine");
    let left: Vec<_> =
        skipped.iter().map(|(p, why)| (p.file_name().unwrap().to_string_lossy().into_owned(), why)).collect();
    assert!(left.iter().any(|(n, why)| n == "key.png" && why.contains("symbolic link")), "{left:?}");
    assert!(left.iter().any(|(n, _)| n == "up"), "a linked folder outside too: {left:?}");
    assert!(left.iter().any(|(n, why)| n == "self" && why.contains("folder")), "a link back to a parent: {left:?}");
    let (snapshots, _) = super::collect_framework_snapshots(std::slice::from_ref(&out), None, "").unwrap();
    assert!(snapshots.is_empty(), "the linked .snap file isn't read");
}

#[test]
fn from_names_the_plain_files_it_skipped_in_snapshots_folders() {
    // Feedback #1: Vitest's toMatchFileSnapshot writes invoice.html beside the .snap file, and --from skipped it unsaid
    let dir = tempfile::tempdir().unwrap();
    let snaps = dir.path().join("src/__snapshots__");
    std::fs::create_dir_all(&snaps).unwrap();
    std::fs::write(snaps.join("invoice.test.ts.snap"), "exports[`totals 1`] = `42`;\n").unwrap();
    std::fs::write(snaps.join("invoice.html"), "<p>42</p>").unwrap();
    std::fs::write(dir.path().join("src/README.md"), "not a snapshot folder").unwrap();
    let (found, skipped) = super::collect_framework_snapshots(&[dir.path().to_path_buf()], None, "").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(skipped, [snaps.join("invoice.html")], "only files in __snapshots__ folders are named");
    let warning = crate::uploads::skipped_warning(&skipped[0], 3);
    assert!(warning.starts_with("--from reads .snap and .ambr files, so it skipped "), "{warning}");
    assert!(warning.contains("invoice.html and 2 more in __snapshots__") && warning.ends_with("without --from"));
}
