//! The hourly sync rechecks everyone with a GitHub identity: a membership GitHub no longer grants (here, its
//! organization's repository was unlinked) goes, one made by an invitation stays.

use crate::github_key::app_key;
use app::config::GithubApp;
use app::forge::sync::{Synced, sync_github};
use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn access_github_no_longer_grants_goes_within_the_hour(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let mut orgs = Vec::new();
    for (slug, source) in [("acme", "github"), ("invited", "invite")] {
        let org = organization(slug).await?;
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
             VALUES ({org}, {ada_id}, 'member', {source}, now(), now())"
        )
        .insert()
        .await?;
        orgs.push(org);
    }
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: None, webhook_secret: None };
    assert_eq!(
        sync_github(&app).await?,
        Synced { people: 1, changed: 1, renamed: 0, unlinked: 0, open_source: 0, branches_closed: 0, deferred: false }
    );
    let left: Vec<i64> = db::query!("SELECT organization_id FROM memberships WHERE user_id = {ada_id}")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("organization_id"))
        .collect::<Result<_, _>>()?;
    assert_eq!(left, vec![orgs[1]], "the invited membership stays");
    Ok(())
}

/// Someone who linked a repository and is now only a writer on it: the link goes, so checks and comments stop.
#[laravel::test]
async fn a_link_whose_linker_lost_maintain_is_removed(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = organization("acme").await?;
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, linked_by, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'github', 'https://github.com/acme/web', '42', '7', \
           {ada_id}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42", json!({ "full_name": "acme/web" }))
        .with("api.github.com/repositories/42/collaborators*", json!([{ "id": 1001, "role_name": "write" }]));
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let synced = sync_github(&app).await?;
    assert_eq!(synced.unlinked, 1);
    let installation: Option<String> = db::query!("SELECT forge_installation FROM projects WHERE id = {project}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(installation, None);
    let lost: Option<String> =
        db::query!("SELECT link_lost FROM projects WHERE id = {project}").scalar::<Option<String>>().await?.flatten();
    assert_eq!(
        lost.as_deref(),
        Some("Ada doesn't maintain acme/web any more. Someone who does can relink it in Settings.")
    );
    // Her write access still makes her a member
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {ada_id}")
            .scalar()
            .await?;
    assert_eq!(role.as_deref(), Some("member"));
    Ok(())
}

/// GitHub says a public project's repository went private: the project is made private at once, with a notice on it
/// and an email to its admins.
#[laravel::test]
async fn a_repository_gone_private_makes_its_project_private(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {ada_id}, 'admin', 'created', now(), now())"
    )
    .insert()
    .await?;
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, public, repository_public, open_source, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'github', 'https://github.com/acme/web', '42', '7', \
           true, true, true, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    app::forge::events::RepositoryVisibilityChanged { project_id: project, private: true }.dispatch().await?;
    let row = db::query!("SELECT public, open_source, notice FROM projects WHERE id = {project}")
        .select_one()
        .await?
        .unwrap();
    assert!(!row.try_get::<bool>("public")? && !row.try_get::<bool>("open_source")?);
    assert!(row.try_get::<Option<String>>("notice")?.unwrap_or_default().contains("private now"));
    let emails: Option<i64> =
        db::query!("SELECT count(*) FROM emails WHERE kind = 'made_private' AND recipient = 'ada@example.com'")
            .scalar()
            .await?;
    assert_eq!(emails, Some(1));
    Ok(())
}

/// An organization named `slug`.
async fn organization(slug: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap())
}

