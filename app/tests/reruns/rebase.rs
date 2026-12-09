//! A branch rebased onto main: its builds from before the rebase aren't in the new commits' history. A suite CI skips
//! after the rebase carries main's baseline, never the old branch's versions (docspring's Jest build 619, 9 Dec 2026:
//! a skipped suite carried four stale changes from a pre-rebase build), and waits for a review while that build's
//! changes are unreviewed.

use super::*;

/// A red only a little less red: a change.
const NEAR_RED: [u8; 3] = [245, 0, 0];

#[laravel::test]
async fn a_skipped_build_after_a_rebase_carries_the_main_baseline_not_old_builds(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(rebased(app)).await
}

async fn rebased(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;

    // #2: before the rebase, the branch's invoice changed, waiting for review.
    let changed = run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", NEAR_RED)]).await;
    assert_eq!(changed["review_state"], "pending", "{changed}");

    // #3: rebased onto main, its history has main's commits and not f1. CI skips the suite. It doesn't follow #2 or
    // carry #2's version (it may be the old branch's), so nothing stale shows. But #2's change may still be in the code
    // (a CI that skips by an inputs hash), so it waits for a review, saying why, rather than passing.
    let skipped = skip_with(&app, &token, &pdf("r1", "w3"), json!({ "parent_commits": ["c1", "c0"] })).await;
    assert_eq!(build(3).await?.covered_by_build_id, None);
    assert!(!warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    assert!(warnings(&skipped).contains(&app::domain::reruns::left_out_warning(2, 1)), "{skipped}");
    assert_eq!((&skipped["conclusion"], &skipped["review_state"]), (&json!("changes"), &json!("pending")), "{skipped}");
    assert_eq!(skipped["stats"]["changed"], 0, "no stale change shows: {skipped}");
    // One approval passes it.
    assert_eq!(review(3, "approve").await?.review_state, "approved");

    // #4: the next push also changes visualci.yml (the Jest case). #3 is in its history and approved: nothing waits,
    // and #2's version isn't compared under the new file.
    let threshold = json!({ "parent_commits": ["r1", "c1", "c0"], "config": { "threshold": { "**": 0.2 } } });
    let config = skip_with(&app, &token, &pdf("r2", "w4"), threshold).await;
    assert!(!warnings(&config).iter().any(|w| w.contains("#2")), "{config}");
    let invoice = app::models::Snapshot::query()
        .filter(app::models::Snapshot::build_id.eq(build(4).await?.id) & app::models::Snapshot::name.eq("invoice.png"))
        .first()
        .await?;
    assert!(invoice.as_ref().is_none_or(|s| s.state == "unchanged"), "#2's invoice isn't carried: {invoice:?}");
    Ok(())
}

/// GitHub's `pull_request` checkout is a merge of the head into main's newest commit: the CLI sends the head as the
/// commit and the head's history first, then main's newer commits (#605). The head's earlier builds are in that history,
/// so a skipped suite still follows the branch's pending build.
#[laravel::test]
async fn a_skipped_build_of_a_merge_ref_checkout_still_follows_the_heads_pending_build(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(merge_ref(app)).await
}

async fn merge_ref(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;
    let changed = run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", NEAR_RED)]).await;
    assert_eq!(changed["review_state"], "pending", "{changed}");
    // The head's history (f1, c0), then main's commits newer than the merge-base (c1, c2).
    let merged = json!({ "parent_commits": ["f1", "c0", "c2", "c1"] });
    let skipped = skip_with(&app, &token, &pdf("f2", "w3"), merged).await;
    assert!(warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    assert_ne!(skipped["conclusion"], "unchanged", "{skipped}");
    Ok(())
}

/// A shallow checkout's history stops at the clone's edge (the CLI says so): a branch build past it may still be the
/// previous one, so it's the newest, as before, and a skipped suite follows the branch's pending build.
#[laravel::test]
async fn a_skipped_build_of_a_shallow_clone_still_follows_the_branchs_pending_build(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(shallow(app)).await
}

async fn shallow(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;
    run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", NEAR_RED)]).await;
    // `fetch-depth: 2` on a merge-ref checkout: only main's tip.
    let skipped = skip_with(&app, &token, &pdf("f2", "w3"), json!({ "parent_commits": ["c1"], "shallow": true })).await;
    assert!(warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    let id = build(3).await?.id;
    let recorded: Option<bool> =
        laravel::db::query!("SELECT history_shallow FROM builds WHERE id = {id}").scalar().await?;
    assert_eq!(recorded, Some(true));
    Ok(())
}
