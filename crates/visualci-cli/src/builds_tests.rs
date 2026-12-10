use serde_json::json;

use super::*;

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
