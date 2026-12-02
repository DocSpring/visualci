//! Tokens in the web app: a personal token works as its person until deleted; a project's admin makes its tokens,
//! a member can't; making one emails a notice.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await
}

#[laravel::test]
async fn a_personal_token_works_until_it_is_deleted(app: Application) -> laravel::Result<()> {
    let ada = person("ada@example.com").await?;
    let made = app
        .post("/api/ui/me/tokens")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "name": "laptop" }))
        .await;
    made.assert_ok();
    let token = made.json()["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("vcu_") && token.len() == 44);
    app.get("/api/v1/whoami")
        .header("authorization", format!("Bearer {token}"))
        .await
        .assert_ok()
        .assert_json_path("client.token_name", "laptop");
    let list = app.get("/api/ui/me/tokens").acting_as(&ada).await;
    list.assert_ok().assert_json_path("tokens.0.name", "laptop").assert_json_path("tokens.0.prefix", &token[..10]);
    let id = list.json()["tokens"][0]["id"].as_i64().unwrap();
    app.delete(format!("/api/ui/me/tokens/{id}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    app.get("/api/v1/whoami").header("authorization", format!("Bearer {token}")).await.assert_status(401);
    let notices: Option<i64> = db::query!("SELECT count(*) FROM emails WHERE kind = 'token_created'").scalar().await?;
    assert_eq!(notices, Some(1));
    Ok(())
}

#[laravel::test]
async fn only_a_projects_admins_make_its_tokens(app: Application) -> laravel::Result<()> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) VALUES (gen_random_uuid(), {org}, 'web', 'Web', now(), now())"
    )
    .insert()
    .await?;
    let admin = person("admin@example.com").await?;
    let member = person("member@example.com").await?;
    for (u, role) in [(admin.id, "admin"), (member.id, "member")] {
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) VALUES ({org}, {u}, {role}, 'created', now(), now())"
        )
        .insert()
        .await?;
    }
    let make = |u: &User| {
        app.post("/api/ui/orgs/acme/projects/web/tokens")
            .acting_as(u)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "name": "CI" }))
    };
    make(&member).await.assert_status(403);
    let token = make(&admin).await.json()["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("vci_"));
    app.get("/api/v1/whoami")
        .header("authorization", format!("Bearer {token}"))
        .await
        .assert_ok()
        .assert_json_path("principal.kind", "project");
    Ok(())
}
