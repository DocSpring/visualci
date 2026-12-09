//! A rejection's comment on a whole build is one build-level thread (sc-11779): it shows in list_comments and get_build,
//! blocks approving the branch's changes until it's resolved, and `review` with `resolve: true` resolves it and approves
//! in one call. Before, a rejection of a 20-change build made 20 threads, each to resolve.

use super::*;

/// A build of `branch` sending `files` (name, text), finalized: its number.
async fn text_build(app: &Application, test: &str, t: &str, branch: &str, files: &[(&str, &str)]) -> i64 {
    let (err, b) = call(
        app,
        test,
        t,
        "create_build",
        json!({ "commit": &visualci_core::sha256_hex(branch.as_bytes())[..12], "branch": branch }),
    )
    .await;
    assert!(!err, "{b}");
    let n = b["number"].as_i64().unwrap();
    let mut list = vec![];
    for (name, text) in files {
        stored(text).await.unwrap();
        let content = base64::engine::general_purpose::STANDARD.encode(text);
        list.push(json!({ "name": name, "content_base64": content, "filename": format!("{name}.txt") }));
    }
    let (err, up) = call(app, test, t, "upload_snapshots", json!({ "build": n, "files": list })).await;
    assert!(!err, "{up}");
    let (err, done) = call(app, test, t, "finalize_build", json!({ "build": n })).await;
    assert!(!err, "{done}");
    let pid: laravel::str::Uuid = done["id"].as_str().unwrap().parse().unwrap();
    let build = app::models::Build::query().filter(app::models::Build::pid.eq(pid)).first().await.unwrap().unwrap();
    app::jobs::process_build::ProcessBuild { build_id: build.id }.dispatch().await.unwrap();
    let build = app::models::Build::find_or_fail(build.id).await.unwrap();
    assert_eq!(build.state, "completed", "{done}");
    n
}

#[laravel::test]
async fn a_rejection_s_comment_is_one_build_thread_resolved_once(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_rejection_s_comment_is_one_build_thread_resolved_once";
    let f = fixture().await?;
    let t = &f.project_token;
    text_build(&app, TEST, t, "main", &[("greeting", "hello\n"), ("footer", "a\n")]).await;
    let feat = text_build(&app, TEST, t, "feat", &[("greeting", "hi\n"), ("footer", "b\n")]).await;

    // Rejecting the whole build with a comment: one thread, on the build.
    let reject = json!({ "build": feat, "action": "reject", "comment": "The footer lost its **links**." });
    let (err, r) = call(&app, TEST, t, "review", reject).await;
    assert!(!err, "{r}");
    let (_, listed) = call(&app, TEST, t, "list_comments", json!({ "build": feat })).await;
    let threads = listed["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1, "one thread, not one per change: {listed}");
    assert_eq!((threads[0]["scope"].clone(), threads[0]["snapshot"].clone()), (json!("build"), json!(null)));
    assert_eq!(threads[0]["started_in_build"], feat);
    let thread = threads[0]["id"].as_str().unwrap().to_string();
    let (_, b) = call(&app, TEST, t, "get_build", json!({ "build": feat })).await;
    assert_eq!(b["open_comment_threads"][0]["scope"], "build", "{b}");
    let (_, one) = call(&app, TEST, t, "list_comments", json!({ "build": feat, "snapshot": "footer" })).await;
    assert_eq!(one["threads"], json!([]), "a snapshot's own threads only: {one}");

    // Approving any change on the branch is refused, naming the thread and the call that resolves it.
    let (err, refused) =
        call(&app, TEST, t, "review", json!({ "build": feat, "action": "approve", "snapshots": ["greeting"] })).await;
    let text = refused.to_string();
    assert!(err && text.contains("feat has an open review note") && text.contains(&thread), "{refused}");
    assert!(text.contains("resolve: true"), "{refused}");

    // A snapshot's own open thread still refuses `resolve: true`, and the build's note stays open with it.
    let (_, s) =
        call(&app, TEST, t, "post_comment", json!({ "build": feat, "snapshot": "footer", "body": "Why?" })).await;
    let snapshot_thread = s["thread"].as_str().unwrap().to_string();
    let (err, refused) =
        call(&app, TEST, t, "review", json!({ "build": feat, "action": "approve", "resolve": true })).await;
    assert!(err && refused.to_string().contains("footer has an open comment thread"), "{refused}");
    let (_, listed) = call(&app, TEST, t, "list_comments", json!({ "build": feat })).await;
    assert_eq!(listed["threads"].as_array().map(Vec::len), Some(2), "the note is still open: {listed}");
    call(&app, TEST, t, "resolve_comment", json!({ "thread": snapshot_thread })).await;

    // `resolve: true` answers the note and approves, in one call.
    let (err, r) = call(&app, TEST, t, "review", json!({ "build": feat, "action": "approve", "resolve": true })).await;
    assert!(!err, "{r}");
    assert_eq!(r["review_state"], "approved", "{r}");
    let (_, listed) = call(&app, TEST, t, "list_comments", json!({ "build": feat, "include_resolved": true })).await;
    assert!(listed["threads"].as_array().unwrap().iter().all(|t| t["resolved"] == true), "{listed}");
    let (err, wrong) =
        call(&app, TEST, t, "review", json!({ "build": feat, "action": "reject", "resolve": true })).await;
    assert!(err, "{wrong}");
    Ok(())
}

/// A merge queue's build is on its own branch (gh-readonly-queue/…): a review note open on the pull request's branch
/// doesn't block it, so the queue never looks stuck on a thread.
#[laravel::test]
async fn a_review_note_on_a_pull_request_s_branch_does_not_block_its_merge_queue_build(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "a_review_note_on_a_pull_request_s_branch_does_not_block_its_merge_queue_build";
    let f = fixture().await?;
    let t = &f.project_token;
    text_build(&app, TEST, t, "main", &[("greeting", "hello\n")]).await;
    let feat = text_build(&app, TEST, t, "feat", &[("greeting", "hi\n")]).await;
    let (err, r) =
        call(&app, TEST, t, "review", json!({ "build": feat, "action": "reject", "comment": "Not yet." })).await;
    assert!(!err, "{r}");
    let queue = format!("gh-readonly-queue/main/pr-7-{}", "a".repeat(40));
    let queued = text_build(&app, TEST, t, &queue, &[("greeting", "hey\n")]).await;
    let (err, r) = call(&app, TEST, t, "review", json!({ "build": queued, "action": "approve" })).await;
    assert!(!err, "the queue's build isn't held by feat's note: {r}");
    Ok(())
}