/// A CI build waiting for review on the branches "gone" and "still-here", naming `info` as its environment.
async fn waiting_on_two_branches(project: i64, info: serde_json::Value) -> laravel::Result<()> {
    for (number, branch) in [(1, "gone"), (2, "still-here")] {
        db::query!(
            "INSERT INTO builds (pid, project_id, number, commit_sha, branch, mode, review_state, environment_info, \
               created_at, updated_at) \
             VALUES (gen_random_uuid(), {project}, {number}, 'abc', {branch}, 'ci', 'pending', {info}, now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// A branch deleted without a pull request (GitHub doesn't send that event): its builds waiting for review are closed
/// through BranchClosed, and it isn't asked about again for a day.
#[laravel::test]
async fn a_deleted_branchs_waiting_builds_are_closed(_app: Application) -> laravel::Result<()> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'github', 'https://github.com/acme/web', '42', '7', \
           now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    waiting_on_two_branches(project, json!({})).await?;
    let events = laravel::event::fake();
    let github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/branches/still-here", json!({ "name": "still-here" }))
        .with(
            "api.github.com/repositories/42/branches/*",
            laravel::http::client::response().status(404).json(json!({})),
        )
        .with("api.github.com/repositories/42", json!({ "id": 42, "full_name": "acme/web" }))
        .prevent_stray_requests();
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    // Out of time before the first branch: nothing is asked, and both wait for the next run
    let now = std::time::Instant::now();
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500, now).await?, 0);
    events.assert_dispatched_times::<app::forge::events::BranchClosed>(0);
    let later = now + std::time::Duration::from_secs(60);
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500, later).await?, 1);
    // The repository is asked about once for its two branches
    let repo = github.sent().iter().filter(|r| r.url() == "https://api.github.com/repositories/42").count();
    assert_eq!(repo, 1);
    events.assert_dispatched_where::<app::forge::events::BranchClosed>(|e| {
        e.project_id == project && e.branch == "gone" && e.why == "branch_deleted"
    });
    events.assert_dispatched_times::<app::forge::events::BranchClosed>(1);
    // Both were asked about today: neither again until tomorrow
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500, later).await?, 0);
    Ok(())
}

/// A project linked to no repository, uploading with a token alone (docspring/visualci-smoke's probe builds, 9 Dec
/// 2026): its deleted branch's waiting builds are closed through its organization's GitHub installation, read from the
/// repository its builds name. Another organization's project naming the same repository, without an installation of
/// its own, isn't asked about.
#[laravel::test]
async fn an_unlinked_projects_deleted_branch_closes_through_its_organizations_installation(
    _app: Application,
) -> laravel::Result<()> {
    let mut projects = Vec::new();
    for slug in ["acme", "other"] {
        let org: i64 = db::query!(
            "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        let project: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, 'smoke', 'Smoke', now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        let info = json!({ "provider": "github", "repository_url": "https://github.com/acme/web" });
        waiting_on_two_branches(project, info).await?;
        if slug == "acme" {
            db::query!(
                "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, \
                   organization_id) VALUES ('8', '99', 'Acme', 'Organization', {org})"
            )
            .insert()
            .await?;
        }
        projects.push(project);
    }
    let events = laravel::event::fake();
    // Held: a fake dropped at once fakes nothing
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/8/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repos/acme/web/branches/still-here", json!({ "name": "still-here" }))
        .with("api.github.com/repos/acme/web/branches/*", laravel::http::client::response().status(404).json(json!({})))
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "full_name": "acme/web" }))
        .prevent_stray_requests();
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500, later).await?, 1);
    events.assert_dispatched_where::<app::forge::events::BranchClosed>(|e| {
        e.project_id == projects[0] && e.branch == "gone" && e.why == "branch_deleted"
    });
    events.assert_dispatched_times::<app::forge::events::BranchClosed>(1);
    Ok(())
}

