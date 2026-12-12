//! A public gitlab.com project with an OSI-approved licence is open source (sc-12722), as a GitHub repository is: the
//! licence GitLab names, or its file's text when GitLab can't name it. A self-managed GitLab's projects never are
//! (sc-8738), and the hourly GitLab sync checks a project again when its visibility changes.

use app::forge::gitlab_sync::sync;
use app::forge::open_source::{due_now, refresh_project};
use app::forge::open_source_refresh::RefreshOpenSource;
use app::testing::fixtures;
use base64::Engine;
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;

fn gitlab() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token").create()
}

const PROJECT: &str = "gitlab.com/api/v4/projects/9?license=true";

/// acme/web, linked through the bot on gitlab.com (`url`, or another GitLab's), and drawing from the open source pool
/// when `counts`. Returns its ID.
async fn linked(url: &str, installation: &str, counts: bool) -> laravel::Result<i64> {
    let org = fixtures::organization("acme").await?.id;
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, public, repository_public, open_source, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'gitlab', {url}, '9', {installation}, {counts}, {counts}, \
           {counts}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    Ok(project)
}

/// The project's public, repository_public and open_source columns, and its note.
async fn state(id: i64) -> laravel::Result<(bool, bool, bool, Option<String>)> {
    let r = db::query!("SELECT public, repository_public, open_source, open_source_note FROM projects WHERE id = {id}")
        .select_one()
        .await?
        .expect("the project");
    Ok((
        r.try_get("public")?,
        r.try_get("repository_public")?,
        r.try_get("open_source")?,
        r.try_get("open_source_note")?,
    ))
}

fn project(visibility: &str, licence: serde_json::Value) -> serde_json::Value {
    json!({
        "id": 9,
        "path": "web",
        "visibility": visibility,
        "default_branch": "main",
        "web_url": "https://gitlab.com/acme/web",
        "license": licence,
        "license_url": if licence.is_null() { serde_json::Value::Null } else {
            json!("https://gitlab.com/acme/web/-/blob/main/LICENSE")
        },
    })
}

#[laravel::test(app = gitlab)]
async fn a_public_gitlab_project_with_an_osi_licence_is_open_source(_app: Application) -> laravel::Result<()> {
    let id = linked("https://gitlab.com/acme/web", "bot", false).await?;
    let _gitlab = client::fake()
        .with(PROJECT, project("public", json!({ "key": "mit", "name": "MIT License" })))
        .prevent_stray_requests();
    assert!(refresh_project(None, id).await?, "it was made public");
    assert_eq!(state(id).await?, (true, true, true, Some("Public, MIT.".to_string())));
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn a_licence_gitlab_cant_name_is_read_from_its_file(_app: Application) -> laravel::Result<()> {
    let id = linked("https://gitlab.com/acme/web", "bot", false).await?;
    let mit = spdx::license_id("MIT").expect("MIT").text();
    let file = json!({
        "file_path": "LICENSE",
        "size": mit.len(),
        "content": base64::engine::general_purpose::STANDARD.encode(mit),
    });
    let _gitlab = client::fake()
        .with(PROJECT, project("public", json!({ "key": "other", "name": "Other" })))
        .with("gitlab.com/api/v4/projects/9/repository/files/LICENSE?ref=main", file)
        .prevent_stray_requests();
    refresh_project(None, id).await?;
    assert_eq!(state(id).await?, (true, true, true, Some("Public, MIT, read from LICENSE.".to_string())));
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn a_private_internal_or_non_osi_gitlab_project_is_not_open_source(_app: Application) -> laravel::Result<()> {
    let id = linked("https://gitlab.com/acme/web", "bot", true).await?;
    let cases = [
        ("public", json!({ "key": "cc-by-4.0" }), (true, true, false), "Its licence (CC-BY-4.0) isn't OSI-approved."),
        ("internal", json!({ "key": "mit" }), (false, false, false), "Its repository is private."),
        ("private", json!({ "key": "mit" }), (false, false, false), "Its repository is private."),
    ];
    for (visibility, licence, (public, repository_public, open_source), note) in cases {
        let _gitlab = client::fake().with(PROJECT, project(visibility, licence)).prevent_stray_requests();
        refresh_project(None, id).await?;
        assert_eq!(state(id).await?, (public, repository_public, open_source, Some(note.to_string())), "{visibility}");
    }
    // It was drawing from the pool, and the first check took it out: the billing page says why
    let problem: Option<String> = db::query!("SELECT billing_problem FROM organizations").scalar().await?;
    assert!(problem.is_some_and(|p| p.contains("isn't OSI-approved")), "the billing page's notice");
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn a_self_managed_gitlabs_project_is_never_checked(_app: Application) -> laravel::Result<()> {
    let ours = linked("https://gitlab.example.com/acme/web", "token", false).await?;
    // Every request is refused: none may be made
    let _gitlab = client::fake().prevent_stray_requests();
    assert!(!refresh_project(None, ours).await?);
    assert_eq!(state(ours).await?, (false, false, false, None));
    assert!(!due_now().await?.contains(&ours), "the daily check leaves it out");
    db::query!("UPDATE projects SET repository_url = 'https://gitlab.com/acme/web', forge_installation = 'bot'")
        .update()
        .await?;
    assert!(due_now().await?.contains(&ours), "a gitlab.com project is checked daily");
    Ok(())
}

/// The hourly sync sees the project made public: whether it's open source is checked at once, in a queued job.
#[laravel::test(app = gitlab)]
async fn the_gitlab_sync_checks_a_project_again_when_its_visibility_changes(_app: Application) -> laravel::Result<()> {
    let id = linked("https://gitlab.com/acme/web", "bot", false).await?;
    let jobs = laravel::queue::fake();
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001, "username": "visualci" }))
        .with("gitlab.com/api/v4/projects/9/members/all*", json!([{ "id": 1001, "access_level": 30 }]))
        .with("gitlab.com/api/v4/projects/9/merge_requests*", json!([]))
        .with("gitlab.com/api/v4/projects/9", json!({ "id": 9, "visibility": "public", "default_branch": "main" }))
        .prevent_stray_requests();
    sync("https://gitlab.com", "bot-token").await?;
    jobs.assert_pushed_where::<RefreshOpenSource>(|j| j.job().project_id == id);
    // Nothing changed in the next run: nothing more to check
    sync("https://gitlab.com", "bot-token").await?;
    jobs.assert_pushed_times::<RefreshOpenSource>(1);
    Ok(())
}
