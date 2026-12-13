//! `get_build`'s and `contact_sheet`'s `review` filter (sc-12764): `pending` lists the changes nobody has reviewed,
//! `approved` and `rejected` those with that review, and a typo is refused naming the three.

use super::*;

#[laravel::test]
async fn a_build_lists_only_the_changes_with_the_review_asked_for(app: Application) -> laravel::Result<()> {
    Box::pin(filter(app)).await
}

/// The snapshots' names, sorted. contact_sheet's links come as JSON text rather than structured content.
fn names(listed: &Value) -> Vec<String> {
    let parsed = listed.as_str().and_then(|t| serde_json::from_str::<Value>(t).ok());
    let listed = parsed.as_ref().unwrap_or(listed);
    let mut names: Vec<String> = listed["snapshots"]
        .as_array()
        .map_or(vec![], |s| s.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect());
    names.sort();
    names
}

async fn filter(app: Application) -> laravel::Result<()> {
    use crate::mcp_uploads::call;
    fixtures::blob_store().await?;
    let (_, project, token) = project_with_token().await?;
    let id = project.id;
    db::query!("UPDATE projects SET tokens_can_approve = true WHERE id = {id}").update().await?;
    let none = json!({});
    run(&app, &token, "c1", &none, &[("one", png(&[])), ("two", png(&[])), ("three", png(&[]))]).await;
    // Build 2 changes all three: one approved, one rejected, one left for review.
    let big: Vec<(u32, u32)> = (0..10).flat_map(|i| (0..10).map(move |j| (i, j))).collect();
    let shots = [("one", png(&big)), ("two", png(&big)), ("three", png(&big))];
    run(&app, &token, "c2", &none, &shots).await;
    let (err, r) = call(&app, &token, "review", json!({ "build": 2, "action": "approve", "snapshots": ["one"] })).await;
    assert!(!err, "{r}");
    let reject = json!({ "build": 2, "action": "reject", "snapshots": ["two"], "comment": "not this" });
    let (err, r) = call(&app, &token, "review", reject).await;
    assert!(!err, "{r}");

    for (review, want) in [("pending", vec!["three"]), ("approved", vec!["one"]), ("rejected", vec!["two"])] {
        let (err, listed) = call(&app, &token, "get_build", json!({ "build": 2, "review": review })).await;
        assert!(!err, "{listed}");
        assert_eq!(names(&listed), want, "get_build {review}: {listed}");
        let args = json!({ "build": 2, "review": review, "images": "links" });
        let (err, sheet) = call(&app, &token, "contact_sheet", args).await;
        assert!(!err, "{sheet}");
        assert_eq!(names(&sheet), want, "contact_sheet {review}: {sheet}");
    }
    let (err, refused) = call(&app, &token, "get_build", json!({ "build": 2, "review": "waiting" })).await;
    assert!(err && refused.as_str().is_some_and(|r| r.contains("pending")), "a typo names the values: {refused}");
    Ok(())
}
