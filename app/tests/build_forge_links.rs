//! The build page's read carries its forge links (the pull request and commit pages), so the header draws them with
//! the build rather than after the project's own read.

use app::models::{Build, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_build_read_links_its_pull_request_and_commit_on_the_forge(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let email = format!("ada-{}@example.com", laravel::str::uuid7().simple());
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await?;
    fixtures::member(&org, &ada, "admin").await?;
    let project = fixtures::project(&org, "web").await?;
    let build = create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project.id,
        number: 1,
        commit_sha: "abc123",
        branch: "feature",
        state: "completed",
    })
    .await?;
    let build_id = build.id;
    db::query!("UPDATE builds SET pr_number = 7 WHERE id = {build_id}").update().await?;
    let page = "/api/ui/orgs/acme/projects/web/builds/1";

    // No repository: no links
    let read = app.get(page).acting_as(&ada).await;
    read.assert_ok().assert_json_path("build.forge", serde_json::Value::Null);

    let project_id = project.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web' WHERE id = {project_id}"
    )
    .update()
    .await?;
    let read = app.get(page).acting_as(&ada).await;
    read.assert_ok()
        .assert_json_path("build.forge.label", "GitHub")
        .assert_json_path("build.forge.pr_url", "https://github.com/acme/web/pull/7")
        .assert_json_path("build.forge.commit_url", "https://github.com/acme/web/commit/abc123");

    db::query!(
        "UPDATE projects SET forge = 'gitlab', repository_url = 'https://gitlab.com/acme/web/' WHERE id = {project_id}"
    )
    .update()
    .await?;
    app.get(page)
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("build.forge.pr_url", "https://gitlab.com/acme/web/-/merge_requests/7")
        .assert_json_path("build.forge.commit_url", "https://gitlab.com/acme/web/-/commit/abc123");
    Ok(())
}
