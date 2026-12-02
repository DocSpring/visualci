//! An organization's admins register self-managed GitLab instances: the OAuth application's secret is stored
//! encrypted, a URL that isn't an instance's address is refused, members can't add or remove them, and a server
//! without `VISUALCI_SECRETS_KEY` refuses to store the secret.

use app::models::User;
use laravel::db;
use laravel::http::client;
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

/// Acme's instance at gitlab.example.com, as its admin added it; returns its ID.
async fn acme_instance() -> laravel::Result<String> {
    let grace = person("Grace", "grace@example.com").await?;
    let acme = org_with("acme", &grace, "admin").await?;
    let instance =
        app::forge::instances::upsert(acme, "https://gitlab.example.com", "app-id", "app-secret", grace.id).await?;
    Ok(instance.pid.to_string())
}

/// The instance's OAuth token endpoint and API, as a sign-in reads them.
fn instance_api() -> client::HttpFake {
    client::fake()
        .with("gitlab.example.com/oauth/token", json!({ "access_token": "tok", "token_type": "Bearer" }))
        .with(
            "gitlab.example.com/api/v4/user",
            json!({ "id": 77, "username": "ada", "name": "Ada Lovelace", "email": "ada@example.com",
                    "confirmed_at": "2026-01-01T00:00:00Z", "avatar_url": null }),
        )
        .with(
            "gitlab.example.com/api/v4/projects*",
            json!([{ "id": 5, "web_url": "https://gitlab.example.com/acme/web",
                     "permissions": { "project_access": { "access_level": 40 } } }]),
        )
}

/// The `state` in a redirect to the instance's authorization page.
fn state_of(location: &str) -> String {
    url::Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .expect("a state")
}

#[laravel::test(app = with_key)]
async fn someone_signs_in_with_an_organizations_instance(app: Application) -> laravel::Result<()> {
    let id = acme_instance().await?;
    let api = instance_api();
    // Someone already has an account with the address the instance reports
    let existing = person("Ada", "ada@example.com").await?;
    let existing_id = existing.id;
    db::query!("UPDATE users SET email_verified_at = now() WHERE id = {existing_id}").update().await?;

    let start = app.get(format!("/auth/gitlab-{id}?return_to=/acme")).await;
    start.assert_redirect();
    let location = start.header("location").unwrap().to_string();
    assert!(location.starts_with("https://gitlab.example.com/oauth/authorize?"), "{location}");
    assert!(location.contains("client_id=app-id") && location.contains("code_challenge_method=S256"), "{location}");
    assert!(location.contains(&format!("%2Fauth%2Fgitlab-{id}%2Fcallback")), "{location}");

    let state = state_of(&location);
    let done = app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state={state}")).with_cookies_from(&start).await;
    done.assert_redirect_to("/acme");

    let exchange = api.sent().into_iter().find(|r| r.url().ends_with("/oauth/token")).expect("the code exchanged");
    let form = String::from_utf8_lossy(exchange.body()).into_owned();
    assert!(form.contains("client_secret=app-secret") && form.contains("code=c0de") && form.contains("code_verifier="));

    let user = User::first_where(User::name.eq("Ada Lovelace")).await?.expect("an account");
    let user_id = user.id;
    // An instance's addresses are its own admins' to set, so they never match an existing account
    assert_ne!(user_id, existing_id);
    let site: Option<String> =
        db::query!("SELECT site FROM identities WHERE user_id = {user_id} AND forge = 'gitlab'").scalar().await?;
    assert_eq!(site.as_deref(), Some("https://gitlab.example.com"), "an instance's identity names its site");
    Ok(())
}

#[laravel::test(app = with_key)]
async fn a_state_from_another_sign_in_is_refused(app: Application) -> laravel::Result<()> {
    let id = acme_instance().await?;
    let _api = instance_api();
    let start = app.get(format!("/auth/gitlab-{id}")).await;
    app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state=not-the-state"))
        .with_cookies_from(&start)
        .await
        .assert_status(400);
    // Nor without the session that started it
    let state = state_of(start.header("location").unwrap());
    app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state={state}")).await.assert_status(400);
    let users: Option<i64> = db::query!("SELECT count(*) FROM users WHERE name = 'Ada Lovelace'").scalar().await?;
    assert_eq!(users, Some(0));
    Ok(())
}

#[laravel::test(app = with_key)]
async fn an_unknown_instance_has_no_sign_in(app: Application) -> laravel::Result<()> {
    app.get(format!("/auth/gitlab-{}", laravel::str::uuid7())).await.assert_status(404);
    app.get("/auth/gitlab-not-a-uuid").await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn an_instance_that_resolves_to_a_private_address_is_never_reached(_app: Application) -> laravel::Result<()> {
    let e = app::forge::outbound::send(client::get("http://localhost:9/"), "http://localhost:9").await.unwrap_err();
    assert!(format!("{e:?}").contains("no public address"), "{e:?}");
    Ok(())
}
