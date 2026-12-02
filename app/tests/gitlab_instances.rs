//! An organization's admins register self-managed GitLab instances: the OAuth application's secret is stored
//! encrypted, a URL that isn't an instance's address is refused, members can't add or remove them, and a server
//! without `VISUALCI_SECRETS_KEY` refuses to store the secret.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await?;
    User::find_or_fail(user.id).await
}

async fn org_with(slug: &str, user: &User, role: &str) -> laravel::Result<i64> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let id = user.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {id}, {role}, 'created', now(), now())"
    )
    .insert()
    .await?;
    Ok(org)
}

fn with_key() -> Application {
    app::testing::configure().with_env("VISUALCI_SECRETS_KEY", "test-secrets-key").create()
}

fn new_instance(base_url: &str) -> serde_json::Value {
    json!({ "base_url": base_url, "client_id": "app-id", "client_secret": "app-secret" })
}

#[laravel::test(app = with_key)]
async fn an_admin_adds_and_removes_an_instance(app: Application) -> laravel::Result<()> {
    let grace = person("Grace", "grace@example.com").await?;
    let acme = org_with("acme", &grace, "admin").await?;

    let added = app
        .post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .json(new_instance("https://GitLab.Example.com/"))
        .await;
    added.assert_ok();
    let list = added.json()["gitlab_instances"].as_array().unwrap().clone();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["base_url"], "https://gitlab.example.com");
    assert_eq!(list[0]["client_id"], "app-id");
    let id = list[0]["id"].as_str().unwrap().to_string();
    assert_eq!(list[0]["sign_in_url"], format!("/auth/gitlab-{id}"));
    assert!(list[0]["callback_url"].as_str().unwrap().ends_with(&format!("/auth/gitlab-{id}/callback")));
    assert!(list[0].get("client_secret_enc").is_none(), "the secret never leaves the server");

    let stored: Option<String> =
        db::query!("SELECT client_secret_enc FROM gitlab_instances WHERE organization_id = {acme}").scalar().await?;
    let stored = stored.unwrap();
    assert!(!stored.contains("app-secret"), "stored encrypted");
    assert_eq!(app::secrets::decrypt(&stored).as_deref(), Some("app-secret"));

    // Adding the same address again replaces its OAuth application
    app.post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "base_url": "https://gitlab.example.com", "client_id": "new-id", "client_secret": "s2" }))
        .await
        .assert_ok()
        .assert_json_path("gitlab_instances.0.client_id", "new-id")
        .assert_json_path("gitlab_instances.0.id", id.as_str());

    let removed = app
        .delete(format!("/api/ui/orgs/acme/gitlab-instances/{id}"))
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .await;
    removed.assert_ok();
    assert_eq!(removed.json()["gitlab_instances"], json!([]));
    Ok(())
}

#[laravel::test(app = with_key)]
async fn an_address_that_isnt_an_instance_is_refused(app: Application) -> laravel::Result<()> {
    let grace = person("Grace", "grace@example.com").await?;
    org_with("acme", &grace, "admin").await?;
    for url in ["https://gitlab.com", "https://git.example.com/gitlab", "ftp://git.example.com", "not a url"] {
        app.post("/api/ui/orgs/acme/gitlab-instances")
            .acting_as(&grace)
            .header("sec-fetch-site", "same-origin")
            .json(new_instance(url))
            .await
            .assert_status(422);
    }
    let count: Option<i64> = db::query!("SELECT count(*) FROM gitlab_instances").scalar().await?;
    assert_eq!(count, Some(0));
    Ok(())
}

#[laravel::test(app = with_key)]
async fn members_cant_add_instances(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    org_with("acme", &ada, "member").await?;
    app.post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(new_instance("https://gitlab.example.com"))
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test]
async fn a_server_without_a_secrets_key_stores_no_secrets(app: Application) -> laravel::Result<()> {
    let grace = person("Grace", "grace@example.com").await?;
    org_with("acme", &grace, "admin").await?;
    assert!(!app::forge::instances::enabled());
    let refused = app
        .post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .json(new_instance("https://gitlab.example.com"))
        .await;
    refused.assert_status(422);
    assert!(refused.text().contains("VISUALCI_SECRETS_KEY"), "{}", refused.text());
    Ok(())
}
