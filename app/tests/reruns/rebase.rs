//! A branch rebased onto main: its builds from before the rebase aren't in the new commits' history. A suite CI skips
//! after the rebase carries main's baseline, never the old branch's versions (docspring's Jest build 619, 9 Dec 2026:
//! a skipped suite carried four stale changes from a pre-rebase build).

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

    // #3: rebased onto main, its history has main's commits and not f1. CI skips the suite: it neither follows #2 nor
    // carries #2's change, and passes on main's baseline.
    let rebased = json!({ "parent_commits": ["c1", "c0"] });
    let skipped = skip_with(&app, &token, &pdf("r1", "w3"), rebased.clone()).await;
    assert_eq!(build(3).await?.covered_by_build_id, None);
    assert!(!warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    assert_eq!(skipped["conclusion"], "unchanged", "{skipped}");

    // #4: the same after a rebase that also changed visualci.yml (the Jest case): #2's versions aren't compared under
    // the new file; only the file is a change.
    let threshold = json!({ "parent_commits": ["c1", "c0"], "config": { "threshold": { "**": 0.2 } } });
    let config = skip_with(&app, &token, &pdf("r2", "w4"), threshold).await;
    let notice = app::domain::reruns::UnreviewedCarry {
        number: 2,
        rows: Default::default(),
        unfinished: None,
        config_changed: true,
    };
    assert!(!warnings(&config).contains(&notice.warning()), "{config}");
    let invoice = app::models::Snapshot::query()
        .filter(app::models::Snapshot::build_id.eq(build(4).await?.id) & app::models::Snapshot::name.eq("invoice.png"))
        .first()
        .await?;
    assert!(invoice.as_ref().is_none_or(|s| s.state == "unchanged"), "#2's invoice isn't carried: {invoice:?}");
    Ok(())
}
