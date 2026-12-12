//! Signing in with GitHub (Laravel's social login and GitHub's API, both faked): a new person gets an account and
//! its identity, a returning one is found by their GitHub ID, an existing account by a verified email, and with
//! sign-ups closed a new person goes on the waitlist instead.

use app::models::User;
use laravel::auth::social::{self, Provider};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

/// GitHub's API as a sign-in reads it: one verified address and one repository the person can push to.
fn github() -> client::HttpFake {
    client::fake()
        .with(
            "api.github.com/user/emails*",
            json!([
                { "email": "Ada@Example.com", "primary": true, "verified": true },
                { "email": "old@example.com", "primary": false, "verified": false },
            ]),
        )
        .with(
            "api.github.com/user/installations/*/repositories*",
            json!({ "repositories": [
            { "id": 9, "full_name": "acme/web", "permissions": { "admin": false, "push": true, "pull": true } },
        ] }),
        )
        .with("api.github.com/user/installations*", json!({ "installations": [{ "id": 1 }] }))
}

fn ada() -> social::FakeUser {
    social::User::fake("gh-1").name("Ada Lovelace").raw(json!({ "login": "ada" })).verified_email("ada@example.com")
}

/// How the team's sign-up email says this account signed up (sc-12727).
async fn signup_via_of(email: &str) -> laravel::Result<Option<String>> {
    Ok(db::query!("SELECT signup_via FROM users WHERE email = {email}").scalar().await?)
}

async fn identities_of(user_id: i64) -> laravel::Result<i64> {
    Ok(db::query!("SELECT count(*) FROM identities WHERE user_id = {user_id}").scalar::<i64>().await?.unwrap_or(0))
}

#[laravel::test]
async fn a_new_person_gets_an_account_and_returns_where_they_started(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());

    let start = app.get("/auth/github?return_to=/acme/web/builds/3").await;
    start.assert_redirect();
    let done = app.get("/auth/github/callback").with_cookies_from(&start).await;
    done.assert_redirect_to("/acme/web/builds/3");
    // The site's hint: plain, so its script can read it
    done.assert_cookie("vci_signed_in", "1");

    let user = User::first_where(User::email.eq("ada@example.com")).await?.expect("an account");
    assert_eq!(user.name, "Ada Lovelace");
    assert!(user.email_verified_at.is_some());
    assert_eq!(identities_of(user.id).await?, 1);
    assert_eq!(signup_via_of("ada@example.com").await?.as_deref(), Some("GitHub"));
    app.get("/auth/session")
        .with_cookies_from(&done)
        .await
        .assert_ok()
        .assert_json_path("signed_in", true)
        .assert_json_path("name", "Ada Lovelace");
    // The session is a row in Postgres (SESSION_DRIVER=database, as in production), under the user's pid
    let pid = user.pid;
    let sessions: i64 = db::query!("SELECT count(*) FROM sessions WHERE user_id = {pid}").scalar().await?.unwrap_or(0);
    assert_eq!(sessions, 1);

    // Again: the same account, found by the GitHub ID
    let again = app.get("/auth/github/callback").await;
    again.assert_redirect_to("/");
    assert_eq!(User::query().count().await?, 1);
    // A returning sign-in never rewrites how they signed up, even through an MCP client
    let mcp = app.get("/auth/github?return_to=%2Foauth%2Fauthorize%3Fclient_id%3Dclaude").await;
    app.get("/auth/github/callback").with_cookies_from(&mcp).await.assert_redirect();
    assert_eq!(signup_via_of("ada@example.com").await?.as_deref(), Some("GitHub"));
    Ok(())
}

/// The team's email says when an MCP client's authorization brought someone new.
#[laravel::test]
async fn a_sign_up_from_an_mcp_client_says_so(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let start = app.get("/auth/github?return_to=%2Foauth%2Fauthorize%3Fclient_id%3Dclaude").await;
    app.get("/auth/github/callback").with_cookies_from(&start).await.assert_redirect();
    assert_eq!(signup_via_of("ada@example.com").await?.as_deref(), Some("GitHub, from an MCP client's sign-in"));
    Ok(())
}

