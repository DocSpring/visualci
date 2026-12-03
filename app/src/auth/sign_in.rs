//! Signing in with a forge, ported from today's server (sc-8900, the auth side), at the same URLs so the web app's
//! links keep working: `GET /auth/{forge}?return_to=…` starts it, `GET /auth/{forge}/callback` finishes it,
//! `POST /auth/logout` ends the session.
//!
//! The callback finds the person by their forge identity, else (when they asked to link it) the signed-in user, else
//! an account with one of their verified email addresses, else makes an account: or, with sign-ups closed
//! (`VISUALCI_WAITLIST=true`), puts them on the waitlist and shows one line instead. A new account fires
//! [`SignedUp`] (the domain side gives it its own organization); every sign-in fires [`SignedIn`] with the
//! repositories the forge says they can reach, for their memberships.

use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::config::app::Environment;
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::session::Session;

use crate::forge::{self, ForgeKind, Identity, Permission, Repository};
use crate::models::User;

/// Someone signed up: a new account. The domain side gives it its own organization and project.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct SignedUp {
    pub user_id: i64,
    /// `web`, or `mcp: <client id>` when the sign-in came from an MCP client's authorization.
    pub via: String,
}

/// Someone signed in, with what the forge says they can reach: their memberships follow it.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct SignedIn {
    pub user_id: i64,
    pub forge: ForgeKind,
    pub site: String,
    pub repositories: Vec<(Repository, Permission)>,
}

const RETURN_TO: &str = "auth.return_to";
const LINKING: &str = "auth.linking";

#[laravel::query]
pub struct StartQuery {
    return_to: Option<String>,
}

fn provider(forge: &str) -> laravel::Result<Provider> {
    match ForgeKind::parse(forge) {
        Some(ForgeKind::Github) => Ok(Provider::GITHUB),
        Some(ForgeKind::Gitlab) => Ok(Provider::from("gitlab")),
        None => Err(laravel::abort(404)),
    }
}

/// A path on this site to return to, never another site's URL.
fn safe_return(to: &str) -> Option<String> {
    // Control characters are refused: browsers strip a tab or newline from a Location, so `/\t/evil.com` would
    // become `//evil.com`, another site.
    (to.starts_with('/')
        && !to.starts_with("//")
        && !to.contains('\\')
        && to.len() <= 4000
        && !to.chars().any(char::is_control)
        && is_page(to))
    .then(|| to.to_string())
}

/// Whether a path is a page a person lands on, not an endpoint that answers JSON or does something: the API, the
/// sign-in routes themselves, the OAuth server's token endpoints and the MCP server. The consent page
/// (`/oauth/authorize`) is a page. (3 Dec 2026: the app's signed-out `GET /api/ui/me` was remembered as the page to
/// return to, and signing in landed on its JSON.)
fn is_page(to: &str) -> bool {
    // Judged as the router reads it: `/%61pi/ui/me` and `//api` are the API too
    let path = crate::http::hosts::normalized(to.split(['?', '#']).next().unwrap_or_default());
    let under = |prefix: &str| path == prefix || path.starts_with(&format!("{prefix}/"));
    !(under("/api")
        || under("/auth")
        || under("/mcp")
        || under("/webhooks")
        || under("/internal")
        || (under("/oauth") && !under("/oauth/authorize"))
        || path.starts_with("/.well-known"))
}

/// The page Laravel's `Authenticate` remembered (`url.intended`, the full URL of the page that sent a guest to sign
/// in) as a path on this app, if it's one a person should land on.
fn intended_page(url: &str, hosts: &crate::http::hosts::HostUrls) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    // Configured hosts: only the app's own pages. Without them one origin serves everything, and the URL is the
    // request's own.
    if let Some(app) = hosts.app.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        let app = url::Url::parse(app).ok()?;
        if parsed.host_str() != app.host_str() {
            return None;
        }
    }
    let mut path = parsed.path().to_string();
    if let Some(query) = parsed.query() {
        path = format!("{path}?{query}");
    }
    safe_return(&path)
}

