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

/// A project linking `url`, whose repository GitHub knows as `id` (the tests use the path).
async fn project(org: i64, slug: &str, url: &str) -> laravel::Result<()> {
    let id = url.trim_start_matches("https://github.com/");
    project_with_id(org, slug, url, Some(id)).await
}

async fn project_with_id(org: i64, slug: &str, url: &str, id: Option<&str>) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', {url}, {id}, '1', now(), now())"
    )
    .insert()
    .await?;
    Ok(())
}

async fn role(org: i64, user: i64) -> laravel::Result<Option<String>> {
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user}").scalar().await
}

/// A repository from a sign-in, with GitHub's ID for it (the tests use the path).
fn repo(path: &str) -> Repository {
    Repository::parse(path).expect("a repository").with_id(Some(path.to_string()))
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
    assert_eq!(apply(ada.id, ForgeKind::Github, "", &reach).await?, 2);
    assert_eq!(role(acme, ada.id).await?.as_deref(), Some("admin"));
    assert_eq!(role(globex, ada.id).await?.as_deref(), Some("read"));
    assert_eq!(role(invited, ada.id).await?.as_deref(), Some("admin"), "an invitation's membership stays as it is");

    // Next sign-in: write on acme's web only, nothing at globex
    let reach = vec![(repo("acme/web"), Permission::Write)];
    assert_eq!(apply(ada.id, ForgeKind::Github, "", &reach).await?, 2);
    assert_eq!(role(acme, ada.id).await?.as_deref(), Some("member"));
    assert_eq!(role(globex, ada.id).await?, None, "the forge's membership goes");
    assert_eq!(role(invited, ada.id).await?.as_deref(), Some("admin"), "the invited one doesn't");
    Ok(())
}

#[laravel::test]
async fn a_repository_at_the_same_url_but_another_id_grants_nothing(_app: Application) -> laravel::Result<()> {
    // acme linked acme/web, then renamed it; someone else made a new acme/web and signs in as its admin
    let eve = create!(User { pid: laravel::str::uuid7(), name: "Eve", email: "eve@example.com", staff: false }).await?;
    let acme = org("acme").await?;
    project_with_id(acme, "web", "https://github.com/acme/web", Some("1001")).await?;
    // And a link whose ID isn't known yet grants nothing until it's backfilled
    let other = org("other").await?;
    project_with_id(other, "app", "https://github.com/other/app", None).await?;
    let new_repo = Repository::parse("acme/web").unwrap().with_id(Some("2002".into()));
    let other_repo = Repository::parse("other/app").unwrap().with_id(Some("3003".into()));
    let changed =
        apply(eve.id, ForgeKind::Github, "", &[(new_repo, Permission::Admin), (other_repo, Permission::Admin)]).await?;
    assert_eq!(changed, 0);
    assert_eq!(role(acme, eve.id).await?, None);
    assert_eq!(role(other, eve.id).await?, None);
    // Without an ID from the forge, a repository grants nothing either
    let unknown = Repository::parse("acme/web").unwrap();
    assert_eq!(apply(eve.id, ForgeKind::Github, "", &[(unknown, Permission::Admin)]).await?, 0);
    Ok(())
}

/// A sign-in's repositories are the ones GitHub lists for the person through the App's installations, which are only
/// those they have explicit access to (owner, collaborator, team or organization member). A public repository they can
/// merely read isn't listed, so the organization linking it gets no member.
#[laravel::test]
async fn only_explicit_access_through_the_installation_grants_a_membership(app: Application) -> laravel::Result<()> {
    use laravel::auth::social::{self, Provider};
    use laravel::http::client;
    let _github = client::fake()
        .with("api.github.com/user/emails*", json!([{ "email": "ada@example.com", "primary": true, "verified": true }]))
        .with(
            "api.github.com/user/installations/*/repositories*",
            json!({ "repositories": [
                { "id": 9, "full_name": "acme/web", "permissions": { "admin": false, "push": true, "pull": true } },
            ] }),
        )
        .with("api.github.com/user/installations*", json!({ "installations": [{ "id": 1 }] }));
    let _social = social::fake().with(
        Provider::GITHUB,
        social::User::fake("gh-1").name("Ada").raw(json!({ "login": "ada" })).verified_email("ada@example.com"),
    );
    let (acme, public) = (org("acme").await?, org("public").await?);
    project_with_id(acme, "web", "https://github.com/acme/web", Some("9")).await?;
    project_with_id(public, "lib", "https://github.com/public/lib", Some("77")).await?;
    app.get("/auth/github/callback").await.assert_redirect();
    let ada = User::first_where(User::email.eq("ada@example.com")).await?.expect("an account");
    assert_eq!(role(acme, ada.id).await?.as_deref(), Some("member"));
    assert_eq!(role(public, ada.id).await?, None, "reading a public repository makes nobody a member");
    Ok(())
}
