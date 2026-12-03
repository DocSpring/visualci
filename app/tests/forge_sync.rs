//! The hourly sync rechecks everyone with a GitHub identity: a membership GitHub no longer grants (here, its
//! organization's repository was unlinked) goes, one made by an invitation stays.

use app::forge::github_app::GithubApp;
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
        let org: i64 = db::query!(
            "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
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
        Synced { people: 1, changed: 1, unlinked: 0, open_source: 0, branches_closed: 0, deferred: false }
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

/// A GitHub App key made once per run (base64 of its PEM).
fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use base64::Engine;
        use rsa::pkcs1::EncodeRsaPrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).expect("a key");
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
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
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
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
        .with("api.github.com/repos/acme/web/collaborators*", json!([{ "id": 1001, "role_name": "write" }]));
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    let synced = sync_github(&app).await?;
    assert_eq!(synced.unlinked, 1);
    let installation: Option<String> = db::query!("SELECT forge_installation FROM projects WHERE id = {project}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(installation, None);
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
    for (number, branch) in [(1, "gone"), (2, "still-here")] {
        db::query!(
            "INSERT INTO builds (pid, project_id, number, commit_sha, branch, mode, review_state, created_at, updated_at) \
             VALUES (gen_random_uuid(), {project}, {number}, 'abc', {branch}, 'ci', 'pending', now(), now())"
        )
        .insert()
        .await?;
    }
    let events = laravel::event::fake();
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42", json!({ "full_name": "acme/web" }))
        .with("api.github.com/repos/acme/web/branches/still-here", json!({ "name": "still-here" }))
        .with("api.github.com/repos/acme/web/branches/*", laravel::http::client::response().status(404).json(json!({})))
        .with("api.github.com/repos/acme/web", json!({ "id": 42 }));
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None };
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500).await?, 1);
    events.assert_dispatched_where::<app::forge::events::BranchClosed>(|e| {
        e.project_id == project && e.branch == "gone" && e.why == "branch_deleted"
    });
    events.assert_dispatched_times::<app::forge::events::BranchClosed>(1);
    // Both were asked about today: neither again until tomorrow
    assert_eq!(app::forge::sync::close_deleted_branches(&app, 500).await?, 0);
    Ok(())
}