/// `GET /login`: where a page that needs a signed-in person (an MCP client's consent page) sends someone who isn't,
/// and where they come back from afterwards (sign-in returns to the page they were sent from). One line per forge.
#[laravel::auth::page(login)]
pub async fn login_page(apps: laravel::config::Section<ForgeApps>) -> laravel::http::Response {
    let forges = apps.forges();
    let gitlab =
        if forges.contains(&"gitlab") { "<p><a href=\"/auth/gitlab\">Sign in with GitLab</a></p>" } else { "" };
    let head = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
                content=\"width=device-width, initial-scale=1\"><title>Sign in · VisualCI</title><style>body{font:16px/1.5 \
                system-ui,sans-serif;margin:0;min-height:100vh;display:grid;place-items:center;padding:16px;color:#1a1a1a;\
                background:#fff}@media (prefers-color-scheme:dark){body{color:#eee;background:#111}a{color:#9cf}}\
                p{margin:0 0 8px}</style></head><body><main><p><a href=\"/auth/github\">Sign in with GitHub</a></p>";
    let page = format!("{head}{gitlab}</main></body></html>");
    laravel::http::Response::new(laravel::view::Html::raw(page))
}

/// `GET /auth/{forge}`: off to the forge.
pub async fn start(
    Params(forge): Params<String>,
    Query(q): Query<StartQuery>,
    session: Session,
) -> laravel::Result<Redirect> {
    let provider = provider(&forge)?;
    match q.return_to.as_deref().and_then(safe_return) {
        Some(to) => session.put(RETURN_TO, to),
        None => {
            let _: Option<String> = session.pull(RETURN_TO);
        }
    }
    let _: Option<bool> = session.pull(LINKING);
    social::redirect(provider)
}

