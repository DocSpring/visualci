//! Signing in with Codeberg, or with a Forgejo an organization added (sc-8518): memberships follow the repositories
//! the person can reach, only their verified addresses count, and their refresh token is stored sealed for the hourly
//! recheck, with the OAuth application it came from.

use laravel::auth::social::{self, Provider};

use super::*;

async fn acme_with_web() -> laravel::Result<i64> {
    let org = fixtures::organization("acme").await?;
    link_to_codeberg(fixtures::project(&org, "web").await?.id).await?;
    Ok(org.id)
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

/// The callback reads who they are and their addresses, then a queued job (inline here) trades the stored refresh
/// token for a new one and lists their repositories, so their memberships follow.
#[laravel::test(app = forgejo)]
async fn a_codeberg_sign_in_follows_its_repositories_and_stores_the_refresh_token(
    app: Application,
) -> laravel::Result<()> {
    let org = acme_with_web().await?;
    let _codeberg = client::fake()
        .with(
            "codeberg.org/login/oauth/access_token*",
            json!({ "access_token": "ada-access-2", "refresh_token": "refresh-2" }),
        )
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
    let how: Option<String> = db::query!("SELECT signup_via FROM users WHERE id = {user_id}").scalar().await?;
    assert_eq!(how.as_deref(), Some("Codeberg"), "the team's sign-up email names the forge (sc-12727)");
    let sealed: String = row.try_get("refresh_token_enc")?;
    assert!(!sealed.contains("refresh-2"), "sealed");
    let stored = laravel::crypt::decrypt_string(&sealed).unwrap_or_default();
    // The sign-in's refresh token, already traded by the listing for the next
    assert!(stored.contains("refresh-2") && stored.contains("\"instance\":null"), "{stored}");
    Ok(())
}

/// The callback answers after the code exchange, `/user` and `/user/emails`: their repositories are listed by a queued
/// job (11 Dec 2026: listing them in the callback, the first production sign-in took 6.2 s).
#[laravel::test(app = forgejo)]
async fn a_codeberg_sign_in_answers_before_listing_repositories(app: Application) -> laravel::Result<()> {
    let jobs = laravel::queue::fake();
    let codeberg = client::fake()
        .with("codeberg.org/api/v1/user/emails*", json!([{ "email": "ada@example.com", "verified": true }]))
        .prevent_stray_requests();
    let _social = social::fake().with(Provider::from("forgejo"), ada());
    app.get("/auth/forgejo/callback").await.assert_redirect();
    let urls: Vec<String> = codeberg.sent().iter().map(|r| r.url().to_string()).collect();
    assert!(urls.len() == 1 && urls[0].contains("/user/emails"), "{urls:?}");
    jobs.assert_pushed_times::<app::forge::forgejo_access::SyncForgejoAccess>(1);
    Ok(())
}

/// A callback whose state this session didn't start (a second click on Codeberg's Authorize, a reload) starts the
/// sign-in again, back to the same page, rather than ending on "expired". A second one in a row gets the error, so a
/// browser that drops the session cookie can't loop.
#[laravel::test(app = forgejo)]
async fn a_used_codeberg_callback_starts_the_sign_in_again(app: Application) -> laravel::Result<()> {
    let start = app.get("/auth/forgejo?return_to=/acme").await;
    let again = app.get("/auth/forgejo/callback?code=used&state=used").with_cookies_from(&start).await;
    again.assert_redirect_to("/auth/forgejo?return_to=%2Facme");
    app.get("/auth/forgejo/callback?code=used&state=used").with_cookies_from(&again).await.assert_status(403);
    Ok(())
}

/// The restart goes back to the page this session's sign-in started from, never to a `return_to` in the callback's
/// query, and an address off the site was never stored.
#[laravel::test(app = forgejo)]
async fn a_restarted_sign_in_returns_only_where_the_session_says(app: Application) -> laravel::Result<()> {
    let start = app.get("/auth/forgejo?return_to=/acme").await;
    app.get("/auth/forgejo/callback?code=used&state=used&return_to=https://evil.example/x")
        .with_cookies_from(&start)
        .await
        .assert_redirect_to("/auth/forgejo?return_to=%2Facme");
    let offsite = app.get("/auth/forgejo?return_to=https://evil.example/x").await;
    app.get("/auth/forgejo/callback?code=used&state=used")
        .with_cookies_from(&offsite)
        .await
        .assert_redirect_to("/auth/forgejo");
    Ok(())
}

/// A Codeberg sign-up's own organization is named after their login, with the next number when the slug is taken or
/// reserved (11 Dec 2026: Codeberg's `visualci` bot got `/me`, `visualci` being a reserved path).
#[laravel::test(app = forgejo)]
async fn a_codeberg_sign_up_names_its_organization_after_the_login(app: Application) -> laravel::Result<()> {
    let _jobs = laravel::queue::fake();
    // Ada, then someone else whose login is also ada (taken), then the bot's `visualci` (reserved)
    for (id, login, email) in [
        ("2002", "ada", "ada@example.com"),
        ("2003", "ada", "grace@example.com"),
        ("2004", "visualci", "bot@example.com"),
    ] {
        let _codeberg = client::fake()
            .with("codeberg.org/api/v1/user/emails*", json!([{ "email": email, "verified": true }]))
            .prevent_stray_requests();
        let person = social::User { id: id.into(), raw: json!({ "id": id, "login": login }), ..ada() };
        let _social = social::fake().with(Provider::from("forgejo"), person);
        app.get("/auth/forgejo/callback").await.assert_redirect();
    }
    let slugs: Vec<String> = db::query!(
        "SELECT o.slug FROM organizations o JOIN users u ON u.personal_organization_id = o.id ORDER BY u.id"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get::<String>("slug"))
    .collect::<laravel::Result<_>>()?;
    assert_eq!(slugs, ["ada", "ada-2", "visualci-2"], "the next number, never `me`");
    Ok(())
}

#[laravel::test(app = forgejo)]
async fn the_sign_in_page_offers_codeberg(app: Application) -> laravel::Result<()> {
    let page = app.get("/login").await;
    page.assert_ok();
    assert!(page.text().contains("Sign in with Codeberg") && page.text().contains("/auth/forgejo"));
    app.get("/auth/providers").await.assert_ok().assert_json_path("forges", json!(["forgejo"]));
    Ok(())
}

/// Codeberg's sign-in isn't offered unless `VISUALCI_FORGEJO_SIGN_IN` is on (12 Dec 2026: GitHub and GitLab, other
/// forges only on request): no button on the sign-in page or the site's, and a Codeberg-only person's checklist starts
/// with the GitHub App, with no `forgejo_url` for agents. `/auth/forgejo` still works for someone who has a Codeberg
/// sign-in already.
#[laravel::test(app = forgejo_unoffered)]
async fn codeberg_sign_in_is_not_offered_unless_turned_on(app: Application) -> laravel::Result<()> {
    let page = app.get("/login").await;
    page.assert_ok();
    assert!(!page.text().contains("Codeberg") && !page.text().contains("/auth/forgejo"), "{}", page.text());
    app.get("/auth/providers").await.assert_ok().assert_json_path("forges", json!([]));
    app.get("/auth/forgejo").await.assert_redirect();

    let joan = person("Joan", "joan@example.com").await?;
    let joan_id = joan.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({joan_id}, 'forgejo', '', '3001', 'joan', now(), now())"
    )
    .insert()
    .await?;
    let org = fixtures::organization("nebula").await?;
    fixtures::member(&org, &joan, "admin").await?;
    let setup = app::auth::setup::for_agents(org.id, Some(joan.pid)).await?;
    assert_eq!(setup["next"], "install_github_app", "{setup}");
    assert!(setup.get("forgejo_url").is_none(), "{setup}");
    Ok(())
}

async fn grace_admin() -> laravel::Result<User> {
    let grace = person("Grace", "grace@example.com").await?;
    fixtures::member(&fixtures::organization("acme").await?, &grace, "admin").await?;
    Ok(grace)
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
