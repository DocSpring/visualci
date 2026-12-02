//! auth::Principal: who a request acts for, from the session or a bearer token, and what they may do.

use app::auth::{Principal, ProjectRef, Role, Via};
use app::models::{User, token_hash};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn user(email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await
}

#[laravel::test]
async fn a_signed_in_user_is_the_principal(app: Application) -> laravel::Result<()> {
    let ada = user("ada@example.com").await?;
    app.get("/api/v1/whoami")
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("principal.kind", "user")
        .assert_json_path("client.source", "web");
    Ok(())
}

#[laravel::test]
async fn tokens_name_their_user_or_project(app: Application) -> laravel::Result<()> {
    let ada = user("ada@example.com").await?;
    let (personal, project) = ("vcu_personal-test-token", "vci_project-test-token");
    let (ph, jh) = (token_hash(personal), token_hash(project));
    let ada_id = ada.id;
    let docs = fixtures::project(&fixtures::organization("acme").await?, "docs").await?;
    let docs_id = docs.id;
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({ada_id}, 'laptop', {ph}, 'vcu_pe', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({docs_id}, 'CI', {jh}, 'vci_pr', now(), now())"
    )
    .insert()
    .await?;

    app.get("/api/v1/whoami")
        .header("authorization", format!("Bearer {personal}"))
        .await
        .assert_ok()
        .assert_json_path("principal.kind", "user")
        .assert_json_path("client.source", "token")
        .assert_json_path("client.token_name", "laptop");
    app.get("/api/v1/whoami")
        .header("authorization", format!("Bearer {project}"))
        .await
        .assert_ok()
        .assert_json_path("principal.project_id", docs_id)
        .assert_json_path("client.source", "project_token");
    let used: Option<bool> =
        db::query!("SELECT last_used_at IS NOT NULL FROM project_tokens WHERE token_hash = {jh}").scalar().await?;
    assert_eq!(used, Some(true), "a token's use is recorded");
    app.get("/api/v1/whoami").header("authorization", "Bearer vci_nope").await.assert_status(401);
    app.get("/api/v1/whoami").await.assert_status(401);
    Ok(())
}

#[laravel::test]
async fn roles_come_from_memberships_and_a_project_token_is_a_member_of_its_project(
    _app: Application,
) -> laravel::Result<()> {
    let ada = user("ada@example.com").await?;
    let (acme, other) = (fixtures::organization("acme").await?, fixtures::organization("other").await?);
    fixtures::member(&acme, &ada, "member").await?;
    let ada = Principal::User { user: Box::new(ada), via: Via::Session };
    let mine = fixtures::project(&acme, "docs").await?;
    let theirs = fixtures::project(&other, "docs").await?;
    assert_eq!(ada.role_in(&mine).await?, Some(Role::Member));
    assert!(ada.can(Role::Read, &mine).await? && ada.can(Role::Member, &mine).await?);
    assert!(!ada.can(Role::Admin, &mine).await?);
    assert!(!ada.can(Role::Read, &theirs).await?);

    // As on today's server: a project token is a member of its own project, so CI (or an agent with the token) can
    // upload, finalize and review, but not change settings
    let ci = Principal::Project { project_id: mine.id, token_id: 1, token_name: "CI".into() };
    assert!(ci.can(Role::Member, &mine).await? && !ci.can(Role::Admin, &mine).await?);
    let sibling = ProjectRef { id: mine.id + 1000, organization_id: acme.id };
    assert!(!ci.can(Role::Read, &sibling).await?, "only its own project");
    assert_eq!(ci.project_ids_visible().await?, vec![mine.id]);
    Ok(())
}