/// `POST /auth/{forge}/link`: link another forge account to the signed-in user. A JSON POST, which a page on another
/// site can't make with the session cookie. Returns where to go.
pub async fn link(
    Params(forge): Params<String>,
    _user: laravel::auth::Authenticated<User>,
    session: Session,
) -> laravel::Result<Json<serde_json::Value>> {
    let provider = provider(&forge)?;
    session.put(LINKING, true);
    let redirect = laravel::http::Response::new(social::redirect(provider)?).into_http();
    let url = redirect.headers().get(axum::http::header::LOCATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
    Ok(Json(serde_json::json!({ "url": url })))
}

/// `GET /auth/{forge}/callback`: back from the forge.
pub async fn callback(
    Params(forge): Params<String>,
    auth: Auth<User>,
    sign_ups: laravel::config::Section<SignUps>,
    gitlab: laravel::config::Section<forge::gitlab::GitlabConfig>,
    hosts: laravel::config::Section<crate::http::hosts::HostUrls>,
    session: Session,
) -> laravel::Result<laravel::http::Response> {
    let provider = provider(&forge)?;
    let return_to: Option<String> = session.pull(RETURN_TO);
    let linking: bool = session.pull(LINKING).unwrap_or(false);
    let profile = match social::user(provider).await {
        Ok(profile) => profile,
        Err(social::Error::Denied) => {
            return Ok(laravel::http::Response::new(Redirect::to(return_to.as_deref().unwrap_or("/"))));
        }
        Err(e) => return Err(e.into()),
    };
    let sign_in = match ForgeKind::parse(&forge) {
        Some(ForgeKind::Gitlab) => forge::gitlab::sign_in(&gitlab.url, &profile).await?,
        _ => forge::github::sign_in(&profile).await?,
    };
    let current = auth.user().await?;
    let link_to = current.as_ref().filter(|_| linking);
    let via = return_to.as_deref().and_then(mcp_client).map_or_else(|| "web".to_string(), |c| format!("mcp: {c}"));

    if sign_ups.closed() && is_new_person(&sign_in.identity, link_to).await? {
        record_waitlist(&sign_in.identity, &via).await?;
        return Ok(waitlist_page(&sign_in.identity));
    }
    let (user, created) = user_for_sign_in(&sign_in.identity, link_to).await?;
    if created {
        SignedUp { user_id: user.id, via: via.clone() }.dispatch().await?;
    }
    // The GitHub App's installations they can reach, for the setup page and the checklist's offers
    if sign_in.identity.forge == ForgeKind::Github {
        forge::installations::remember(user.id, &sign_in.installations).await?;
    }
    SignedIn {
        user_id: user.id,
        forge: sign_in.identity.forge,
        site: sign_in.identity.site.clone(),
        repositories: sign_in.repositories,
    }
    .dispatch()
    .await?;
    auth.login(&user).await?;
    // Back where they started: the return address they came with, else the page that sent them to sign in (an MCP
    // client's consent page), else the app
    let back = match return_to {
        Some(to) => Redirect::to(to),
        // Laravel's `Authenticate` keeps the page it sent them from under this key (`Redirect::intended`, which
        // needs a route for its fallback)
        None => Redirect::to(
            session
                .pull::<String>("url.intended")
                .and_then(|url| intended_page(&url, &hosts))
                .unwrap_or_else(|| "/".to_string()),
        ),
    };
    Ok(laravel::http::Response::new(back).with_cookie(signed_in_hint(&hosts, true)))
}

/// `GET /auth/session`: whether this browser is signed in, for visualci.com's static pages ("Open app" instead of
/// "Sign in"): the name and avatar for the button, and the organization when there's just one, so the button goes
/// straight to it. The site reads it with credentials, so it answers CORS for the site's own origin alone
/// (`VISUALCI_SITE_URL`, exactly), never a reflected one, and is never cached.
pub async fn session(
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::http::hosts::HostUrls>,
    headers: axum::http::HeaderMap,
) -> laravel::Result<laravel::http::Response> {
    let user = auth.user().await?;
    // The site's hint follows the answer: renewed while signed in, cleared once the session has gone.
    let hinted = headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .any(|c| c.trim() == format!("{SIGNED_IN_HINT}=1"));
    let hint = match (&user, hinted) {
        (Some(_), _) => Some(signed_in_hint(&hosts, true)),
        (None, true) => Some(signed_in_hint(&hosts, false)),
        (None, false) => None,
    };
    let body = match user {
        Some(user) => {
            let user_id = user.id;
            let orgs = db::query!(
                "SELECT o.slug FROM organizations o JOIN memberships m ON m.organization_id = o.id \
                 WHERE m.user_id = {user_id} ORDER BY o.slug LIMIT 2"
            )
            .select_as::<String>()
            .await
            .unwrap_or_default();
            let org = (orgs.len() == 1).then(|| orgs[0].clone());
            serde_json::json!({ "signed_in": true, "name": user.name, "avatar_url": user.avatar_url, "org": org })
        }
        None => serde_json::json!({ "signed_in": false }),
    };
    let mut response = laravel::http::Response::new(Json(body))
        .with_header("cache-control", "no-store")
        .with_header("vary", "Origin, Cookie");
    if let Some(hint) = hint {
        response = response.with_cookie(hint);
    }
    let site = hosts.site.as_deref().map(|s| s.trim_end_matches('/').to_string());
    if let (Some(origin), Some(site)) = (headers.get(axum::http::header::ORIGIN).and_then(|o| o.to_str().ok()), site)
        && origin == site
    {
        response = response
            .with_header("access-control-allow-origin", origin.to_string())
            .with_header("access-control-allow-credentials", "true");
    }
    Ok(response)
}

/// The forges a person can sign in with here: those whose OAuth application is configured.
#[derive(Clone, laravel::config::Section)]
pub struct ForgeApps {
    #[env("GITHUB_CLIENT_ID")]
    pub github: Option<String>,
    #[env("GITHUB_CLIENT_SECRET")]
    pub github_secret: Option<String>,
    #[env("GITLAB_CLIENT_ID")]
    pub gitlab: Option<String>,
    #[env("GITLAB_CLIENT_SECRET")]
    pub gitlab_secret: Option<String>,
}

impl ForgeApps {
    /// The forges whose OAuth application has both its ID and its secret.
    #[must_use]
    pub fn forges(&self) -> Vec<&'static str> {
        let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        let mut forges = Vec::new();
        if set(&self.github) && set(&self.github_secret) {
            forges.push("github");
        }
        if set(&self.gitlab) && set(&self.gitlab_secret) {
            forges.push("gitlab");
        }
        forges
    }
}

