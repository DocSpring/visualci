//! auth::Principal: who a request acts for, from the session or a bearer token, and what they may do.

use app::auth::{Principal, ProjectRef, Role, Via};
use app::models::{User, token_hash};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn user(email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, password: "", staff: false }).await
}

/// The memberships table belongs to the domain migrations (sc-8900); until they land, the test makes a stand-in.
async fn memberships() -> laravel::Result<()> {
    db::query!(
        "CREATE TABLE IF NOT EXISTS memberships (organization_id BIGINT NOT NULL, user_id BIGINT NOT NULL, role TEXT NOT NULL)"
    )
    .statement()
    .await?;
    Ok(())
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
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({ada_id}, 'laptop', {ph}, 'vcu_pe', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES (7, 'CI', {jh}, 'vci_pr', now(), now())"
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
        .assert_json_path("principal.project_id", 7)
        .assert_json_path("client.source", "project_token");
    app.get("/api/v1/whoami").header("authorization", "Bearer vci_nope").await.assert_status(401);
    app.get("/api/v1/whoami").await.assert_status(401);
    Ok(())
}

#[laravel::test]
async fn roles_come_from_memberships_and_a_project_token_is_a_member_of_its_project(
    _app: Application,
) -> laravel::Result<()> {
    memberships().await?;
    let ada = user("ada@example.com").await?;
    let ada_id = ada.id;
    db::query!("INSERT INTO memberships (organization_id, user_id, role) VALUES (1, {ada_id}, 'member')")
        .insert()
        .await?;
    let ada = Principal::User { user: Box::new(ada), via: Via::Session };
    let mine = ProjectRef { id: 10, organization_id: 1 };
    let theirs = ProjectRef { id: 20, organization_id: 2 };
    assert_eq!(ada.role_in(&mine).await?, Some(Role::Member));
    assert!(ada.can(Role::Read, &mine).await? && ada.can(Role::Member, &mine).await?);
    assert!(!ada.can(Role::Admin, &mine).await?);
    assert!(!ada.can(Role::Read, &theirs).await?);

    let ci = Principal::Project { project_id: 10, token_id: 1, token_name: "CI".into() };
    assert!(ci.can(Role::Member, &mine).await? && !ci.can(Role::Admin, &mine).await?);
    assert!(!ci.can(Role::Read, &ProjectRef { id: 11, organization_id: 1 }).await?, "only its own project");
    assert_eq!(ci.project_ids_visible().await?, vec![10]);
    Ok(())
}
