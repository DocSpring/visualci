//! Memberships follow the forge: a sign-in's repositories decide the person's memberships in the organizations that
//! link them, and only the forge's own memberships change.

use app::auth::memberships::apply;
use app::forge::{ForgeKind, Permission, Repository};
use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn org(slug: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
    )
    .scalar::<i64>()
    .await?
    .expect("an id"))
}

async fn project(org: i64, slug: &str, url: &str) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', {url}, '1', now(), now())"
    )
    .insert()
    .await?;
    Ok(())
}

async fn role(org: i64, user: i64) -> laravel::Result<Option<String>> {
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user}").scalar().await
}

fn repo(path: &str) -> Repository {
    Repository::parse(path).expect("a repository")
}

#[laravel::test]
async fn sign_ins_add_change_and_remove_the_forges_memberships(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let (acme, globex, invited) = (org("acme").await?, org("globex").await?, org("initech").await?);
    project(acme, "web", "https://github.com/acme/web").await?;
    project(acme, "api", "https://github.com/acme/api").await?;
    project(globex, "app", "https://github.com/globex/app").await?;
    project(invited, "x", "https://github.com/initech/x").await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({invited}, {ada_id}, 'admin', 'invite', now(), now())"
    )
    .insert()
    .await?;

    // Write on one of acme's repositories and admin on the other: admin wins. Read on globex's.
    let reach = vec![
        (repo("acme/web"), Permission::Write),
        (repo("acme/api"), Permission::Admin),
        (repo("globex/app"), Permission::Read),
        (repo("initech/x"), Permission::Read),
    ];
    assert_eq!(apply(ada.id, ForgeKind::Github, "", &reach, "https://gitlab.com").await?, 2);
    assert_eq!(role(acme, ada.id).await?.as_deref(), Some("admin"));
    assert_eq!(role(globex, ada.id).await?.as_deref(), Some("read"));
    assert_eq!(role(invited, ada.id).await?.as_deref(), Some("admin"), "an invitation's membership stays as it is");

    // Next sign-in: write on acme's web only, nothing at globex
    let reach = vec![(repo("acme/web"), Permission::Write)];
    assert_eq!(apply(ada.id, ForgeKind::Github, "", &reach, "https://gitlab.com").await?, 2);
    assert_eq!(role(acme, ada.id).await?.as_deref(), Some("member"));
    assert_eq!(role(globex, ada.id).await?, None, "the forge's membership goes");
    assert_eq!(role(invited, ada.id).await?.as_deref(), Some("admin"), "the invited one doesn't");
    Ok(())
}