/// `GET /auth/providers`: the sign-in buttons the web app shows.
pub async fn providers(
    apps: laravel::config::Section<ForgeApps>,
    dev: laravel::config::Section<DevLogin>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "forges": apps.forges(), "dev_login": dev.allowed() }))
}

/// Development and tests only: sign in as anyone by email (`DEV_LOGIN=true`), for local work and CI's screenshots.
/// Only where `APP_ENV` is `local` or `testing`: an unset `APP_ENV` is production, and so is a misspelt one here.
#[derive(Clone, Debug, laravel::config::Section)]
pub struct DevLogin {
    #[env("DEV_LOGIN", default = false)]
    pub enabled: bool,
}

/// Whether `env` is a development one (`local` or `testing`), where the development sign-in may run.
fn development(env: &Environment) -> bool {
    matches!(env, Environment::Local | Environment::Testing)
}

impl DevLogin {
    /// Whether the development sign-in is on here: the flag, in development.
    #[must_use]
    pub fn allowed(&self) -> bool {
        self.enabled && development(&laravel::config().app.env)
    }

    /// Whether to register `POST /auth/dev-login` at all: only in development, with the flag on. Anywhere else the
    /// route doesn't exist.
    #[must_use]
    pub fn routable(config: &laravel::config::Config) -> bool {
        config.section::<Self>().enabled && development(&config.app.env)
    }

    /// Anything but development refuses to boot with `DEV_LOGIN` on: it would let anyone sign in as anyone.
    ///
    /// # Errors
    /// That.
    pub fn check(&self, env: &Environment) -> laravel::Result<()> {
        if self.enabled && !development(env) {
            return Err(laravel::Error::msg(format!(
                "DEV_LOGIN is on with APP_ENV={}: it lets anyone sign in as anyone, so it runs only in local or \
                 testing. Remove it from the environment.",
                env.as_str()
            )));
        }
        Ok(())
    }
}

#[laravel::input]
#[validate(anyone)]
pub struct DevLoginInput {
    #[validate(required, email)]
    email: String,
}

/// `POST /auth/dev-login` (development and tests only, registered only when [`DevLogin::routable`]): signs in as the
/// user with this email, made if there's none (verified, and asked how they heard about VisualCI like any new
/// account). It checks [`DevLogin::allowed`] again itself.
pub async fn dev_login(
    dev: laravel::config::Section<DevLogin>,
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::http::hosts::HostUrls>,
    Valid(p): Valid<DevLoginInput>,
) -> laravel::Result<laravel::http::Response> {
    if !dev.allowed() {
        return Err(laravel::abort(404));
    }
    let email = p.email.trim().to_lowercase();
    let user = match User::query().filter(User::email.eq(&email)).first().await? {
        Some(user) => user,
        None => {
            let name = email.split('@').next().unwrap_or("dev").to_string();
            let user = create!(User {
                pid: laravel::str::uuid7(),
                name: name,
                email: email.clone(),
                email_verified_at: Some(laravel::now()),
                staff: false,
            })
            .await?;
            let user_id = user.id;
            db::query!("UPDATE users SET heard_about_pending = true WHERE id = {user_id}").update().await?;
            SignedUp { user_id, via: "dev".to_string() }.dispatch().await?;
            user
        }
    };
    auth.login(&user).await?;
    Ok(laravel::http::Response::new(Json(serde_json::json!({ "ok": true }))).with_cookie(signed_in_hint(&hosts, true)))
}

/// `POST /auth/logout`: the session ends, and so does the site's hint.
pub async fn logout(
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::http::hosts::HostUrls>,
) -> laravel::Result<laravel::http::Response> {
    auth.logout().await?;
    Ok(laravel::http::Response::new(Json(serde_json::json!({ "ok": true }))).with_cookie(signed_in_hint(&hosts, false)))
}

