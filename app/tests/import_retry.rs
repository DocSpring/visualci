//! Retry on a pick that stopped on an error (the repository picker's "Stopped after 1 of 3"): it carries on from the
//! repository it stopped on, and a second failure replaces the first error. Only a stopped pick of the person's own
//! organization can be retried, and only by its admins.

use crate::installations::{ada, ui};
use app::forge::installations::ImportRepositories;
use app::models::{Organization, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

/// A pick of three repositories that made the first into a project and stopped on the second.
async fn stopped(org_id: i64, user_id: i64) -> laravel::Result<i64> {
    let requested = json!([
        { "installation_id": "7", "repository_id": "41", "full_name": "acme/web" },
        { "installation_id": "7", "repository_id": "42", "full_name": "acme/site" },
        { "installation_id": "7", "repository_id": "43", "full_name": "acme/docs" },
    ])
    .to_string();
    let linked = json!([{ "project": "web", "repository": "acme/web" }]).to_string();
    let id = db::query!(
        "INSERT INTO repository_imports (organization_id, user_id, requested, linked, finished_at, error) \
         VALUES ({org_id}, {user_id}, {requested}::jsonb, {linked}::jsonb, now(), \
           'acme/site: GitHub answered 502 Bad Gateway') RETURNING id"
    )
    .scalar::<i64>()
    .await?;
    Ok(id.expect("an import"))
}

#[laravel::test]
async fn a_stopped_pick_carries_on_and_a_second_failure_replaces_the_error(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    let id = stopped(org.id, ada.id).await?;
    let jobs = laravel::queue::fake();
    let path = format!("/api/ui/orgs/{}/repository-imports/{id}", org.slug);

    let retried = ui(&app, &ada, "POST", &format!("{path}/retry"), Some(json!({}))).await;
    retried.assert_ok().assert_json_path("finished", false).assert_json_path("error", serde_json::Value::Null);
    retried.assert_json_path("total", 3);
    assert_eq!(retried.json()["linked"].as_array().map(Vec::len), Some(1), "the project made before stays");
    jobs.assert_pushed_times::<ImportRepositories>(1);
    let left: Option<i64> = db::query!(
        "SELECT jsonb_array_length(requested) - jsonb_array_length(linked) - jsonb_array_length(skipped) \
         FROM repository_imports WHERE id = {id}"
    )
    .scalar()
    .await?;
    assert_eq!(left, Some(2), "the job starts again at acme/site, the one it stopped on");

    // Running again: nothing to retry
    ui(&app, &ada, "POST", &format!("{path}/retry"), Some(json!({}))).await.assert_status(404);
    jobs.assert_pushed_times::<ImportRepositories>(1);

    // It stops again: one error, the new one
    db::query!(
        "UPDATE repository_imports SET finished_at = now(), error = 'acme/site: GitHub answered 503' WHERE id = {id}"
    )
    .update()
    .await?;
    let again = ui(&app, &ada, "GET", &path, None).await;
    again.assert_ok().assert_json_path("error", "acme/site: GitHub answered 503");
    Ok(())
}

#[laravel::test]
async fn only_a_stopped_pick_of_your_own_organization_is_retried(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    let _jobs = laravel::queue::fake();
    let done = stopped(org.id, ada.id).await?;
    db::query!("UPDATE repository_imports SET error = NULL WHERE id = {done}").update().await?;
    let path = |id: i64| format!("/api/ui/orgs/{}/repository-imports/{id}/retry", org.slug);
    ui(&app, &ada, "POST", &path(done), Some(json!({}))).await.assert_status(404);

    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let bobs = Organization::create_personal(&bob).await?;
    let theirs = stopped(bobs.id, bob.id).await?;
    ui(&app, &ada, "POST", &path(theirs), Some(json!({}))).await.assert_status(404);
    let mine = stopped(org.id, ada.id).await?;
    let refused = ui(&app, &bob, "POST", &path(mine), Some(json!({}))).await;
    assert!(refused.status().is_client_error(), "a stranger retried it: {}", refused.status());
    Ok(())
}
