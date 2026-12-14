use super::*;

#[test]
fn keys_must_have_cigens_shape() {
    let hash = "0123456789abcdef".repeat(4);
    assert!(valid_key(&format!("cigen/1/0/test/{hash}")));
    assert!(valid_key(&format!("cigen/12/3/build_linux-arm/{hash}")));
    assert!(valid_key(&format!("cigen/4294967295/0/t/{hash}")));
    for bad in [
        "cigen/1/0/test".to_string(),
        format!("cigen/1/0/test/{hash}/extra"),
        format!("cigen/x/0/test/{hash}"),
        format!("cigen/01/0/test/{hash}"),
        format!("cigen/4294967296/0/test/{hash}"),
        format!("cigen/1/0//{hash}"),
        format!("cigen/1/0/te st/{hash}"),
        format!("cigen/1/0/{}/{hash}", "j".repeat(101)),
        format!("cigen/1/0/test/{}", hash.to_uppercase()),
        format!("cigen/1/0/test/{}", &hash[1..]),
        format!("other/1/0/test/{hash}"),
    ] {
        assert!(!valid_key(&bad), "{bad}");
    }
}

#[test]
fn only_a_push_to_the_default_branch_is_trusted() {
    assert_eq!(scope("push", "refs/heads/main", Some("main"), &[]), "trusted");
    assert_eq!(scope("push", "refs/heads/main", Some("develop"), &[]), "refs/heads/main");
    assert_eq!(scope("push", "refs/heads/main", None, &[]), "refs/heads/main");
    assert_eq!(scope("workflow_dispatch", "refs/heads/main", Some("main"), &[]), "refs/heads/main");
    assert_eq!(scope("schedule", "refs/heads/main", Some("main"), &[]), "refs/heads/main");
    assert_eq!(scope("pull_request", "refs/pull/7/merge", Some("main"), &[]), "refs/pull/7/merge");
    assert_eq!(scope("push", "refs/heads/main-x", Some("main"), &[]), "refs/heads/main-x");
}

#[test]
fn a_push_to_a_trusted_ref_is_trusted() {
    let listed = ["release/*".to_string(), "stable".to_string()];
    assert_eq!(scope("push", "refs/heads/release/2.1", Some("main"), &listed), "trusted");
    assert_eq!(scope("push", "refs/heads/stable", None, &listed), "trusted");
    // Only that branch, or those starting with the rest of a pattern
    assert_eq!(scope("push", "refs/heads/stable-2", None, &listed), "refs/heads/stable-2");
    assert_eq!(scope("push", "refs/heads/releases", None, &listed), "refs/heads/releases");
    // Only pushes, and only branches
    assert_eq!(scope("pull_request", "refs/heads/stable", None, &listed), "refs/heads/stable");
    assert_eq!(scope("push", "refs/tags/stable", None, &listed), "refs/tags/stable");
    // A private repository without the App lists its default branch
    assert_eq!(scope("push", "refs/heads/main", None, &["main".to_string()]), "trusted");
}

#[test]
fn a_record_body_keeps_only_the_protocol_s_fields() {
    let key = format!("cigen/1/0/test/{}", "a".repeat(64));
    let r = record_body(&json!({
        "key": key, "job": "test", "sha": "f".repeat(40), "ref": "refs/heads/main",
        "run_url": "https://github.com/a/b/actions/runs/1", "run_attempt": 2, "cigen_version": "0.4.0",
    }))
    .expect("taken");
    assert_eq!((r.job.as_str(), r.run_attempt, r.cigen_version.as_deref()), ("test", Some(2), Some("0.4.0")));
    // A link that isn't https isn't kept
    let r = record_body(&json!({ "key": key, "job": "test", "run_url": "javascript:alert(1)" })).expect("taken");
    assert_eq!(r.run_url, None);
    for bad in [
        json!({ "key": key }),
        json!({ "key": "cigen/1/0/test/ab", "job": "test" }),
        json!({ "key": key, "job": "a b" }),
        json!({ "key": key, "job": "test", "cigen_version": "v".repeat(301) }),
        json!({ "key": key, "job": "test", "run_attempt": 0 }),
    ] {
        assert!(record_body(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_lookup_asks_each_key_once_and_at_most_256() {
    let key = format!("cigen/1/0/test/{}", "a".repeat(64));
    assert_eq!(lookup_keys(&json!({ "keys": [key, key] })).expect("taken"), vec![key.clone()]);
    assert!(lookup_keys(&json!({ "keys": vec![key.clone(); 257] })).is_err());
    assert!(lookup_keys(&json!({ "keys": "x" })).is_err());
    assert!(lookup_keys(&json!({ "keys": [1] })).is_err());
}