/// The cookie visualci.com's static pages read to show "Open app" instead of "Sign in": `1` while signed in. It says
/// nothing else, so it's readable by the site's script (not `HttpOnly`) and not encrypted (`EncryptCookies` passes it
/// through). On the site's domain when the app is one of its subdomains (`Domain=visualci.com`), host-only otherwise.
pub const SIGNED_IN_HINT: &str = "vci_signed_in";
/// How long the hint lasts: today's session's 30 days, renewed by every `/auth/session`.
const HINT_DAYS: i64 = 30;

/// The hint, set (`on`) or cleared.
pub fn signed_in_hint(hosts: &crate::http::hosts::HostUrls, on: bool) -> laravel::cookie::Cookie {
    use laravel::time::ToSpan;
    let host = |url: &Option<String>| {
        let url = url.as_deref()?.trim();
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        let host = rest.split(['/', ':']).next()?.to_ascii_lowercase();
        (!host.is_empty()).then_some(host)
    };
    let domain = match (host(&hosts.site), host(&hosts.app)) {
        (Some(site), Some(app)) if app.ends_with(&format!(".{site}")) => Some(site),
        _ => None,
    };
    let production = laravel::config().app.env.is_production();
    let mut cookie = laravel::cookie::Cookie::new(SIGNED_IN_HINT, if on { "1" } else { "" })
        .path("/")
        .http_only(false)
        .secure(production)
        .same_site(laravel::cookie::SameSite::Lax)
        .max_age(if on { HINT_DAYS.days() } else { 0.seconds() });
    if let Some(domain) = domain {
        cookie = cookie.domain(domain);
    }
    cookie
}

/// The MCP client an authorization's return address names (`/oauth/authorize?client_id=…`).
fn mcp_client(return_to: &str) -> Option<String> {
    let (path, query) = return_to.split_once('?')?;
    (path == "/oauth/authorize")
        .then(|| query.split('&').find_map(|kv| kv.strip_prefix("client_id=")).map(str::to_string))
        .flatten()
}

/// Sign-ups: closed (`VISUALCI_WAITLIST=true`) until VisualCI opens, when someone new goes on the waitlist instead.
/// Production sets it explicitly, either way, or refuses to boot ([`SignUps::check`]): a dropped setting would open
/// sign-ups by surprise. Elsewhere it's open unless set.
#[derive(Clone, laravel::config::Section)]
pub struct SignUps {
    #[env("VISUALCI_WAITLIST")]
    waitlist: Option<bool>,
}

impl SignUps {
    /// Whether someone new goes on the waitlist instead of getting an account.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.waitlist.unwrap_or(false)
    }

    /// Boot check: production says whether sign-ups are open.
    ///
    /// # Errors
    /// In production, when `VISUALCI_WAITLIST` isn't set.
    pub fn check(&self, production: bool) -> laravel::Result<()> {
        if production && self.waitlist.is_none() {
            return Err(laravel::Error::msg(
                "VISUALCI_WAITLIST isn't set: production needs it explicitly (true keeps sign-ups closed, false opens them)",
            ));
        }
        Ok(())
    }
}

/// The user who owns this forge identity, if anyone.
async fn identity_owner(id: &Identity) -> laravel::Result<Option<i64>> {
    let (forge, site, forge_id) = (id.forge.as_str(), id.site.as_str(), id.id.as_str());
    db::query!("SELECT user_id FROM identities WHERE forge = {forge} AND site = {site} AND forge_user_id = {forge_id}")
        .scalar::<i64>()
        .await
}

async fn user_by_email(id: &Identity) -> laravel::Result<Option<User>> {
    for address in id.trusted_emails() {
        if let Some(user) = User::query().filter(db::raw!("lower(email) = {address}")).first().await? {
            return Ok(Some(user));
        }
    }
    Ok(None)
}

/// Whether this sign-in would make a new account.
async fn is_new_person(id: &Identity, link_to: Option<&User>) -> laravel::Result<bool> {
    Ok(link_to.is_none() && identity_owner(id).await?.is_none() && user_by_email(id).await?.is_none())
}

