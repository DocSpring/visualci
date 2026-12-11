//! Signing in with Codeberg, or with a Forgejo an organization added (sc-8518): memberships follow the repositories
//! the person can reach, only their verified addresses count, and their refresh token is stored sealed for the hourly
//! recheck, with the OAuth application it came from.

use app::models::User;
use laravel::auth::social::{self, Provider};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

fn codeberg() -> Application {
    app::testing::configure()
        .with_env("FORGEJO_CLIENT_ID", "sign-in-id")
        .with_env("FORGEJO_CLIENT_SECRET", "sign-in-secret")
        .create()
}

async fn acme_with_web() -> laravel::Result<i64> {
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
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'forgejo', 'https://codeberg.org/acme/web', '9', 'bot', \
           now(), now())"
    )
    .insert()
    .await?;
    Ok(org)
}

/// Ada on Codeberg, as social login hands her over: with a refresh token, as Codeberg issues one.
fn ada() -> social::User {
    social::User {
        provider: Provider::from("forgejo"),
        id: "2002".into(),
        name: Some("Ada".into()),
        nickname: Some("ada".into()),
        email: None,
        avatar: None,
        token: social::Token {
            access: "ada-access".into(),
            refresh: Some("refresh-1".into()),
            expires_at: None,
            scopes: Vec::new(),
        },
        raw: json!({ "id": 2002, "login": "ada" }),
    }
}

#[laravel::test(app = codeberg)]
async fn a_codeberg_sign_in_follows_its_repositories_and_stores_the_refresh_token(
    app: Application,
) -> laravel::Result<()> {
    let org = acme_with_web().await?;
    let _codeberg = client::fake()
        .with(
            "codeberg.org/api/v1/user/emails*",
            json!([{ "email": "ada@example.com", "verified": true, "primary": true },
                   { "email": "old@example.com", "verified": false, "primary": false }]),
        )
        .with(
            "codeberg.org/api/v1/user/repos*",
            json!([{ "id": 9, "html_url": "https://codeberg.org/acme/web",
                     "permissions": { "admin": true, "push": true, "pull": true } }]),
        )
        .prevent_stray_requests();
    let _social = social::fake().with(Provider::from("forgejo"), ada());
    app.get("/auth/forgejo/callback").await.assert_redirect();
    let user = User::first_where(User::email.eq("ada@example.com")).await?.expect("an account");
    let user_id = user.id;
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
            .scalar()
            .await?;
    assert_eq!(role.as_deref(), Some("admin"));
    let row =
        db::query!("SELECT site, refresh_token_enc FROM identities WHERE user_id = {user_id} AND forge = 'forgejo'")
            .select_one()
            .await?
            .expect("an identity");
    assert_eq!(row.try_get::<String>("site")?, "", "Codeberg's addresses are trusted like gitlab.com's");
    let sealed: String = row.try_get("refresh_token_enc")?;
    assert!(!sealed.contains("refresh-1"), "sealed");
    let stored = laravel::crypt::decrypt_string(&sealed).unwrap_or_default();
    assert!(stored.contains("refresh-1") && stored.contains("\"instance\":null"), "{stored}");
    Ok(())
}

#[laravel::test(app = codeberg)]
async fn the_sign_in_page_offers_codeberg(app: Application) -> laravel::Result<()> {
    let page = app.get("/login").await;
    page.assert_ok();
    assert!(page.text().contains("Sign in with Codeberg") && page.text().contains("/auth/forgejo"));
    app.get("/auth/providers").await.assert_ok().assert_json_path("forges", json!(["forgejo"]));
    Ok(())
}

async fn grace_admin() -> laravel::Result<User> {
    let grace =
        create!(User { pid: laravel::str::uuid7(), name: "Grace", email: "grace@example.com", staff: false }).await?;
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let id = grace.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {id}, 'admin', 'created', now(), now())"
    )
    .insert()
    .await?;
    User::find_or_fail(id).await
}

/// An organization adds its own Forgejo; people sign in there with the OAuth code flow and PKCE, asking only to read;
/// the identity names the server, and the refresh token names the application it came from.
#[laravel::test]
async fn someone_signs_in_with_an_organizations_forgejo(app: Application) -> laravel::Result<()> {
    let grace = grace_admin().await?;
    let add = |forge: &str| json!({ "base_url": "https://git.example.com", "client_id": "app-id", "client_secret": "app-secret", "forge": forge });
    let added = app
        .post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .json(add("forgejo"))
        .await;
    added.assert_ok();
    let listed = added.json()["gitlab_instances"][0].clone();
    assert_eq!(listed["forge"], "forgejo");
    let id = listed["id"].as_str().unwrap_or_default().to_string();
    assert_eq!(listed["sign_in_url"], format!("/auth/forgejo-{id}"));
    // The same server again as a GitLab: refused, it's a Forgejo here
    app.post("/api/ui/orgs/acme/gitlab-instances")
        .acting_as(&grace)
        .header("sec-fetch-site", "same-origin")
        .json(add("gitlab"))
        .await
        .assert_status(422);
    app.get(format!("/auth/gitlab-{id}")).await.assert_status(404);

    let start = app.get(format!("/auth/forgejo-{id}")).await;
    let location = start.assert_redirect().header("location").unwrap_or_default().to_string();
    assert!(location.starts_with("https://git.example.com/login/oauth/authorize?"), "{location}");
    assert!(location.contains("scope=read%3Auser+read%3Arepository"), "{location}");
    let state = url::Url::parse(&location)
        .ok()
        .and_then(|u| u.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()))
        .unwrap_or_default();
    let api = client::fake()
        .with(
            "git.example.com/login/oauth/access_token",
            json!({ "access_token": "a1", "refresh_token": "r1", "token_type": "bearer" }),
        )
        .with("git.example.com/api/v1/user", json!({ "id": 77, "login": "ada", "full_name": "Ada Lovelace" }))
        .with("git.example.com/api/v1/user/emails*", json!([{ "email": "ada@example.com", "verified": true }]))
        .with("git.example.com/api/v1/user/repos*", json!([]));
    app.get(format!("/auth/forgejo-{id}/callback?code=c0de&state={state}"))
        .with_cookies_from(&start)
        .await
        .assert_redirect();
    let exchange = api.sent().into_iter().find(|r| r.url().ends_with("/login/oauth/access_token")).expect("exchanged");
    let form = String::from_utf8_lossy(exchange.body()).into_owned();
    assert!(form.contains("code_verifier=") && form.contains("client_secret=app-secret"), "{form}");
    let row = db::query!("SELECT site, refresh_token_enc FROM identities WHERE forge = 'forgejo'")
        .select_one()
        .await?
        .expect("an identity");
    assert_eq!(row.try_get::<String>("site")?, "https://git.example.com");
    let stored = laravel::crypt::decrypt_string(&row.try_get::<String>("refresh_token_enc")?).unwrap_or_default();
    assert!(stored.contains(&id) && stored.contains("r1"), "{stored}");
    Ok(())
}
