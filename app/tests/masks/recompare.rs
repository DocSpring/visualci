//! `recompare_build` (sc-12763): a project's reviewers compare one finished build again against today's tolerance,
//! from its stored diffs. A snapshot already reviewed keeps its review, a project token needs the right to approve,
//! and a build no longer waiting for a review is left as it is.

use super::*;

#[laravel::test]
async fn a_reviewer_compares_a_build_again_and_reviews_already_given_stay(app: Application) -> laravel::Result<()> {
    Box::pin(recompare(app)).await
}

/// The rows a comparison left before the 4 px default: the named snapshot's page a change.
async fn as_compared_before(name: &str) -> laravel::Result<()> {
    let id = snapshot(2, name).await?.id;
    db::query!("UPDATE snapshot_pages SET state = 'changed' WHERE snapshot_id = {id}").update().await?;
    db::query!("UPDATE snapshots SET state = 'changed' WHERE id = {id}").update().await?;
    Ok(())
}

async fn recompare(app: Application) -> laravel::Result<()> {
    use crate::mcp_uploads::call;
    fixtures::blob_store().await?;
    let (_, project, token) = project_with_token().await?;
    let none = json!({});
    run(&app, &token, "c1", &none, &[("speck", png(&[])), ("dot", png(&[])), ("five", png(&[]))]).await;
    // Build 2: two specks the 4 px default allows, and a real change. The dot was approved before the default.
    let five: Vec<(u32, u32)> = (0..5).map(|i| (i, i)).collect();
    let shots = [("speck", png(&[(9, 9)])), ("dot", png(&[(9, 9)])), ("five", png(&five))];
    run(&app, &token, "c2", &none, &shots).await;
    as_compared_before("speck").await?;
    as_compared_before("dot").await?;
    let dot = snapshot(2, "dot").await?.id;
    db::query!("UPDATE snapshots SET review = 'approved' WHERE id = {dot}").update().await?;

    // A project token uploads: settling a change clears it without an approval, so it needs the right to approve.
    let (err, refused) = call(&app, &token, "recompare_build", json!({ "build": 2 })).await;
    assert!(err && refused.as_str().is_some_and(|r| r.contains("can't approve")), "{refused}");
    let id = project.id;
    db::query!("UPDATE projects SET tokens_can_approve = true WHERE id = {id}").update().await?;

    let (err, dry) = call(&app, &token, "recompare_build", json!({ "build": 2, "dry_run": true })).await;
    assert!(!err, "{dry}");
    assert_eq!((dry["pages_within_tolerance"].as_u64(), dry["now_unchanged"].clone()), (Some(1), json!(["speck"])));
    assert!(dry["after"].is_null(), "{dry}");
    assert_eq!(snapshot(2, "speck").await?.state, "changed", "a dry run changes nothing");

    let (err, done) = call(&app, &token, "recompare_build", json!({ "build": 2 })).await;
    assert!(!err, "{done}");
    assert_eq!(done["before"]["changed"], 3, "{done}");
    assert_eq!((done["after"]["changed"].as_i64(), done["after"]["unchanged"].as_i64()), (Some(2), Some(1)), "{done}");
    assert_eq!(done["summary"], "1 page(s) are now within tolerance, and 1 snapshot(s) unchanged.");
    assert_eq!(done["review_state"], "pending", "the real change still waits: {done}");
    let dot = snapshot(2, "dot").await?;
    assert_eq!((dot.state.as_str(), dot.review.as_deref()), ("changed", Some("approved")), "its review stays");

    // Nothing left to settle: said so.
    let (_, again) = call(&app, &token, "recompare_build", json!({ "build": 2 })).await;
    assert_eq!(again["summary"], "Nothing changed: every change is still over the tolerance.", "{again}");
    // A build not waiting for a review is left as it is.
    let (err, first) = call(&app, &token, "recompare_build", json!({ "build": 1 })).await;
    assert!(err && first.as_str().is_some_and(|f| f.contains("can be compared again")), "{first}");
    Ok(())
}
