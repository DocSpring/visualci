use serde_json::json;

fn snapshot(name: &str, content: &[u8]) -> crate::Snapshot {
    crate::Snapshot {
        name: name.to_string(),
        platform: "laptop".to_string(),
        path: format!("screenshots/{name}.png").into(),
        threshold: None,
        engine: None,
        format: None,
        content: Some(content.to_vec()),
        ignore: None,
        meta: None,
        error: None,
        kind: None,
    }
}

#[test]
fn a_folder_outside_git_publishes_to_the_default_branch_under_its_files_hash() {
    let outside = || json!({ "commit": "unknown", "branch": "unknown" });
    let (a, b) = (snapshot("billing/1440-light", b"one"), snapshot("billing/1440-dark", b"two"));
    let mut first = outside();
    super::outside_git(&mut first, &[a.clone(), b.clone()]).unwrap();
    // The server takes an empty branch as the project's default branch.
    assert_eq!(first["branch"], "");
    assert_eq!(first["source"], "folder");
    let commit = first["commit"].as_str().unwrap();
    assert_eq!(commit.len(), 40);
    assert!(commit.chars().all(|c| c.is_ascii_hexdigit()));
    // The same files in any order are the same commit; other content is another.
    let mut again = outside();
    super::outside_git(&mut again, &[b.clone(), a.clone()]).unwrap();
    assert_eq!(again["commit"], first["commit"]);
    let mut changed = outside();
    super::outside_git(&mut changed, &[a, snapshot("billing/1440-dark", b"three")]).unwrap();
    assert_ne!(changed["commit"], first["commit"]);
    // Inside git (or with VISUALCI_BRANCH and VISUALCI_COMMIT), nothing changes.
    let mut git = json!({ "commit": "abc123", "branch": "main" });
    super::outside_git(&mut git, &[]).unwrap();
    assert_eq!(git, json!({ "commit": "abc123", "branch": "main" }));
}

#[test]
fn an_abort_message_keeps_no_query_strings() {
    assert_eq!(
        super::without_query_strings(
            "uploading page 3: error sending request for url (https://r2.example.com/b/x.png?X-Amz-Signature=abc&y=1): timed out"
        ),
        "uploading page 3: error sending request for url (https://r2.example.com/b/x.png?…): timed out"
    );
    assert_eq!(super::without_query_strings("no url here"), "no url here");
    assert_eq!(super::without_query_strings("see https://visualci.com/docs#x"), "see https://visualci.com/docs#…");
    assert_eq!(super::without_query_strings("at http://h/p ok"), "at http://h/p ok");
}

#[test]
fn a_download_summary_counts_snapshots_by_state() {
    let download = json!({"bytes": 4_200_000, "summary": {"snapshots": 12, "by_state": {"added": 2, "changed": 10}}});
    assert_eq!(
        download_summary(&download, Path::new("visualci-build-7"), 37),
        "12 snapshots (2 added, 10 changed), 37 files, 4.2 MB compressed, into visualci-build-7/ (manifest.json \
         lists them)"
    );
}

#[test]
fn publish_sends_to_the_gallerys_environment_else_ci() {
    use visualci_core::config::Config;
    assert_eq!(publish_environment(None), "ci");
    let plain = Config::from_json(&serde_json::json!({ "project": "acme/web" })).unwrap();
    assert_eq!(publish_environment(Some(&plain)), "ci");
    let laptop = Config::from_json(&serde_json::json!({ "gallery": {
        "environment": "laptop", "groups": [{ "name": "Web", "include": ["web/**"] }],
    } }))
    .unwrap();
    assert_eq!(publish_environment(Some(&laptop)), "laptop");
}
use super::*;

