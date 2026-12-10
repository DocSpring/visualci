//! A rejected build says how to clear it (sc-10003, `domain::rejections`): the build page, the check and the MCP
//! answers name the way out, a reviewer can reject a change as flaky, and a build that skips the suite still fails on
//! the rejection until a fresh capture clears it.

use app::models::{Organization, Project};
use app::testing::fixtures;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::mcp_uploads::call;
use crate::reruns::{BLUE, RED, Run, build, fetch, project_token, review, run, skip, subset};

/// Build #number's check: its conclusion, title and summary.
async fn check(number: i64) -> laravel::Result<(Option<String>, String, String)> {
    let build = build(number).await?;
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let check = app::forge::checks::check_for(&build, &project, &org).await?;
    Ok((check.conclusion, check.title, check.summary))
}

async fn get_build(app: &Application, token: &str, number: i64) -> Value {
    let (err, answer) = call(app, token, "get_build", json!({ "build": number })).await;
    assert!(!err, "{answer}");
    answer
}

/// Rejected as flaky over MCP: the answer, get_build, the build page and the check say to re-capture, and the snapshot
/// is flaky. A skipped build after it follows the rejection and still fails, saying where it came from (never "Review
/// build #2" for a build that's been reviewed). A capture on a newer commit clears it.
#[laravel::test]
async fn a_change_rejected_as_flaky_says_to_re_capture_until_a_fresh_capture_clears_it(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    run(&app, &token, &Run { name: "pdf", commit: "c1", branch: "main", nonce: "w1" }, &[("invoice.png", RED)]).await;
    run(&app, &token, &on("f1", "w2"), &[("invoice.png", BLUE)]).await;

    let (err, refused) =
        call(&app, &token, "review", json!({ "build": 2, "action": "reject", "reason": "ugly" })).await;
    assert!(err && refused.to_string().contains("the only one is \\\"flaky\\\""), "{refused}");
    let (err, answer) =
        call(&app, &token, "review", json!({ "build": 2, "action": "reject", "reason": "flaky" })).await;
    assert!(!err, "{answer}");
    let full = answer["rejected"]["full"].as_str().unwrap_or_default();
    assert!(
        full.starts_with("The changes were rejected as flaky. To clear them, re-run the pdf suite's capture"),
        "{answer}"
    );
    let got = get_build(&app, &token, 2).await;
    assert_eq!(got["rejected"]["short"], "Rejected as flaky: re-run the capture on the newest commit", "{got}");
    assert_eq!(got["snapshots"][0]["flaky"], true, "a reviewer's flaky rejection is a flaky hint: {got}");
    let (conclusion, title, summary) = check(2).await?;
    assert_eq!((conclusion.as_deref(), title.as_str()), (Some("failure"), "1 change rejected as flaky: re-capture"));
    assert!(summary.contains(full), "{summary}");

    // #3 skips the suite: it follows #2's rejection and fails
    let skipped = skip(&app, &token, &on("f2", "w3")).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("rejected"), &json!(false)), "{skipped}");
    let got = get_build(&app, &token, 3).await;
    assert_eq!(got["rejected"]["short"], "Rejected as flaky in build #2: re-run the capture on the newest commit");
    assert_eq!(got["rejected"]["from_build"], 2, "{got}");
    let (conclusion, title, summary) = check(3).await?;
    assert_eq!(conclusion.as_deref(), Some("failure"), "{title}");
    assert!(summary.contains("build #2, this branch's last build of the suite, was rejected"), "{summary}");
    assert!(!summary.contains("Review build #2 (or send"), "{summary}");

    // #4 captures again on a newer commit, back to the baseline: it passes, with nothing to clear
    let fresh = run(&app, &token, &on("f3", "w4"), &[("invoice.png", RED)]).await;
    assert_eq!(fetch(&app, &token, &fresh["id"]).await["passed"], true, "{fresh}");
    assert!(get_build(&app, &token, 4).await["rejected"].is_null());
    Ok(())
}

/// A plain rejection says to push a fix or re-capture, and a partial build that carries it names the build it came
/// from. An approval has no hint.
#[laravel::test]
async fn a_rejection_a_partial_build_carries_names_its_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let on = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    run(
        &app,
        &token,
        &Run { name: "pdf", commit: "c1", branch: "main", nonce: "w1" },
        &[(invoice, RED), (receipt, RED)],
    )
    .await;
    run(&app, &token, &on("f1", "w2"), &[(invoice, BLUE), (receipt, RED)]).await;
    review(2, "reject").await?;
    let got = get_build(&app, &token, 2).await;
    assert_eq!(got["rejected"]["short"], "Rejected: push a fix, or re-run the capture if it was flaky", "{got}");
    assert_eq!(got["rejected"]["flaky"], false);
    assert!(got["snapshots"][0]["flaky"].is_null(), "a plain rejection isn't a flaky hint: {got}");
    let (_, title, summary) = check(2).await?;
    assert_eq!(title, "1 change rejected");
    assert!(summary.contains("Push a fix, or if the change was flaky, re-run the pdf suite's capture"), "{summary}");

    // #3 sends the receipts group only, and carries the invoice's rejection
    let partial = subset(&app, &token, &on("f2", "w3"), &[(receipt, RED)]).await;
    assert_eq!(partial["review_state"], "rejected", "{partial}");
    let got = get_build(&app, &token, 3).await;
    assert_eq!(got["rejected"]["short"], "Rejected in build #2: push a fix, or re-run the capture if it was flaky");
    let (_, _, summary) = check(3).await?;
    assert!(
        summary.contains("Build #2 rejected these changes, and this build didn't send the pdf suite's"),
        "{summary}"
    );

    // Approved, a build has nothing to clear
    run(&app, &token, &on("f4", "w4"), &[(invoice, BLUE), (receipt, BLUE)]).await;
    review(4, "approve").await?;
    assert!(get_build(&app, &token, 4).await["rejected"].is_null());
    Ok(())
}