#[laravel::test]
async fn an_existing_account_is_found_by_a_verified_email(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let existing =
        create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;

    app.get("/auth/github/callback").await.assert_redirect_to("/");
    assert_eq!(User::query().count().await?, 1, "no second account");
    assert_eq!(identities_of(existing.id).await?, 1, "the GitHub account is linked to it");
    Ok(())
}

#[laravel::test]
async fn an_unsafe_return_address_is_ignored(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let long = format!("/{}", "a".repeat(4000));
    for to in
        ["//evil.example/x", "/%09/evil.example", "/%0a/evil.example", "/%0d/evil.example", "/%5C/evil.example", &long]
            .into_iter()
            // Not pages: JSON endpoints, the sign-in itself, the OAuth server's token endpoint and the MCP server
            .chain(["/api/ui/me", "/%2561pi/ui/me", "/auth/github", "/oauth/token", "/mcp", "/webhooks/github"])
    {
        let start = app.get(format!("/auth/github?return_to={to}")).await;
        app.get("/auth/github/callback").with_cookies_from(&start).await.assert_redirect_to("/");
    }
    Ok(())
}

#[laravel::test]
async fn an_unknown_forge_is_not_found(app: Application) -> laravel::Result<()> {
    app.get("/auth/bitbucket").await.assert_status(404);
    Ok(())
}

fn closed() -> Application {
    app::testing::configure().with_env("VISUALCI_WAITLIST", "true").create()
}

#[laravel::test(app = closed)]
async fn with_sign_ups_closed_someone_new_goes_on_the_waitlist(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let r = app.get("/auth/github/callback").await;
    r.assert_ok().assert_see("VisualCI opens in about 48 hours").assert_see("We'll email you at ada@example.com.");
    assert!(User::first_where(User::email.eq("ada@example.com")).await?.is_none(), "no account");
    let rows = db::query!("SELECT login, email, source FROM waitlist").select().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].try_get::<String>("login")?, "ada");
    assert_eq!(rows[0].try_get::<String>("source")?, "web");
    app.get("/auth/session").with_cookies_from(&r).await.assert_json_path("signed_in", false);

    Ok(())
}

#[laravel::test(app = closed)]
async fn with_sign_ups_closed_someone_with_an_account_still_signs_in(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let existing =
        create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;

    app.get("/auth/github/callback").await.assert_redirect_to("/");
    assert_eq!(identities_of(existing.id).await?, 1);
    assert_eq!(db::query!("SELECT count(*) FROM waitlist").scalar::<i64>().await?, Some(0));
    Ok(())
}