/// A repository renamed, or its organization renamed, without a webhook VisualCI acted on (an organization's rename
/// sends no per-repository delivery): the hourly sync reads each linked repository's name by GitHub's ID anyway, and
/// gives the projects linked to it, and the repository picker's cached name, the name it has now.
#[laravel::test]
async fn a_renamed_repository_is_followed_within_the_hour(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let mut projects = Vec::new();
    for (slug, url, repository_id) in [
        ("web", "https://github.com/old-org/web", "42"),
        ("docs", "https://github.com/old-org/docs", "43"),
        ("site", "https://github.com/acme/site", "44"),
    ] {
        let id: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
               forge_installation, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', {url}, {repository_id}, '7', now(), now()) \
             RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        projects.push(id);
    }
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ('7', '5005', 'acme', 'Organization')"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission) \
         VALUES ({ada_id}, '7', '42', 'old-org/web', 'admin')"
    )
    .insert()
    .await?;
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/collaborators*", json!([]))
        .with("api.github.com/repositories/43/collaborators*", json!([]))
        .with("api.github.com/repositories/44/collaborators*", json!([]))
        .with("api.github.com/repositories/42", json!({ "id": 42, "full_name": "acme/web" }))
        // Renamed within the organization too
        .with("api.github.com/repositories/43", json!({ "id": 43, "full_name": "acme/handbook" }))
        .with("api.github.com/repositories/44", json!({ "id": 44, "full_name": "acme/site" }))
        .with("api.github.com/repos/*", laravel::http::client::response().status(301).json(json!({})))
        .prevent_stray_requests();
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let synced = sync_github(&app).await?;
    assert_eq!(synced.renamed, 2, "{synced:?}");
    let mut urls = Vec::new();
    for &id in &projects {
        let url: Option<String> = db::query!("SELECT repository_url FROM projects WHERE id = {id}").scalar().await?;
        urls.push(url.unwrap_or_default());
    }
    assert_eq!(
        urls,
        ["https://github.com/acme/web", "https://github.com/acme/handbook", "https://github.com/acme/site"]
    );
    let name: Option<String> =
        db::query!("SELECT full_name FROM user_repositories WHERE user_id = {ada_id}").scalar().await?;
    assert_eq!(name.as_deref(), Some("acme/web"));
    // Already current: the next run changes nothing
    assert_eq!(sync_github(&app).await?.renamed, 0);
    Ok(())
}

/// A project linked to GitHub repository `repository_id` through installation 7 (or a GitLab one), by Ada.
async fn project(org: i64, slug: &str, forge: &str, url: &str, repository_id: &str) -> laravel::Result<i64> {
    let installation = (forge == "github").then_some("7");
    Ok(db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, {slug}, {slug}, {forge}, {url}, {repository_id}, {installation}, now(), \
           now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap())
}

async fn url_of(project: i64) -> laravel::Result<String> {
    let url: Option<String> = db::query!("SELECT repository_url FROM projects WHERE id = {project}").scalar().await?;
    Ok(url.unwrap_or_default())
}

async fn installation_of(project: i64) -> laravel::Result<Option<String>> {
    Ok(db::query!("SELECT forge_installation FROM projects WHERE id = {project}")
        .scalar::<Option<String>>()
        .await?
        .flatten())
}

/// One repository whose collaborators the installation can't list (a public repository transferred to an account the
/// installation doesn't cover still answers `GET /repositories/{id}`, then 403 for its collaborators) doesn't stop the
/// hourly sync for everyone: it's unseen, so its project is unlinked and not pointed at the new owner, and the other
/// repositories are still followed. A GitLab project with the same numeric ID is GitLab's, untouched; a repository
/// GitHub answers 404 for keeps its URL (and is unlinked as unseen).
#[laravel::test]
async fn a_repository_the_installation_cant_read_doesnt_stop_the_sync(_app: Application) -> laravel::Result<()> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let transferred = project(org, "lib", "github", "https://github.com/acme/lib", "41").await?;
    let renamed = project(org, "web", "github", "https://github.com/old-org/web", "42").await?;
    let gone = project(org, "old", "github", "https://github.com/acme/old", "43").await?;
    let gitlab = project(org, "gl", "gitlab", "https://gitlab.com/old-org/web", "42").await?;
    // Ada linked the transferred one: with its collaborators unreadable, she can't be shown to maintain it
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE projects SET linked_by = {ada_id} WHERE id = {transferred}").update().await?;
    let forbidden = || {
        laravel::http::client::response()
            .status(403)
            .json(json!({ "message": "Resource not accessible by integration" }))
    };
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/41/collaborators*", forbidden())
        .with("api.github.com/repositories/42/collaborators*", json!([]))
        .with("api.github.com/repositories/41", json!({ "id": 41, "full_name": "someone-else/lib" }))
        .with("api.github.com/repositories/42", json!({ "id": 42, "full_name": "acme/web" }))
        .with("api.github.com/repositories/43", laravel::http::client::response().status(404).json(json!({})))
        .prevent_stray_requests();
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let synced = sync_github(&app).await?;
    assert_eq!(synced.renamed, 1, "{synced:?}");
    assert_eq!(url_of(renamed).await?, "https://github.com/acme/web");
    assert_eq!(url_of(transferred).await?, "https://github.com/acme/lib", "not pointed at an owner it can't cover");
    assert_eq!(url_of(gone).await?, "https://github.com/acme/old");
    assert_eq!(url_of(gitlab).await?, "https://gitlab.com/old-org/web");
    assert_eq!(installation_of(renamed).await?.as_deref(), Some("7"));
    assert_eq!(installation_of(transferred).await?, None, "unlinked as unseen");
    assert_eq!(synced.unlinked, 1, "{synced:?}");
    let lost: Option<String> = db::query!("SELECT link_lost FROM projects WHERE id = {transferred}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(
        lost.as_deref(),
        Some(
            "VisualCI's GitHub App can't see acme/lib any more. Add the repository to the app's installation on GitHub."
        )
    );
    Ok(())
}

