//! An organization's self-managed GitLab (sc-12318): its admins add and remove it, with the OAuth application's secret
//! sealed; an address that isn't a GitLab's own is refused, and members can't add one. People sign in, or link their
//! account, there with the OAuth code flow and PKCE, a state from another sign-in is refused, and the instance's
//! addresses never match an existing account.

use app::models::User;
use laravel::auth::social;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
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

fn new_instance(base_url: &str) -> serde_json::Value {
    json!({ "base_url": base_url, "client_id": "app-id", "client_secret": "app-secret" })
}

async fn add(app: &Application, user: &User, body: serde_json::Value) -> TestResponse {
    app.post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(user)
        .header("sec-fetch-site", "same-origin")
        .json(body)
        .await
}

#[laravel::test]
async fn an_admin_adds_and_removes_a_gitlab(app: Application) -> laravel::Result<()> {
    let grace = person("Grace", "grace@example.com").await?;
    let acme = org_with("acme", &grace, "admin").await?;

    let added = add(&app, &grace, new_instance("https://GitLab.Example.com/")).await;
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
    assert!(!stored.contains("app-secret"), "sealed");
    assert_eq!(laravel::crypt::decrypt_string(&stored).ok().as_deref(), Some("app-secret"));

    // The organization's page lists it
    app.get("/api/ui/orgs/acme")
        .acting_as(&grace)
        .await
        .assert_ok()
        .assert_json_path("gitlab_instances.0.id", id.as_str())
        .assert_json_path("gitlab_instances_enabled", true);

    // Adding the same address again replaces its OAuth application
    add(
        &app,
        &grace,
        json!({ "base_url": "https://gitlab.example.com", "client_id": "new-id", "client_secret": "s2" }),
    )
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

#[laravel::test]
async fn an_address_that_isnt_a_gitlabs_is_refused(app: Application) -> laravel::Result<()> {
    let grace = person("Grace", "grace@example.com").await?;
    org_with("acme", &grace, "admin").await?;
    for url in [
        "https://gitlab.com",
        "https://git.example.com/gitlab",
        "ftp://git.example.com",
        "not a url",
        "https://10.0.0.5",
    ] {
        add(&app, &grace, new_instance(url)).await.assert_status(422);
    }
    let count: Option<i64> = db::query!("SELECT count(*) FROM gitlab_instances").scalar().await?;
    assert_eq!(count, Some(0));
    Ok(())
}

#[laravel::test]
async fn members_cant_add_one(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    org_with("acme", &ada, "member").await?;
    add(&app, &ada, new_instance("https://gitlab.example.com")).await.assert_status(403);
    Ok(())
}

/// Acme's GitLab at gitlab.example.com, as its admin added it; returns its ID.
async fn acme_instance(app: &Application) -> laravel::Result<String> {
    let grace = person("Grace", "grace@example.com").await?;
    org_with("acme", &grace, "admin").await?;
    let added = add(app, &grace, new_instance("https://gitlab.example.com")).await;
    Ok(added.json()["gitlab_instances"][0]["id"].as_str().unwrap().to_string())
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

#[laravel::test]
async fn someone_signs_in_with_an_organizations_gitlab(app: Application) -> laravel::Result<()> {
    let id = acme_instance(&app).await?;
    let api = instance_api();
    // Someone already has an account with the address the instance reports
    let existing = person("Ada", "ada@example.com").await?;
    let existing_id = existing.id;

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
    assert_ne!(user_id, existing_id, "an instance's addresses are its admins' to set, so they match no account");
    let site: Option<String> =
        db::query!("SELECT site FROM identities WHERE user_id = {user_id} AND forge = 'gitlab'").scalar().await?;
    assert_eq!(site.as_deref(), Some("https://gitlab.example.com"), "an instance's identity names its site");
    Ok(())
}

#[laravel::test]
async fn someone_links_their_account_there(app: Application) -> laravel::Result<()> {
    let id = acme_instance(&app).await?;
    // Grace signs in with GitHub (faked), then links her account on Acme's GitLab
    let _api = instance_api()
        .with(
            "api.github.com/user/emails*",
            json!([{ "email": "grace@example.com", "primary": true, "verified": true }]),
        )
        .with("api.github.com/user/installations*", json!({ "installations": [] }));
    let _social = social::fake().with(
        social::Provider::GITHUB,
        social::User::fake("gh-7").name("Grace").raw(json!({ "login": "grace" })).verified_email("grace@example.com"),
    );
    let signed_in = app.get("/auth/github/callback").await;
    let grace_id = User::first_where(User::email.eq("grace@example.com")).await?.expect("Grace").id;
    let link = app
        .post(format!("/auth/gitlab-{id}/link"))
        .with_cookies_from(&signed_in)
        .json(json!({ "return_to": "/acme" }))
        .await;
    link.assert_ok();
    let state = state_of(link.json()["url"].as_str().unwrap());
    app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state={state}"))
        .with_cookies_from(&link)
        .await
        .assert_redirect_to("/acme");
    let login: Option<String> =
        db::query!("SELECT login FROM identities WHERE forge = 'gitlab' AND user_id = {grace_id}").scalar().await?;
    assert_eq!(login.as_deref(), Some("ada"), "linked to Grace's account, though its address isn't hers");
    Ok(())
}

/// A state this session didn't start signs no one in: it starts the sign-in again (a second click on the forge's
/// Authorize, a reload), and a second one in a row gets an error rather than a loop.
#[laravel::test]
async fn a_state_from_another_sign_in_is_refused(app: Application) -> laravel::Result<()> {
    let id = acme_instance(&app).await?;
    let _api = instance_api();
    let start = app.get(format!("/auth/gitlab-{id}")).await;
    let again =
        app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state=not-the-state")).with_cookies_from(&start).await;
    again.assert_redirect_to(format!("/auth/gitlab-{id}"));
    app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state=not-the-state"))
        .with_cookies_from(&again)
        .await
        .assert_status(403);
    // Nor without the session that started it
    let state = state_of(start.header("location").unwrap());
    app.get(format!("/auth/gitlab-{id}/callback?code=c0de&state={state}"))
        .await
        .assert_redirect_to(format!("/auth/gitlab-{id}"));
    let users: Option<i64> = db::query!("SELECT count(*) FROM users WHERE name = 'Ada Lovelace'").scalar().await?;
    assert_eq!(users, Some(0));
    Ok(())
}

#[laravel::test]
async fn cancelling_at_the_gitlab_comes_back(app: Application) -> laravel::Result<()> {
    let id = acme_instance(&app).await?;
    let start = app.get(format!("/auth/gitlab-{id}?return_to=/acme")).await;
    app.get(format!("/auth/gitlab-{id}/callback?error=access_denied"))
        .with_cookies_from(&start)
        .await
        .assert_redirect_to("/acme");
    Ok(())
}

#[laravel::test]
async fn an_unknown_gitlab_has_no_sign_in(app: Application) -> laravel::Result<()> {
    app.get(format!("/auth/gitlab-{}", laravel::str::uuid7())).await.assert_status(404);
    app.get("/auth/gitlab-not-a-uuid").await.assert_status(404);
    Ok(())
}