#[laravel::test]
async fn signing_out_from_another_site_is_refused(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let signed_in = app.get("/auth/github/callback").await;
    // A form on another site posting to /auth/logout: no same-origin Sec-Fetch-Site and no CSRF token
    app.post("/auth/logout")
        .with_cookies_from(&signed_in)
        .header("sec-fetch-site", "cross-site")
        .header("content-type", "application/x-www-form-urlencoded")
        .await
        .assert_status(419);
    app.get("/auth/session").with_cookies_from(&signed_in).await.assert_json_path("signed_in", true);
    // From the app itself it works
    app.post("/auth/logout").with_cookies_from(&signed_in).header("sec-fetch-site", "same-origin").await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn gitlab_sign_in_reads_a_confirmed_address_and_the_projects(app: Application) -> laravel::Result<()> {
    let _gitlab = client::fake().with(
        "gitlab.com/api/v4/projects*",
        json!([
            { "id": 5, "web_url": "https://gitlab.com/acme/web", "permissions": { "project_access": { "access_level": 30 } } },
            { "id": 6, "web_url": "https://gitlab.com/acme/guest", "permissions": { "project_access": { "access_level": 10 } } },
        ]),
    );
    let _social = social::fake().with(
        "gitlab",
        social::User::fake("gl-7").name("Grace Hopper").raw(json!({
            "username": "grace", "email": "Grace@Example.com", "confirmed_at": "2020-01-01T00:00:00Z",
        })),
    );
    app.get("/auth/gitlab/callback").await.assert_redirect_to("/");
    let user = User::first_where(User::email.eq("grace@example.com")).await?.expect("an account");
    let user_id = user.id;
    let login: Option<String> =
        db::query!("SELECT login FROM identities WHERE forge = 'gitlab' AND user_id = {user_id}").scalar().await?;
    assert_eq!(login.as_deref(), Some("grace"));
    assert_eq!(signup_via_of("grace@example.com").await?.as_deref(), Some("GitLab"));
    Ok(())
}

#[laravel::test]
async fn an_unconfirmed_gitlab_address_matches_no_account(app: Application) -> laravel::Result<()> {
    let _gitlab = client::fake().with("gitlab.com/api/v4/projects*", json!([]));
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let _social = social::fake().with(
        "gitlab",
        social::User::fake("gl-8").name("Not Ada").raw(json!({ "username": "notada", "email": "ada@example.com" })),
    );
    app.get("/auth/gitlab/callback").await.assert_redirect_to("/");
    let ada_id = ada.id;
    let linked: Option<i64> = db::query!("SELECT count(*) FROM identities WHERE user_id = {ada_id}").scalar().await?;
    assert_eq!(linked, Some(0), "an address GitLab hasn't confirmed never signs in as its owner");
    Ok(())
}

/// Linking GitLab from the account page adds the identity to the signed-in account and comes back to that page (10
/// Dec 2026: the return address it sent was dropped, and linking ended on the app's front page).
#[laravel::test]
async fn linking_gitlab_adds_it_to_the_account_and_comes_back_to_the_page(app: Application) -> laravel::Result<()> {
    let _forges = github().with("gitlab.com/api/v4/projects*", json!([]));
    let _social = social::fake().with(Provider::GITHUB, ada()).with(
        "gitlab",
        social::User::fake("gl-10").name("Ada").raw(json!({
            "username": "ada-gl", "email": "ada.other@example.com", "confirmed_at": "2020-01-01T00:00:00Z",
        })),
    );
    let signed_in = app.get("/auth/github/callback").await;
    let ada_id = User::first_where(User::email.eq("ada@example.com")).await?.expect("an account").id;

    let link =
        app.post("/auth/gitlab/link").with_cookies_from(&signed_in).json(json!({ "return_to": "/account" })).await;
    link.assert_ok();
    app.get("/auth/gitlab/callback").with_cookies_from(&link).await.assert_redirect_to("/account");
    let login: Option<String> =
        db::query!("SELECT login FROM identities WHERE forge = 'gitlab' AND user_id = {ada_id}").scalar().await?;
    assert_eq!(login.as_deref(), Some("ada-gl"), "the GitLab account is Ada's, though its address isn't hers");

    // Another site's address is never one to come back to
    let link =
        app.post("/auth/gitlab/link").with_cookies_from(&signed_in).json(json!({ "return_to": "//evil.com" })).await;
    app.get("/auth/gitlab/callback").with_cookies_from(&link).await.assert_redirect_to("/");
    Ok(())
}

fn self_managed() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_URL", "https://gitlab.example.com").create()
}

#[laravel::test(app = self_managed)]
async fn a_self_managed_gitlabs_addresses_match_no_account(app: Application) -> laravel::Result<()> {
    let _gitlab = client::fake().with("gitlab.example.com/api/v4/projects*", json!([]));
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let _social = social::fake().with(
        "gitlab",
        social::User::fake("gl-9").name("Not Ada").raw(json!({
            "username": "notada", "email": "ada@example.com", "confirmed_at": "2020-01-01T00:00:00Z",
        })),
    );
    app.get("/auth/gitlab/callback").await.assert_redirect_to("/");
    let ada_id = ada.id;
    let linked: Option<i64> = db::query!("SELECT count(*) FROM identities WHERE user_id = {ada_id}").scalar().await?;
    assert_eq!(linked, Some(0), "its admins can set any address");
    let site: Option<String> = db::query!("SELECT site FROM identities WHERE forge_user_id = 'gl-9'").scalar().await?;
    assert_eq!(site.as_deref(), Some("https://gitlab.example.com"));
    let how: Option<String> = db::query!(
        "SELECT u.signup_via FROM users u JOIN identities i ON i.user_id = u.id WHERE i.forge_user_id = 'gl-9'"
    )
    .scalar()
    .await?;
    assert_eq!(how.as_deref(), Some("GitLab at https://gitlab.example.com"));
    Ok(())
}