#[test]
fn a_manifest_entry_with_an_error_and_no_path_is_a_failure() {
    let dir = std::env::temp_dir().join(format!("visualci-manifest-fail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = dir.join("manifest.jsonl");
    std::fs::write(
        &manifest,
        "{\"name\": \"invoices/acme\", \"path\": \"acme.pdf\"}\n{\"name\": \"invoices/globex\", \"error\": \"boom\", \"kind\": \"document\"}\n",
    )
    .unwrap();
    let snapshots = crate::manifest::read(&manifest).unwrap();
    assert_eq!(snapshots[0].error, None);
    assert_eq!(snapshots[0].path, PathBuf::from("acme.pdf"));
    assert_eq!((snapshots[1].error.as_deref(), snapshots[1].kind.as_deref()), (Some("boom"), Some("document")));

    std::fs::write(&manifest, "{\"name\": \"a\", \"path\": \"a.pdf\", \"error\": \"boom\"}\n").unwrap();
    assert!(format!("{:#}", crate::manifest::read(&manifest).unwrap_err()).contains("not both"));
    std::fs::write(&manifest, "{\"name\": \"a\"}\n").unwrap();
    assert!(format!("{:#}", crate::manifest::read(&manifest).unwrap_err()).contains("give the file's path"));
    // A derived snapshot's rectangles reach the registration as its `meta`
    std::fs::write(
        &manifest,
        "{\"name\": \"landing\", \"path\": \"a.pdf\", \"meta\": {\"derived_rects\": [[1, 2, 3, 4]]}}\n",
    )
    .unwrap();
    let meta = crate::manifest::read(&manifest).unwrap().remove(0).meta;
    assert_eq!(meta, Some(serde_json::json!({ "derived_rects": [[1, 2, 3, 4]] })));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_message_is_cut_at_a_character() {
    assert_eq!(truncate_bytes("héllo", 2), "h");
    assert_eq!(truncate_bytes("héllo", 3), "hé");
    assert_eq!(truncate_bytes("hi", 10), "hi");
}

#[test]
fn names_saved_images_by_their_label() {
    assert_eq!(
        image_file_name(2, "Page 2 (changed), diff, cropped to the changes:", "png"),
        "02-page-2-changed-diff-cropped-to-the-changes.png"
    );
    assert_eq!(image_file_name(1, "", "jpg"), "01.jpg");
    assert_eq!(image_file_name(3, &"x".repeat(200), "png"), "03.png");
}

#[test]
fn saves_a_results_images_in_order() {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(format!("visualci-cli-test-{}", std::process::id()));
    let png = base64::engine::general_purpose::STANDARD.encode(b"png bytes");
    let result = json!({ "content": [
        { "type": "text", "text": "{\"name\": \"receipt.pdf\"}" },
        { "type": "text", "text": "Page 1 (changed), base:" },
        { "type": "image", "data": png, "mimeType": "image/png" },
        { "type": "text", "text": "Page 1 (changed), head:" },
        { "type": "image", "data": png, "mimeType": "image/jpeg" },
    ] });
    let paths = save_tool_images(&result, &dir).unwrap();
    let names: Vec<_> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["01-page-1-changed-base.png", "02-page-1-changed-head.jpg"]);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), b"png bytes");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn indents_json_text() {
    assert_eq!(readable(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
    assert_eq!(readable("Page 1 (changed), base:"), "Page 1 (changed), base:");
}

fn build(passed: Option<bool>, blocked: bool) -> client::Build {
    serde_json::from_value(json!({
        "id": "b", "number": 1, "project": "acme/web", "state": "completed", "review_state": "none",
        "conclusion": null, "ci_mode": "review", "passed": passed, "stats": {}, "error": null, "url": "u",
        "blocked": if blocked { json!({ "message": "Out of credits", "resolved": false }) } else { json!(null) },
    }))
    .unwrap()
}

#[test]
fn test_exits_with_the_commands_failure_first() {
    assert_eq!(test_exit_code(101, &build(Some(true), false), false), 101);
    assert_eq!(test_exit_code(0, &build(Some(true), false), false), 0);
    assert_eq!(test_exit_code(0, &build(Some(false), false), false), 1);
    assert_eq!(test_exit_code(0, &build(None, false), false), 3);
    assert_eq!(test_exit_code(0, &build(None, false), true), 0);
    assert_eq!(test_exit_code(0, &build(Some(true), true), false), BLOCKED);
}

#[cfg(unix)]
#[test]
fn runs_the_test_command_with_the_build() {
    let connection = Connection { api_url: None, token: None, project: Some("acme/web".into()) };
    let sh = |script: &str| vec!["sh".to_string(), "-c".to_string(), script.to_string()];
    let ok = r#"[ "$VISUALCI_BUILD_ID" = b-1 ] && [ "$VISUALCI_MODE" = local ] && [ "$VISUALCI_PROJECT" = acme/web ]"#;
    assert_eq!(run_tests(&sh(ok), "b-1", "local", &connection, None).unwrap(), 0);
    assert_eq!(run_tests(&sh(r#"[ "$VISUALCI_MODE" = ci ]"#), "b-1", "ci", &connection, None).unwrap(), 0);
    assert_eq!(run_tests(&sh("exit 7"), "b-1", "local", &connection, None).unwrap(), 7);
    // Interrupted: 128 + SIGINT, and this process is still here to finalize. The command itself still stops on
    // Ctrl-C (an ignored SIGINT would leave it running).
    assert_eq!(run_tests(&sh("kill -INT $$; sleep 5"), "b-1", "local", &connection, None).unwrap(), 130);
}

#[test]
fn leaves_out_null_arguments() {
    assert_eq!(without_nulls(json!({ "build": "12", "only": null })), json!({ "build": "12" }));
}
