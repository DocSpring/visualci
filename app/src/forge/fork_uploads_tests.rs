use serde_json::{Value, json};

use super::*;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn claim() -> Claim {
    Claim { repository: "antvis/L7".into(), pr_number: 7, commit: SHA.into(), run_id: 99, project: None, proof: None }
}

fn repo() -> Value {
    json!({ "full_name": "antvis/L7", "private": false, "visibility": "public" })
}

fn pr() -> Value {
    json!({
        "state": "open",
        "head": { "sha": SHA, "label": "someone:setup", "repo": { "full_name": "someone/L7" } },
        "base": { "ref": "master" },
    })
}

fn run() -> Value {
    json!({
        "repository": { "full_name": "antvis/L7" },
        "head_repository": { "full_name": "someone/L7" },
        "head_sha": SHA,
        "event": "pull_request",
        "status": "in_progress",
    })
}

fn refusal(repo: &Value, pr: &Value, run: &Value) -> String {
    check(repo, pr, run, &claim()).expect_err("refused").0
}

#[test]
fn an_open_fork_pull_request_with_its_run_in_progress_passes() {
    assert_eq!(check(&repo(), &pr(), &run(), &claim()), Ok(("someone:setup".into(), "master".into())));
    let mut queued = run();
    queued["status"] = json!("queued");
    assert!(check(&repo(), &pr(), &queued, &claim()).is_ok());
}

#[test]
fn a_private_repository_is_refused() {
    let mut private = repo();
    private["private"] = json!(true);
    assert!(refusal(&private, &pr(), &run()).contains("public repositories only"));
    let mut internal = repo();
    internal["visibility"] = json!("internal");
    assert!(refusal(&internal, &pr(), &run()).contains("public repositories only"));
    assert!(refusal(&json!({ "full_name": "antvis/L7" }), &pr(), &run()).contains("public repositories only"));
}

#[test]
fn the_pull_request_must_be_open_from_a_fork_at_the_commit() {
    let mut closed = pr();
    closed["state"] = json!("closed");
    assert!(refusal(&repo(), &closed, &run()).contains("isn't open"));
    let mut own = pr();
    own["head"]["repo"]["full_name"] = json!("antvis/L7");
    assert!(refusal(&repo(), &own, &run()).contains("isn't from a fork"));
    let mut deleted_fork = pr();
    deleted_fork["head"]["repo"] = Value::Null;
    assert!(refusal(&repo(), &deleted_fork, &run()).contains("isn't from a fork"));
    let mut moved = pr();
    moved["head"]["sha"] = json!("f".repeat(40));
    assert!(refusal(&repo(), &moved, &run()).contains("head commit"));
    assert!(refusal(&repo(), &Value::Null, &run()).contains("isn't open"), "no such pull request");
}

#[test]
fn a_run_of_another_repository_commit_event_or_fork_is_refused() {
    for (field, value) in [
        ("repository", json!({ "full_name": "evil/L7" })),
        ("head_repository", json!({ "full_name": "other/L7" })),
        ("head_sha", json!("f".repeat(40))),
        ("event", json!("pull_request_target")),
        ("event", json!("push")),
    ] {
        let mut forged = run();
        forged[field] = value;
        assert!(refusal(&repo(), &pr(), &forged).contains("isn't this repository's pull_request run"), "{field}");
    }
    assert!(refusal(&repo(), &pr(), &Value::Null).contains("isn't this repository's"), "no such run");
}

#[test]
fn a_finished_or_waiting_run_is_refused() {
    for status in ["completed", "waiting", "action_required", "requested"] {
        let mut done = run();
        done["status"] = json!(status);
        assert!(refusal(&repo(), &pr(), &done).contains("has finished"), "{status}");
    }
}

#[test]
fn the_claim_names_the_linked_repository() {
    let mut other = claim();
    other.repository = "someone/L7".into();
    assert!(check(&repo(), &pr(), &run(), &other).expect_err("refused").0.contains("linked to antvis/L7"));
}

#[test]
fn repositories_are_owner_and_name() {
    assert!(valid_repository("antvis/L7"));
    assert!(valid_repository("a-b_c.d/e.f"));
    for bad in ["antvis", "antvis/", "/L7", "a/b/c", "../x", "a/..", "a b/c", "a/b?x=1"] {
        assert!(!valid_repository(bad), "{bad}");
    }
}