#[laravel::test]
async fn an_mcp_client_finds_the_oauth_server_and_its_consent_page_asks_for_sign_in(app: Application) {
    app.get("/.well-known/oauth-authorization-server")
        .await
        .assert_ok()
        .assert_json_path("authorization_endpoint", "https://app.visualci.test/oauth/authorize");
    let page = app.get("/oauth/authorize?client_id=x&response_type=code").header("accept", "text/html").await;
    page.assert_redirect_to("/login");
    app.get("/login").with_cookies_from(&page).await.assert_ok().assert_see("Sign in with GitHub");
}

fn with_site() -> Application {
    app::testing::configure().with_env("VISUALCI_SITE_URL", "https://visualci.test").create()
}

#[laravel::test(app = with_site)]
async fn the_session_answers_cors_for_the_site_alone(app: Application) {
    let site = app.get("/auth/session").header("origin", "https://visualci.test").await;
    site.assert_ok().assert_header("access-control-allow-origin", "https://visualci.test");
    site.assert_header("access-control-allow-credentials", "true");
    let outside = app.get("/auth/session").header("origin", "https://evil.example").await;
    outside.assert_ok().assert_header_missing("access-control-allow-origin");
}

fn with_github() -> Application {
    app::testing::configure().with_envs([("GITHUB_CLIENT_ID", "id"), ("GITHUB_CLIENT_SECRET", "secret")]).create()
}

#[laravel::test(app = with_github)]
async fn providers_are_the_configured_forges(app: Application) {
    app.get("/auth/providers").await.assert_ok().assert_json(json!({ "forges": ["github"], "dev_login": false }));
}

fn with_site_and_app() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_SITE_URL", "https://visualci.test"), ("VISUALCI_APP_URL", "https://app.visualci.test")])
        .create()
}

#[laravel::test(app = with_site_and_app)]
async fn the_sites_hint_follows_the_session(app: Application) -> laravel::Result<()> {
    // A hint left over from a session that has gone is cleared; no hint and no session sends none.
    app.get("/auth/session").cookie("vci_signed_in", "1").await.assert_ok().assert_cookie_expired("vci_signed_in");
    app.get("/auth/session").await.assert_ok().assert_cookie_missing("vci_signed_in");
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let renewed = app.get("/auth/session").acting_as(&ada).await;
    renewed.assert_ok().assert_cookie("vci_signed_in", "1");
    assert!(
        renewed
            .headers()
            .get_all("set-cookie")
            .iter()
            .any(|v| v.to_str().unwrap_or("").contains("Domain=visualci.test")),
        "shared with the site's domain"
    );
    app.post("/auth/logout")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok()
        .assert_cookie_expired("vci_signed_in");
    Ok(())
}

fn with_github_id_only() -> Application {
    app::testing::configure().with_envs([("GITHUB_CLIENT_ID", "id"), ("GITLAB_CLIENT_ID", "id")]).create()
}

#[laravel::test(app = with_github_id_only)]
async fn a_forge_without_its_secret_is_not_offered(app: Application) {
    app.get("/auth/providers").await.assert_ok().assert_json(json!({ "forges": [], "dev_login": false }));
    app.get("/login").await.assert_ok().assert_dont_see("GitLab");
}

fn dev_login() -> Application {
    app::testing::configure().with_env("VISUALCI_DEV_LOGIN", "true").create()
}

/// The development sign-in, for local work and CI's screenshots: signs in by email (making the account), posted
/// without a browser's same-origin header; the providers say it's there. Off unless VISUALCI_DEV_LOGIN is set.
#[laravel::test(app = dev_login)]
async fn the_development_sign_in_signs_in_by_email(app: Application) -> laravel::Result<()> {
    app.get("/auth/providers").await.assert_ok().assert_json_path("dev_login", true);
    let signed_in = app.post("/auth/dev-login").json(json!({ "email": "Owner@VisualCI.test" })).await;
    signed_in.assert_ok().assert_json_path("ok", true);
    let user = User::first_where(User::email.eq("owner@visualci.test")).await?.expect("the account made");
    assert!(user.email_verified_at.is_some());
    app.get("/api/ui/me").acting_as(&user).await.assert_ok();
    app.post("/auth/dev-login").json(json!({ "email": "not an email" })).await.assert_status(422);
    Ok(())
}

