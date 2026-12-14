//! The public demo (visualci/demo): `demo:reset` rebuilds it through the real pipeline, the same every time, and
//! refuses a `visualci` organization that isn't the demo's.

use app::domain::demo;
use app::models::{Build, Organization, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Everything a visitor sees of the demo's builds, without ids or times.
async fn summary() -> laravel::Result<Value> {
    let org = Organization::query().filter(Organization::slug.eq(demo::ORG)).first().await?.expect("the demo org");
    let project = Project::query()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(demo::PROJECT))
        .first()
        .await?
        .expect("the demo project");
    let mut builds = Vec::new();
    for b in Build::query().filter(Build::project_id.eq(project.id)).get().await? {
        let snapshots: Vec<Value> = app::domain::snapshots::of_build(b.id)
            .await?
            .iter()
            .map(|s| json!([s.name, s.platform, s.kind, s.state]))
            .collect();
        builds.push(json!({
            "number": b.number, "branch": b.branch, "pr": b.pr_number, "state": b.state,
            "review_state": b.review_state, "conclusion": b.conclusion, "snapshots": snapshots,
        }));
    }
    builds.sort_by_key(|b| b["number"].as_i64());
    Ok(json!({ "public": project.public, "builds": builds }))
}

#[laravel::test]
async fn the_demo_is_rebuilt_the_same_every_time(app: Application) -> laravel::Result<()> {
    Box::pin(same_every_time(app)).await
}

async fn same_every_time(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    assert_eq!(Box::pin(demo::reset(&store, "1")).await?, 4);
    let first = summary().await?;
    assert_eq!(first["public"], true);
    let builds = first["builds"].as_array().unwrap();
    assert!(builds.iter().all(|b| b["state"] == "completed"), "{first:#}");
    // The pull request shows every kind of change, and the reviewed branch is approved.
    let pr = builds.iter().find(|b| b["pr"] == 42).expect("PR #42");
    let states: Vec<&str> = pr["snapshots"].as_array().unwrap().iter().filter_map(|s| s[3].as_str()).collect();
    for state in ["changed", "added", "removed"] {
        assert!(states.contains(&state), "PR #42 has a {state} snapshot: {states:?}");
    }
    let kinds: Vec<&str> = pr["snapshots"].as_array().unwrap().iter().filter_map(|s| s[2].as_str()).collect();
    for kind in ["image", "document", "text"] {
        assert!(kinds.contains(&kind), "PR #42 has a {kind}: {kinds:?}");
    }
    let reviewed = builds.iter().find(|b| b["pr"] == 41).expect("PR #41");
    assert_eq!(reviewed["review_state"], "approved", "{reviewed}");

    // The owner isn't a sign-up anyone is told about.
    let owner = demo::OWNER_EMAIL;
    let notified: Option<i64> =
        db::query!("SELECT COUNT(*) FROM users WHERE email = {owner} AND signup_notified_at IS NOT NULL")
            .scalar()
            .await?;
    assert_eq!(notified, Some(1));

    // Anything done to it since is undone, and a second run gives the same demo.
    let changed = Build::query().first().await?.unwrap();
    let id = changed.id;
    db::query!("UPDATE builds SET review_state = 'rejected' WHERE id = {id}").update().await?;
    app.command("demo:reset").await.assert_successful().assert_output_contains("visualci/demo has 4 builds");
    assert_eq!(summary().await?, first);
    Ok(())
}

#[laravel::test]
async fn the_demo_refuses_a_visualci_organization_that_is_not_its_own(_app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    fixtures::organization(demo::ORG).await?;
    let refused = Box::pin(demo::reset(&store, "1")).await;
    assert!(refused.is_err_and(|e| e.to_string().contains("isn't the demo's")));
    Ok(())
}

/// A removed screenshot isn't compared, so it has no pages of its own: its snapshot page shows its base's, as pages
/// this build removed, where it used to say it was still rendering.
#[laravel::test]
async fn a_removed_snapshot_shows_its_baseline(_app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    Box::pin(demo::reset(&store, "1")).await?;
    let pr = Build::query().filter(Build::pr_number.eq(42)).first().await?.expect("PR #42");
    let snapshots = app::domain::snapshots::of_build(pr.id).await?;
    let removed = snapshots.iter().find(|s| s.state == "removed" && s.kind == "image").expect("a removed screenshot");
    let detail = app::domain::detail::review_detail(removed, &store, app::domain::detail::DEFAULT_CONTEXT).await?;
    assert_eq!(detail.pages.len(), 1, "{}", removed.name);
    let page = &detail.pages[0];
    assert_eq!((page.op.as_str(), page.state.as_str()), ("removed", "changed"));
    assert_eq!((page.base_index, page.head_index), (Some(0), None));
    assert!(page.base_url.is_some() && page.head_url.is_none(), "the baseline's image, and no head");
    Ok(())
}
