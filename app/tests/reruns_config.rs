//! A pull request that changes only visualci.yml (sc-10932): CI skips the suite's jobs, so its build is finished empty
//! on purpose with the new file. It doesn't show the branch's earlier build's result, the old file's: it's compared,
//! carrying that build's unreviewed versions under its own settings, with its own visualci.yml item to review.

use super::*;
use app::models::Snapshot;

/// A red only a little less red: a change at threshold 0, none at 0.2.
const NEAR_RED: [u8; 3] = [245, 0, 0];

/// The build's snapshot rows by name: state.
async fn states(number: i64) -> laravel::Result<Vec<(String, String)>> {
    let id = build(number).await?.id;
    let mut rows: Vec<(String, String)> = Snapshot::query()
        .filter(Snapshot::build_id.eq(id))
        .get()
        .await?
        .into_iter()
        .map(|s| (s.name, s.state))
        .collect();
    rows.sort();
    Ok(rows)
}

#[laravel::test]
async fn a_skipped_build_with_a_new_visualci_yml_shows_what_the_file_changes(app: Application) -> laravel::Result<()> {
    Box::pin(config_only(app)).await
}

async fn config_only(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;

    // #2: the branch's invoice is a little less red, a change waiting for review.
    let changed = run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", NEAR_RED)]).await;
    assert_eq!(changed["review_state"], "pending", "{changed}");

    // #3: the next push changes only visualci.yml, a threshold that tolerates #2's change, and CI skips the suite. It
    // doesn't follow #2: #2's invoice is compared under the new threshold (unchanged now), and the file is the change
    // to review.
    let threshold = json!({ "config": { "threshold": { "**": 0.2 } } });
    let skipped = skip_with(&app, &token, &pdf("f2", "w3"), threshold.clone()).await;
    assert_eq!(build(3).await?.covered_by_build_id, None);
    assert!(!warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    assert_eq!(
        states(3).await?,
        [("invoice.png".to_string(), "unchanged".to_string()), ("visualci.yml".to_string(), "changed".to_string())]
    );
    assert_eq!((&skipped["conclusion"], &skipped["review_state"]), (&json!("changes"), &json!("pending")), "{skipped}");

    // #4: another skip with the same file follows #3 as before: nothing new to compare.
    let again = skip_with(&app, &token, &pdf("f3", "w4"), threshold).await;
    assert!(warnings(&again).contains(&behind_warning(3)), "{again}");
    assert_eq!(build(4).await?.covered_by_build_id, Some(build(3).await?.id));

    // Another branch: #5 changes the invoice the same way, then #6 skips with a file that masks the whole invoice:
    // hidden, so it's unchanged, and the file is the change.
    let other = |commit, nonce| Run { name: "pdf", commit, branch: "other", nonce };
    run(&app, &token, &other("o1", "w5"), &[("invoice.png", NEAR_RED)]).await;
    let mask = json!({ "config": { "ignore": [{ "snapshots": "invoice.png", "rects": [
        { "x": 0, "y": 0, "width": 16, "height": 16 }
    ] }] } });
    skip_with(&app, &token, &other("o2", "w6"), mask).await;
    assert_eq!(build(6).await?.covered_by_build_id, None);
    let six = states(6).await?;
    assert!(six.contains(&("visualci.yml".to_string(), "changed".to_string())), "{six:?}");
    assert!(six.iter().any(|(name, state)| name == "invoice.png" && state != "changed"), "{six:?}");
    Ok(())
}