/// GitHub's rate limit answering for a repository's collaborators (a secondary limit's 403 with `retry-after`, a
/// primary limit's 403 with no calls left, or a 429) says nothing about access: the run defers, so nobody is unlinked
/// and its heartbeat stays healthy, and the next run tries again. A 403 that doesn't say the installation can't read
/// the repository is an error, never an unlink.
#[laravel::test]
async fn a_rate_limit_answer_defers_the_sync_and_unlinks_nobody(_app: Application) -> laravel::Result<()> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let web = project(org, "web", "github", "https://github.com/acme/web", "42").await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE projects SET linked_by = {ada_id} WHERE id = {web}").update().await?;
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let response = || laravel::http::client::response();
    let limits = [
        (
            "secondary",
            response()
                .status(403)
                .header("retry-after", "60")
                .header("x-ratelimit-remaining", "4000")
                .json(json!({ "message": "You have exceeded a secondary rate limit" })),
        ),
        (
            "primary",
            response()
                .status(403)
                .header("x-ratelimit-remaining", "0")
                .json(json!({ "message": "API rate limit exceeded for installation" })),
        ),
        ("429", response().status(429).json(json!({}))),
    ];
    for (what, answer) in limits {
        let _github = laravel::http::client::fake()
            .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
            .with("api.github.com/repositories/42/collaborators*", answer)
            .with("api.github.com/repositories/42", json!({ "id": 42, "full_name": "acme/web" }))
            .prevent_stray_requests();
        let synced = sync_github(&app).await?;
        assert!(synced.deferred, "{what}: {synced:?}");
        assert_eq!(installation_of(web).await?.as_deref(), Some("7"), "{what}: still linked");
    }
    // A 403 without a reason: an error the run reports, not an unlink
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/collaborators*", response().status(403).json(json!({})))
        .with("api.github.com/repositories/42", json!({ "id": 42, "full_name": "acme/web" }))
        .prevent_stray_requests();
    assert!(sync_github(&app).await.is_err());
    assert_eq!(installation_of(web).await?.as_deref(), Some("7"), "a bare 403 unlinks nobody");
    Ok(())
}

/// The sync reads each link's URL before asking GitHub and replaces it only if it's still that URL: a webhook that
/// moved the link in between (here, to `acme/website`) knows a newer name than the run read, and isn't undone.
#[laravel::test]
async fn the_sync_doesnt_undo_a_rename_a_webhook_applied_meanwhile(_app: Application) -> laravel::Result<()> {
    use app::forge::reach::{Link, Reach};
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let moved = project(org, "web", "github", "https://github.com/acme/website", "42").await?;
    let stale = project(org, "docs", "github", "https://github.com/old-org/docs", "43").await?;
    let mut reach = Reach::default();
    for (project_id, id, read, path) in [
        (moved, "42", "https://github.com/acme/web", "acme/web"),
        (stale, "43", "https://github.com/old-org/docs", "acme/docs"),
    ] {
        reach.links.push(Link {
            project_id,
            repository_id: id.into(),
            installation: "7".into(),
            url: Some(read.into()),
        });
        reach.paths.insert((id.into(), "7".into()), path.into());
    }
    assert_eq!(app::forge::sync::follow_renames(&reach).await?, 1);
    assert_eq!(url_of(moved).await?, "https://github.com/acme/website", "the webhook's newer name stays");
    assert_eq!(url_of(stale).await?, "https://github.com/acme/docs");
    Ok(())
}