/// The user a sign-in belongs to, and whether it was made just now. An identity that's already someone else's can't
/// be linked to the signed-in user.
async fn user_for_sign_in(id: &Identity, link_to: Option<&User>) -> laravel::Result<(User, bool)> {
    if let Some(owner) = identity_owner(id).await? {
        if link_to.is_some_and(|u| u.id != owner) {
            return Err(laravel::abort_with(
                409,
                format!("that {} account is already linked to another VisualCI user", id.forge.label()),
            ));
        }
        let user = User::find(owner).await?.ok_or_else(|| laravel::abort(404))?;
        // The same identity identity_owner found: a GitHub and a GitLab account can have the same number for an ID
        let (login, forge, site, forge_id) = (id.login.as_str(), id.forge.as_str(), id.site.as_str(), id.id.as_str());
        db::query!(
            "UPDATE identities SET login = {login}, updated_at = now() \
             WHERE forge = {forge} AND site = {site} AND forge_user_id = {forge_id}"
        )
        .update()
        .await?;
        return Ok((user, false));
    }
    let (user, created) = match link_to.cloned() {
        Some(u) => (u, false),
        None => match user_by_email(id).await? {
            Some(u) => (u, false),
            None => (new_user(id).await?, true),
        },
    };
    let (user_id, forge, site, forge_id, login) =
        (user.id, id.forge.as_str(), id.site.as_str(), id.id.as_str(), id.login.as_str());
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({user_id}, {forge}, {site}, {forge_id}, {login}, now(), now())"
    )
    .insert()
    .await?;
    Ok((user, created))
}

async fn new_user(id: &Identity) -> laravel::Result<User> {
    // An account with no trusted address gets a placeholder unique to the forge account
    let email = id
        .trusted_emails()
        .first()
        .cloned()
        .unwrap_or_else(|| format!("{}+{}@users.noreply.{}.visualci.com", id.id, id.login, id.forge.as_str()));
    let verified = (!id.trusted_emails().is_empty()).then(laravel::now);
    let user = create!(User {
        pid: laravel::str::uuid7(),
        name: id.name.clone().unwrap_or_else(|| id.login.clone()),
        email: email,
        email_verified_at: verified,
        avatar_url: id.avatar_url.clone(),
        staff: false,
    })
    .await?;
    // "How did you hear about VisualCI?" is asked once, after sign-up; the team's email waits for it
    let user_id = user.id;
    db::query!("UPDATE users SET heard_about_pending = true WHERE id = {user_id}").update().await?;
    Ok(user)
}

async fn record_waitlist(id: &Identity, source: &str) -> laravel::Result<()> {
    let (forge, site, forge_id, login) = (id.forge.as_str(), id.site.as_str(), id.id.as_str(), id.login.as_str());
    let (name, email) = (id.name.clone(), id.trusted_emails().first().cloned());
    db::query!(
        "INSERT INTO waitlist (forge, site, forge_user_id, login, name, email, source, created_at, updated_at) \
         VALUES ({forge}, {site}, {forge_id}, {login}, {name}, {email}, {source}, now(), now()) \
         ON CONFLICT (forge, site, forge_user_id) DO UPDATE SET login = EXCLUDED.login, \
           name = COALESCE(EXCLUDED.name, waitlist.name), email = COALESCE(EXCLUDED.email, waitlist.email), \
           updated_at = now()"
    )
    .statement()
    .await?;
    Ok(())
}

/// The one page someone on the waitlist sees.
fn waitlist_page(id: &Identity) -> laravel::http::Response {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let line = match id.trusted_emails().first() {
        Some(email) => format!("VisualCI opens in about 48 hours. We'll email you at {}.", escape(email)),
        None => "VisualCI opens in about 48 hours.".to_string(),
    };
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width, initial-scale=1\"><title>VisualCI</title><style>body{{font:16px/1.5 \
         system-ui,sans-serif;margin:0;min-height:100vh;display:grid;place-items:center;padding:16px;color:#1a1a1a;\
         background:#fff}}@media (prefers-color-scheme:dark){{body{{color:#eee;background:#111}}}}p{{max-width:32rem;\
         margin:0}}</style></head><body><p>{line}</p></body></html>"
    );
    laravel::http::Response::new(laravel::view::Html::raw(html))
}