#[laravel::test]
async fn the_development_sign_in_is_off_without_its_flag(app: Application) -> laravel::Result<()> {
    app.get("/auth/providers").await.assert_ok().assert_json_path("dev_login", false);
    // No such route: only the sign-in start, GET /auth/{forge}, matches the path
    app.post("/auth/dev-login").json(json!({ "email": "owner@visualci.test" })).await.assert_status(405);
    assert_eq!(User::query().count().await?, 0);
    Ok(())
}

fn four_hosts() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_SITE_URL", "https://visualci.test"),
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
            ("VISUALCI_API_URL", "https://api.visualci.test"),
            ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
        ])
        .create()
}

/// With the four hosts, as production runs: the site's "Sign in with GitHub" goes to the app's sign-in, and the
/// person lands on the app's `/` (their organizations), never back on the site (3 Dec 2026: the app's `/` looked for a
/// session cookie by a name the framework doesn't use, so every signed-in visit bounced to the landing page).
#[laravel::test(app = four_hosts)]
async fn signing_in_from_the_site_lands_in_the_app(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let host = "app.visualci.test";

    let start = app.get("/auth/github").header("host", host).await;
    start.assert_redirect();
    let done = app.get("/auth/github/callback").header("host", host).with_cookies_from(&start).await;
    done.assert_redirect_to("/");
    // The app's front page, signed in: the app itself, not the landing page
    let front = app.get("/").header("host", host).with_cookies_from(&done).await;
    front.assert_ok();
    assert!(front.headers().get("location").is_none(), "no redirect to the site");
    app.get("/auth/session").header("host", host).with_cookies_from(&done).await.assert_json_path("signed_in", true);
    // Signed out, the app's front page is the sign-in page
    app.get("/").header("host", host).await.assert_redirect_to("/login");
    Ok(())
}

/// After signing out (the app then goes to the site itself), the app's `/` is the sign-in page: it reads the session,
/// and signing out leaves a new, signed-out one behind, so the cookie being there means nothing (3 Dec 2026: "Sign
/// out" showed the landing page at app.visualci.com).
#[laravel::test(app = four_hosts)]
async fn after_signing_out_the_apps_front_page_signs_in(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let host = "app.visualci.test";

    let done = app.get("/auth/github/callback").header("host", host).await;
    app.get("/").header("host", host).with_cookies_from(&done).await.assert_ok();
    let out = app
        .post("/auth/logout")
        .header("host", host)
        .header("sec-fetch-site", "same-origin")
        .with_cookies_from(&done)
        .await;
    out.assert_ok();
    // The browser keeps the session cookie the sign-out answered with
    let front = app.get("/").header("host", host).with_cookies_from(&done).with_cookies_from(&out).await;
    front.assert_status(307);
    front.assert_redirect_to("/login");
    app.get("/auth/session")
        .header("host", host)
        .with_cookies_from(&done)
        .with_cookies_from(&out)
        .await
        .assert_json_path("signed_in", false);
    Ok(())
}

/// A signed-out request the app's page made to its API never becomes the page sign-in returns to: signing in from the
/// site lands on the app's `/` (3 Dec 2026: the page's `GET /api/ui/me`, sent without asking for JSON, was redirected
/// to sign in and remembered, and signing in from the site then landed on its JSON).
#[laravel::test(app = four_hosts)]
async fn signing_in_never_returns_to_an_api_path(app: Application) -> laravel::Result<()> {
    let _github = github();
    let _social = social::fake().with(Provider::GITHUB, ada());
    let host = "app.visualci.test";

    // As the page's client asked before it sent Accept: a browser-looking request, which Laravel redirects to sign in
    let me = app.get("/api/ui/me").header("host", host).header("accept", "text/html").await;
    let start = app.get("/auth/github").header("host", host).with_cookies_from(&me).await;
    start.assert_redirect();
    let done =
        app.get("/auth/github/callback").header("host", host).with_cookies_from(&me).with_cookies_from(&start).await;
    done.assert_redirect_to("/");
    app.get("/").header("host", host).with_cookies_from(&done).await.assert_ok();
    Ok(())
}
