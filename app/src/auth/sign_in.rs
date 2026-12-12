//! Signing in with a forge, ported from today's server (sc-8900, the auth side), at the same URLs so the web app's
//! links keep working: `GET /auth/{forge}?return_to=…` starts it, `GET /auth/{forge}/callback` finishes it,
//! `POST /auth/logout` ends the session.
//!
//! The callback finds the person by their forge identity, else (when they asked to link it) the signed-in user, else
//! an account with one of their verified email addresses, else makes an account: or, with sign-ups closed
//! (`VISUALCI_WAITLIST=true`), puts them on the waitlist and shows one line instead. A new account fires
//! [`SignedUp`] (the domain side gives it its own organization). A GitLab sign-in fires [`SignedIn`] with the
//! repositories the forge says they can reach, for their memberships; a GitHub sign-in redirects at once, and a queued
//! job lists what it reaches and fires it (`forge::sign_in_sync`), as one does for a Forgejo sign-in
//! (`forge::forgejo_access::request`). A callback whose state was used already (a second click on the forge's
//! Authorize) starts the sign-in again. The log line `sign-in callback` gives each one's time and GitHub calls.

use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::config::social::Social;
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::session::Session;

use crate::config::{DevLogin, SignUps};

pub use super::dev_login::dev_login;
use super::instance_sign_in::Reply;
use crate::forge::{self, ForgeKind, Identity, Permission, Repository};
use crate::http::panel::{Forge, Panel};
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
        Some(ForgeKind::Forgejo) => Ok(Provider::from("forgejo")),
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
fn intended_page(url: &str, hosts: &crate::config::HostUrls) -> Option<String> {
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

/// The page the forge's callback comes back to: `to` when it's a page on this site, else none (an earlier one is
/// forgotten).
fn remember_return(session: &Session, to: Option<&str>) {
    match to.and_then(safe_return) {
        Some(to) => session.put(RETURN_TO, to),
        None => {
            let _: Option<String> = session.pull(RETURN_TO);
        }
    }
}

/// `GET /login`: where a page that needs a signed-in person (an MCP client's consent page) sends someone who isn't,
/// and where they come back from afterwards (sign-in returns to the page they were sent from). One line per forge.
#[laravel::auth::page(login)]
pub async fn login_page(social: laravel::config::Section<Social>) -> laravel::http::Response {
    let forgejo = format!("Sign in with {}", forge::forgejo::name());
    let mut page = Panel::new("Sign in").heading("Sign in to VisualCI").choice(
        "/auth/github",
        "Sign in with GitHub",
        Forge::Github,
    );
    if forges(&social).contains(&"gitlab") {
        page = page.choice("/auth/gitlab", "Sign in with GitLab", Forge::Gitlab);
    }
    if forges(&social).contains(&"forgejo") {
        page = page.choice("/auth/forgejo", &forgejo, Forge::Forgejo);
    }
    page.response()
}

/// `GET /auth/{forge}`: off to the forge.
pub async fn start(
    Params(forge): Params<String>,
    Query(q): Query<StartQuery>,
    session: Session,
) -> laravel::Result<Redirect> {
    let instance = forge::instances::named(&forge).await?;
    let provider = if instance.is_some() { None } else { Some(provider(&forge)?) };
    remember_return(&session, q.return_to.as_deref());
    let _: Option<bool> = session.pull(LINKING);
    match (instance, provider) {
        (Some(instance), _) => Ok(Redirect::to(super::instance_sign_in::redirect(&instance, &forge, &session))),
        (None, Some(provider)) => social::redirect(provider),
        (None, None) => Err(laravel::abort(404)),
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct LinkInput {
    /// The page to come back to once it's linked (the account page), a path on this site.
    return_to: Option<String>,
}

/// `POST /auth/{forge}/link`: link another forge account to the signed-in user. A JSON POST, which a page on another
/// site can't make with the session cookie. Returns where to go; the forge's callback comes back to `return_to`.
pub async fn link(
    Params(forge): Params<String>,
    _user: laravel::auth::Authenticated<User>,
    session: Session,
    Valid(p): Valid<LinkInput>,
) -> laravel::Result<Json<serde_json::Value>> {
    remember_return(&session, p.return_to.as_deref());
    session.put(LINKING, true);
    if let Some(instance) = forge::instances::named(&forge).await? {
        return Ok(Json(serde_json::json!({ "url": super::instance_sign_in::redirect(&instance, &forge, &session) })));
    }
    let provider = provider(&forge)?;
    let redirect = laravel::http::Response::new(social::redirect(provider)?).into_http();
    let url = redirect.headers().get(axum::http::header::LOCATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
    Ok(Json(serde_json::json!({ "url": url })))
}

/// How long a callback may take before it gives up, so Sentry hears of it rather than the browser waiting on nothing.
/// Each forge call stops at 30 s (`forge::outbound`); a few slow ones in a row would pass Cloudflare's 100 s.
const CALLBACK_SECONDS: u64 = 40;

/// `GET /auth/{forge}/callback`: back from the forge.
pub async fn callback(
    Params(forge): Params<String>,
    auth: Auth<User>,
    sign_ups: laravel::config::Section<SignUps>,
    hosts: laravel::config::Section<crate::config::HostUrls>,
    session: Session,
    Query(q): Query<super::instance_sign_in::CallbackQuery>,
) -> laravel::Result<laravel::http::Response> {
    let finish = finish_sign_in(forge.clone(), auth, sign_ups, hosts, session, q);
    match tokio::time::timeout(std::time::Duration::from_secs(CALLBACK_SECONDS), finish).await {
        Ok(response) => response,
        Err(_) => {
            tracing::error!(forge, seconds = CALLBACK_SECONDS, "sign-in callback timed out");
            Err(laravel::abort_with(504, "The sign-in took too long. Please sign in again."))
        }
    }
}

async fn finish_sign_in(
    forge: String,
    auth: Auth<User>,
    sign_ups: laravel::config::Section<SignUps>,
    hosts: laravel::config::Section<crate::config::HostUrls>,
    session: Session,
    q: super::instance_sign_in::CallbackQuery,
) -> laravel::Result<laravel::http::Response> {
    // From the forge's redirect to ours, the code exchange and `/user` included
    let started = std::time::Instant::now();
    let instance = forge::instances::named(&forge).await?;
    let return_to: Option<String> = session.pull(RETURN_TO);
    let linking: bool = session.pull(LINKING).unwrap_or(false);
    let reply = match &instance {
        Some(i) => super::instance_sign_in::profile(i, &forge, &session, &q).await?,
        None => match social::user(provider(&forge)?).await {
            Ok(profile) => Reply::User(Box::new(profile)),
            Err(social::Error::Denied) => Reply::Cancelled,
            Err(social::Error::InvalidState) => Reply::Stale,
            Err(e) => return Err(e.into()),
        },
    };
    let to = |page: String| Ok(laravel::http::Response::new(Redirect::to(page)));
    let profile = match reply {
        Reply::User(profile) => *profile,
        Reply::Cancelled => return to(return_to.unwrap_or_else(|| "/".to_string())),
        // A link restarted as a sign-in would sign them in as the other account
        Reply::Stale if linking => return Err(laravel::abort_with(403, "This link expired. Please try again.")),
        // A second click on the forge's Authorize, or a reload: start again rather than end on an error
        Reply::Stale => return to(super::instance_sign_in::restart(&session, &forge, return_to.as_deref())?),
    };
    let profile_ms = started.elapsed().as_millis();
    let kind = instance.as_ref().map_or_else(|| ForgeKind::parse(&forge).unwrap_or(ForgeKind::Github), |i| i.forge);
    // An instance's identity names its site, so its addresses never match an account (`Identity::trusted_emails`)
    let config = laravel::config();
    let gitlab_base =
        instance.as_ref().map_or(config.section::<crate::config::Gitlab>().url.as_str(), |i| i.base_url.as_str());
    let forgejo_base =
        instance.as_ref().map_or(config.section::<crate::config::Forgejo>().url.as_str(), |i| i.base_url.as_str());
    // Who they are. A GitHub sign-in reads nothing more here (their verified addresses only when no account has this
    // GitHub account yet): what it can reach is listed after it, by a queued job (`forge::sign_in_sync`)
    let (identity, gitlab_repositories) = match kind {
        ForgeKind::Gitlab => {
            let sign_in = forge::gitlab::sign_in(gitlab_base, &profile).await?;
            (sign_in.identity, Some(sign_in.repositories))
        }
        // Their repositories are listed after it, by a queued job (`forgejo_access::request`): listing them here took
        // most of the first production sign-in's 6.2 s
        ForgeKind::Forgejo => (forge::forgejo::identity(forgejo_base, &profile).await?, None),
        ForgeKind::Github => {
            let mut identity = forge::github::identity(&profile);
            if identity_owner(&identity).await?.is_none() {
                identity.verified_emails = forge::github::verified_emails(&profile.token.access).await?;
            }
            (identity, None)
        }
    };
    let current = auth.user().await?;
    let link_to = current.as_ref().filter(|_| linking);
    let via = return_to.as_deref().and_then(mcp_client).map_or_else(|| "web".to_string(), |c| format!("mcp: {c}"));

    if sign_ups.closed() && is_new_person(&identity, link_to).await? {
        record_waitlist(&identity, &via).await?;
        return Ok(waitlist_page(&identity));
    }
    let (user, created) = user_for_sign_in(&identity, link_to, &via).await?;
    if created {
        SignedUp { user_id: user.id, via: via.clone() }.dispatch().await?;
    }
    if kind == ForgeKind::Forgejo {
        // For the hourly recheck (forge::forgejo_access): Forgejo shows only the person their own permissions
        let from = instance.as_ref().map(|i| i.pid.as_str());
        forge::forgejo_access::remember(user.id, &identity, profile.token.refresh.as_deref(), from).await?;
    }
    match gitlab_repositories {
        Some(repositories) => {
            SignedIn { user_id: user.id, forge: identity.forge, site: identity.site.clone(), repositories }
                .dispatch()
                .await?;
        }
        None if kind == ForgeKind::Forgejo => forge::forgejo_access::request(user.id, &identity.site).await?,
        None => {
            // Their token, for the job and the picker's search; then the job lists what it reaches. What an earlier
            // sign-in listed stays until it has
            forge::github::remember_user_token(user.id, &profile.token).await;
            forge::sign_in_sync::request(user.id).await?;
        }
    }
    auth.login(&user).await?;
    super::instance_sign_in::finished(&session);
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
    tracing::info!(
        forge = kind.as_str(),
        user_id = user.id,
        created,
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        // The code exchange and the profile
        profile_ms = u64::try_from(profile_ms).unwrap_or(u64::MAX),
        // Besides the code exchange and `/user`, which the framework's own client makes
        github_calls = forge::calls::so_far(),
        "sign-in callback"
    );
    Ok(laravel::http::Response::new(back).with_cookie(signed_in_hint(&hosts, true)))
}

/// `GET /auth/session`: whether this browser is signed in, for visualci.com's static pages ("Open app" instead of
/// "Sign in"): the name and avatar for the button, and the organization when there's just one, so the button goes
/// straight to it. The site reads it with credentials, so it answers CORS for the site's own origin alone
/// (`VISUALCI_SITE_URL`, exactly), never a reflected one, and is never cached.
pub async fn session(
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::config::HostUrls>,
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

/// The forges a person can sign in with here: those whose OAuth application has both its ID and its secret
/// (`GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET`, `GITLAB_CLIENT_ID`, `FORGEJO_CLIENT_ID` and their secrets, which
/// the framework's social login reads).
#[must_use]
pub fn forges(social: &Social) -> Vec<&'static str> {
    // Codeberg only when offered (`VISUALCI_FORGEJO_SIGN_IN`): its sign-in still works for who has it, unlisted
    ["github", "gitlab", "forgejo"]
        .into_iter()
        .filter(|forge| social.client(forge).is_some())
        .filter(|forge| *forge != "forgejo" || crate::config::forgejo_sign_in())
        .collect()
}

/// `GET /auth/providers`: the sign-in buttons the web app shows.
pub async fn providers(
    social: laravel::config::Section<Social>,
    dev: laravel::config::Section<DevLogin>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "forges": forges(&social), "dev_login": dev.allowed() }))
}

/// `POST /auth/logout`: the session ends, and so does the site's hint.
pub async fn logout(
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::config::HostUrls>,
) -> laravel::Result<laravel::http::Response> {
    // The GitHub token kept from their sign-in for the picker's search goes with the session
    if let Some(user) = auth.user().await? {
        forge::github::forget_user_token(user.id).await;
    }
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
pub fn signed_in_hint(hosts: &crate::config::HostUrls, on: bool) -> laravel::cookie::Cookie {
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

impl SignUps {
    /// Whether someone new goes on the waitlist instead of getting an account (`VISUALCI_WAITLIST`, which production
    /// must set either way).
    #[must_use]
    pub fn closed(&self) -> bool {
        self.waitlist.unwrap_or(false)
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
async fn user_for_sign_in(id: &Identity, link_to: Option<&User>, via: &str) -> laravel::Result<(User, bool)> {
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
            None => (new_user(id, via).await?, true),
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

async fn new_user(id: &Identity, via: &str) -> laravel::Result<User> {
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
    // "How did you hear about VisualCI?" is asked once, after sign-up; the team's email waits for it. It also says how
    // they signed up (sc-12727: nothing wrote this after the Loco server went, so every notice said "unknown")
    let (user_id, signed_up) = (user.id, signup_via(id, via));
    db::query!("UPDATE users SET heard_about_pending = true, signup_via = {signed_up} WHERE id = {user_id}")
        .update()
        .await?;
    Ok(user)
}

/// How someone signed up, for the team's sign-up email: the forge (with its address when it's a self-managed one),
/// and whether an MCP client's sign-in brought them (`via` is `web` or `mcp: <client>`).
fn signup_via(id: &Identity, via: &str) -> String {
    let forge = match id.forge {
        ForgeKind::Forgejo if id.site.is_empty() => forge::forgejo::name(),
        kind => kind.label(),
    };
    let place = if id.site.is_empty() { forge.to_string() } else { format!("{forge} at {}", id.site) };
    if via.starts_with("mcp") { format!("{place}, from an MCP client's sign-in") } else { place }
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
    let line = match id.trusted_emails().first() {
        Some(email) => format!("We'll email you at {email}."),
        None => "We'll email you when it does.".to_string(),
    };
    Panel::new("You're on the list").heading("VisualCI opens in about 48 hours").message(&line).response()
}
