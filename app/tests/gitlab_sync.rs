//! The hourly sync's GitLab part: memberships follow each linked project's members (a site where some project can't be
//! read changes nobody), a gitlab.com project's open source status comes from GitLab, and the bot's token is watched
//! for its expiry.

use app::forge::gitlab_sync::{bot_token_problem, sync_gitlab};
use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

fn bot() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token").create()
}

/// Ada (gitlab.com 2002), and `acme/web` linked to gitlab.com/acme/web (5) through the bot. Returns Ada's ID and acme's.
async fn ada_and_acme() -> laravel::Result<(i64, i64)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'gitlab', '', '2002', 'ada', now(), now())"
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
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'gitlab', 'https://gitlab.com/acme/web', '5', 'bot', \
           now(), now())"
    )
    .insert()
    .await?;
    Ok((ada_id, org))
}

async fn role_in(org: i64, user: i64) -> laravel::Result<Option<String>> {
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user} AND source = 'gitlab'")
        .scalar()
        .await
}

#[laravel::test(app = bot)]
async fn memberships_follow_the_projects_members(_app: Application) -> laravel::Result<()> {
    let (ada, acme) = ada_and_acme().await?;
    let gitlab = client::fake()
        .with("gitlab.com/api/v4/projects/5/members/all*", json!([{ "id": 2002, "access_level": 40 }, { "id": 9 }]));
    let synced = sync_gitlab().await?;
    assert_eq!((synced.people, synced.changed), (1, 1));
    assert!(synced.failed.is_empty());
    assert!(role_in(acme, ada).await?.is_some(), "a Maintainer on the project is in its organization");
    assert!(gitlab.sent()[0].header("authorization").is_some_and(|h| h == "Bearer bot-token"));

    // No longer a member: the membership goes
    let _gitlab = client::fake().with("gitlab.com/api/v4/projects/5/members/all*", json!([]));
    sync_gitlab().await?;
    assert_eq!(role_in(acme, ada).await?, None);
    Ok(())
}

#[laravel::test(app = bot)]
async fn a_gitlab_that_cant_be_read_changes_nobody(_app: Application) -> laravel::Result<()> {
    let (ada, acme) = ada_and_acme().await?;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({acme}, {ada}, 'member', 'gitlab', now(), now())"
    )
    .insert()
    .await?;
    let _gitlab = client::fake().with("gitlab.com/api/v4/projects/5/members/all*", client::response().status(502));
    let synced = sync_gitlab().await?;
    assert_eq!(synced.failed, vec!["https://gitlab.com/acme/web".to_string()]);
    assert_eq!(role_in(acme, ada).await?.as_deref(), Some("member"), "kept until GitLab answers");
    Ok(())
}

/// One organization's project that can't be read holds back only that organization's memberships.
#[laravel::test(app = bot)]
async fn one_unreadable_project_doesnt_stop_everyone_elses_sync(_app: Application) -> laravel::Result<()> {
    let (ada, acme) = ada_and_acme().await?;
    let beta: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'beta', 'Beta', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {beta}, 'app', 'App', 'gitlab', 'https://gitlab.com/beta/app', '6', 'bot', \
           now(), now())"
    )
    .insert()
    .await?;
    for org in [acme, beta] {
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
             VALUES ({org}, {ada}, 'member', 'gitlab', now(), now())"
        )
        .insert()
        .await?;
    }
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/projects/5/members/all*", json!([]))
        .with("gitlab.com/api/v4/projects/6/members/all*", client::response().status(401));
    let synced = sync_gitlab().await?;
    assert_eq!(synced.failed, vec!["https://gitlab.com/beta/app".to_string()]);
    assert_eq!(role_in(acme, ada).await?, None, "acme's project was read: Ada isn't a member any more");
    assert_eq!(role_in(beta, ada).await?.as_deref(), Some("member"), "beta's couldn't be: kept");
    Ok(())
}

#[laravel::test(app = bot)]
async fn a_gitlab_com_projects_open_source_status_comes_from_gitlab(_app: Application) -> laravel::Result<()> {
    let (_, acme) = ada_and_acme().await?;
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/projects/5*", json!({ "id": 5, "visibility": "public", "license": { "key": "mit" } }));
    let id: i64 = db::query!("SELECT id FROM projects WHERE organization_id = {acme}").scalar().await?.unwrap();
    let github = laravel::config().get::<app::forge::github_app::GithubApp>().cloned().unwrap();
    app::forge::open_source::refresh(&github, id).await?;
    let (public, open_source): (bool, bool) = {
        let row = db::query!("SELECT repository_public, open_source FROM projects WHERE id = {id}")
            .select_one()
            .await?
            .unwrap();
        (row.try_get("repository_public")?, row.try_get("open_source")?)
    };
    assert!(public && open_source, "public, MIT");
    Ok(())
}

#[laravel::test(app = bot)]
async fn the_bots_token_is_watched_for_its_expiry(_app: Application) -> laravel::Result<()> {
    let soon = (laravel::now().timestamp().as_second() / 86_400) + 10;
    let soon = {
        // Days since the epoch back to a date
        let z = soon + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02}")
    };
    let _gitlab = client::fake().with(
        "gitlab.com/api/v4/personal_access_tokens/self",
        json!({ "active": true, "revoked": false, "expires_at": soon }),
    );
    let problem = bot_token_problem().await.expect("a warning");
    assert!(problem.contains("expires in 10 days"), "{problem}");

    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/personal_access_tokens/self", json!({ "active": false, "revoked": true }));
    assert!(bot_token_problem().await.expect("a failure").contains("revoked"));

    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/personal_access_tokens/self", json!({ "active": true, "expires_at": null }));
    assert_eq!(bot_token_problem().await, None, "a token that never expires");
    Ok(())
}
