//! Sign-in for the web app: a forge's OAuth (`/auth/github`; see `forge`), and in development a dev login. The session is a JWT in an HTTP-only
//! cookie, read by the `CurrentUser` extractor.

use axum::http::{header, request::Parts};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use loco_rs::{auth::jwt, environment::Environment, prelude::*};
use serde::Deserialize;

use crate::{
    access,
    forge::{Forge, ForgeKind},
    models::_entities::users,
    settings::Settings,
};

pub const SESSION_COOKIE: &str = "vci_session";
const STATE_COOKIE: &str = "vci_oauth_state";
/// Where to go after a forge sign-in: a path on this site (an MCP client's authorization request, for one).
const RETURN_COOKIE: &str = "vci_return_to";
const SESSION_SECONDS: u64 = 30 * 24 * 3600;
/// A hint for visualci.com's static pages, readable by their script: `1` while this browser has a session, so the
/// site's Sign in buttons show "Open app" from the first paint. It holds nothing about who; `/auth/session` still
/// decides, and clears it when the session has gone.
pub const SIGNED_IN_HINT_COOKIE: &str = "vci_signed_in";

/// The signed-in user.
pub struct CurrentUser(pub users::Model);

impl axum::extract::FromRequestParts<AppContext> for CurrentUser {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> Result<Self> {
        let jar = CookieJar::from_headers(&parts.headers);
        Ok(Self(user_from_jar(ctx, &jar).await?))
    }
}

/// The user whose session cookie this is.
async fn user_from_jar(ctx: &AppContext, jar: &CookieJar) -> Result<users::Model> {
    let token = jar
        .get(SESSION_COOKIE)
        .map(|c| c.value().to_string())
        .ok_or_else(|| Error::Unauthorized("sign in first".into()))?;
    let secret = &ctx.config.get_jwt_config()?.secret;
    let claims = jwt::JWT::new(secret)
        .validate(&token)
        .map_err(|_| Error::Unauthorized("your session expired; sign in again".into()))?
        .claims;
    users::Entity::find()
        .filter(
            users::Column::Pid.eq(Uuid::parse_str(&claims.pid).map_err(|_| Error::Unauthorized("bad session".into()))?),
        )
        .one(&ctx.db)
        .await?
        .ok_or_else(|| Error::Unauthorized("unknown user".into()))
}

/// `Option<CurrentUser>`: no session, or one that doesn't check out, is None (signed out), never an error.
impl axum::extract::OptionalFromRequestParts<AppContext> for CurrentUser {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> Result<Option<Self>> {
        Ok(<Self as axum::extract::FromRequestParts<AppContext>>::from_request_parts(parts, ctx).await.ok())
    }
}

fn session_cookie(ctx: &AppContext, user: &users::Model) -> Result<Cookie<'static>> {
    let secret = &ctx.config.get_jwt_config()?.secret;
    let token = jwt::JWT::new(secret)
        .generate_token(SESSION_SECONDS, user.pid.to_string(), serde_json::Map::new())
        .map_err(|e| Error::string(&e.to_string()))?;
    Ok(Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(ctx.environment == Environment::Production)
        .same_site(SameSite::Lax)
        .max_age(time_seconds(SESSION_SECONDS))
        .build())
}

/// The signed-in hint (`SIGNED_IN_HINT_COOKIE`), set (`on`) or cleared. Shared with the site's host: on
/// `Domain=visualci.com` when the app is one of its subdomains, host-only otherwise (a dev server on one origin).
fn signed_in_hint(ctx: &AppContext, on: bool) -> Cookie<'static> {
    let host = |url: &str| url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string));
    let domain = Settings::from_context(ctx).ok().and_then(|s| s.hosts).and_then(|h| {
        let (site, app) = (host(&h.site_url)?, host(&h.app_url)?);
        app.ends_with(&format!(".{site}")).then_some(site)
    });
    let mut cookie = Cookie::build((SIGNED_IN_HINT_COOKIE, if on { "1" } else { "" }))
        .path("/")
        .http_only(false)
        .secure(ctx.environment == Environment::Production)
        .same_site(SameSite::Lax)
        .max_age(if on { time_seconds(SESSION_SECONDS) } else { time::Duration::ZERO });
    if let Some(domain) = domain {
        cookie = cookie.domain(domain);
    }
    cookie.build()
}

fn time_seconds(s: u64) -> time::Duration {
    time::Duration::seconds(s as i64)
}

fn redirect_with(jar: CookieJar, to: &str) -> Result<Response> {
    Ok((jar, [(header::LOCATION, to.to_string())], axum::http::StatusCode::SEE_OTHER).into_response())
}

/// A path on this site to return to: starts with one `/`, no backslashes, not too long. Anything else is ignored, so
/// sign-in never sends someone to another site.
fn safe_return(to: &str) -> Option<String> {
    (to.starts_with('/')
        && !to.starts_with("//")
        && !to.contains('\\')
        && to.len() <= 4000
        && !to.chars().any(char::is_control))
    .then(|| to.to_string())
}

#[derive(Deserialize)]
struct StartParams {
    return_to: Option<String>,
}

/// The forge named in the path: a configured one (`/auth/github`, `/auth/gitlab`), or an organization's self-managed
/// GitLab instance (`/auth/gitlab-<instance id>`).
async fn forge_named(ctx: &AppContext, settings: &Settings, name: &str) -> Result<Forge> {
    let missing = || Error::BadRequest(format!("sign-in with {name} isn't configured"));
    if let Some(pid) = name.strip_prefix("gitlab-").and_then(|p| Uuid::parse_str(p).ok()) {
        use crate::models::gitlab_instances;
        let instance = gitlab_instances::Entity::find()
            .filter(gitlab_instances::gitlab_instances::Column::Pid.eq(pid))
            .one(&ctx.db)
            .await?
            .ok_or_else(missing)?;
        return gitlab_instances::forge(settings, &instance).ok_or_else(missing);
    }
    ForgeKind::parse(name).and_then(|k| Forge::configured(settings, k)).ok_or_else(missing)
}

/// What the state cookie holds: the forge the sign-in started at, the state sent to it, and, for an explicit link
/// (`POST /auth/<forge>/link`), the user it's for. A state handed to one forge (any organization's self-managed
/// GitLab sees it) can't finish a sign-in at another, and a callback links a new identity only to the user who asked.
fn state_value(forge: &str, state: &str, link_for: Option<Uuid>) -> String {
    match link_for {
        Some(pid) => format!("{forge}|{state}|{pid}"),
        None => format!("{forge}|{state}"),
    }
}

/// The cookie's link target when it belongs to this forge and state (`Some(None)`: a plain sign-in), else `None`.
fn check_state(cookie: Option<&str>, forge: &str, state: &str) -> Option<Option<Uuid>> {
    let mut parts = cookie?.split('|');
    let (f, s) = (parts.next()?, parts.next()?);
    if f != forge || s != state || state.is_empty() {
        return None;
    }
    match parts.next() {
        None => Some(None),
        Some(pid) => Uuid::parse_str(pid).ok().map(Some),
    }
}

/// Whether the callback acts for the signed-in user (`current`: id and pid): yes for their own identity, or for a new
/// identity they asked to link; signed out, no. Signed in without asking, a sign-in may only be the same person
/// again: anything else would link someone's identity to the visitor, or swap the visitor into another account, from
/// a link they followed.
fn may_finish(current: Option<(i64, Uuid)>, link_for: Option<Uuid>, owner: Option<i64>) -> Result<bool> {
    let Some((id, pid)) = current else { return Ok(false) };
    let linking = link_for == Some(pid);
    match owner {
        Some(o) if o == id => Ok(true),
        Some(_) if linking => Err(Error::BadRequest("that account is linked to another VisualCI user".into())),
        None if linking => Ok(true),
        _ => Err(Error::BadRequest(
            "you're signed in already: to add this account, use Link on your account page; to use it instead, sign \
             out first"
                .into(),
        )),
    }
}

/// Redirect to the forge, with the state cookie (and where to return to).
fn start(
    ctx: &AppContext,
    jar: CookieJar,
    forge: &Forge,
    name: &str,
    link_for: Option<Uuid>,
    return_to: Option<&str>,
) -> Result<(CookieJar, String)> {
    let settings = Settings::from_context(ctx)?;
    let state = Uuid::new_v4().to_string();
    let redirect_uri = format!("{}/auth/{name}/callback", settings.app_url());
    let jar = jar.add(
        Cookie::build((STATE_COOKIE, state_value(name, &state, link_for)))
            .path("/")
            .http_only(true)
            .secure(ctx.environment == Environment::Production)
            .same_site(SameSite::Lax)
            .max_age(time_seconds(600))
            .build(),
    );
    let jar = match return_to.and_then(safe_return) {
        Some(to) => jar.add(
            Cookie::build((RETURN_COOKIE, to))
                .path("/")
                .http_only(true)
                .secure(ctx.environment == Environment::Production)
                .same_site(SameSite::Lax)
                .max_age(time_seconds(600))
                .build(),
        ),
        None => jar.remove(Cookie::from(RETURN_COOKIE)),
    };
    Ok((jar, forge.authorize_url(&redirect_uri, &state)))
}

/// Sign in with a forge (`GET /auth/<forge>`). Never links: see [`link_start`].
#[debug_handler]
async fn forge_start(
    State(ctx): State<AppContext>,
    jar: CookieJar,
    Path(name): Path<String>,
    Query(params): Query<StartParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let forge = forge_named(&ctx, &settings, &name).await?;
    let (jar, url) = start(&ctx, jar, &forge, &name, None, params.return_to.as_deref())?;
    redirect_with(jar, &url)
}

/// Link another forge account to the signed-in user (`POST /auth/<forge>/link`, from the account page): a JSON POST,
/// which a page on another site can't make with the session cookie, so nobody can start a link for someone else.
/// Returns the forge's URL to go to.
#[debug_handler]
async fn link_start(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    jar: CookieJar,
    Path(name): Path<String>,
    Json(params): Json<StartParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let forge = forge_named(&ctx, &settings, &name).await?;
    let (jar, url) = start(&ctx, jar, &forge, &name, Some(user.pid), params.return_to.as_deref())?;
    Ok((jar, Json(serde_json::json!({ "url": url }))).into_response())
}

#[derive(Deserialize)]
struct CallbackParams {
    code: String,
    state: String,
}

/// The end of a forge sign-in: signs in the identity's user (found by identity or a trusted verified email, or
/// created), or links the identity to the signed-in user who asked to link it. Either way, memberships follow the
/// repositories the forge says they can reach, and pending invitations for them are accepted.
#[debug_handler]
async fn forge_callback(
    State(ctx): State<AppContext>,
    jar: CookieJar,
    Path(name): Path<String>,
    Query(params): Query<CallbackParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let forge = forge_named(&ctx, &settings, &name).await?;
    let Some(link_for) = check_state(jar.get(STATE_COOKIE).map(|c| c.value()), &name, &params.state) else {
        return bad_request("sign-in expired; try again");
    };
    let current = match jar.get(SESSION_COOKIE) {
        Some(_) => user_from_jar(&ctx, &jar).await.ok(),
        None => None,
    };
    let redirect_uri = format!("{}/auth/{name}/callback", settings.app_url());
    let sign_in = forge.sign_in(&params.code, &redirect_uri).await?;
    let owner = access::identity_owner(&ctx.db, &sign_in.identity).await?;
    let acts_for_current = may_finish(current.as_ref().map(|u| (u.id, u.pid)), link_for, owner)?;
    let link_to = current.as_ref().filter(|_| acts_for_current);
    // Sign-ups closed: someone new goes on the waitlist, with no account, organization, session or email
    if settings.waitlist() && access::is_new_person(&ctx.db, &sign_in, link_to).await? {
        let return_to = jar.get(RETURN_COOKIE).and_then(|c| safe_return(c.value()));
        let source = crate::models::waitlist::source(&ctx.db, return_to.as_deref()).await?;
        crate::models::waitlist::record(&ctx.db, &sign_in.identity, &source).await?;
        let jar = jar.remove(Cookie::from(STATE_COOKIE)).remove(Cookie::from(RETURN_COOKIE));
        return Ok((jar, crate::models::waitlist::page(&sign_in.identity)).into_response());
    }
    let (user, created) = access::user_for_sign_in(&ctx.db, &sign_in, link_to).await?;
    access::after_sign_in(&ctx.db, &settings, &user, &sign_in).await?;
    let return_to = jar.get(RETURN_COOKIE).and_then(|c| safe_return(c.value()));
    let jar = jar.remove(Cookie::from(STATE_COOKIE)).remove(Cookie::from(RETURN_COOKIE));
    let jar = signed_in(&ctx, jar, &user, created, return_to.as_deref(), forge.kind().as_str()).await?;
    redirect_with(jar, return_to.as_deref().unwrap_or("/"))
}

/// Starts a session. A new account gets its own organization and project, and when it was made inside an MCP client's
/// authorization, the marker that lets the consent page say so (`oauth::SIGNED_UP_COOKIE`).
async fn signed_in(
    ctx: &AppContext,
    jar: CookieJar,
    user: &users::Model,
    created: bool,
    return_to: Option<&str>,
    provider: &str,
) -> Result<CookieJar> {
    let mut jar = jar.add(session_cookie(ctx, user)?).add(signed_in_hint(ctx, true));
    if created {
        crate::models::organizations::Model::create_personal(&ctx.db, user).await?;
        let client = return_to.and_then(crate::oauth::connecting_client);
        if let Some(client_id) = &client {
            jar = jar.add(crate::oauth::signed_up_cookie(client_id, ctx.environment == Environment::Production));
        }
        // How they signed up, for the team's new-sign-up email: inside an MCP client's sign-in, or on the site.
        let via =
            if client.is_some() { format!("{provider}, from an MCP client's sign-in") } else { provider.to_string() };
        let mut active = user.clone().into_active_model();
        active.signup_via = Set(Some(via));
        active.update(&ctx.db).await?;
        crate::workers::notify_signups::notify_soon(ctx);
        let welcome = crate::notify::Kind::Welcome { name: first_name(&user.name) };
        let key = format!("welcome:{}", user.id);
        // The link opens their own organization, made at sign-up.
        let org = crate::models::organizations::Model::for_user(&ctx.db, user.id)
            .await
            .ok()
            .and_then(|o| o.into_iter().next());
        if let Err(e) = crate::notify::queue(ctx, &welcome, crate::notify::To::User(user), org.as_ref(), &key).await {
            tracing::warn!(user_id = user.id, error = %e, "welcome email");
        }
    }
    Ok(jar)
}

/// "Ada" from "Ada Lovelace"; a login or an email's local part stays as it is.
fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or(name).to_string()
}

#[derive(Deserialize)]
struct DevLoginParams {
    email: String,
    /// Where the sign-in page goes next (an MCP client's authorization request), for the new-account marker.
    #[serde(default)]
    return_to: Option<String>,
    /// Sign in as a forge identity instead, as a forge's callback would, with the repositories it can reach: for
    /// tests and trying access rules without a forge.
    #[serde(default)]
    forge: Option<DevForgeSignIn>,
}

#[derive(Deserialize)]
struct DevForgeSignIn {
    id: String,
    login: String,
    /// `[["https://github.com/acme/web", "write"], …]`
    #[serde(default)]
    repositories: Vec<(String, String)>,
}

impl DevForgeSignIn {
    fn sign_in(self, email: &str) -> crate::forge::SignIn {
        use crate::forge::{Identity, Permission, Repository};
        let permission = |p: &str| match p {
            "admin" => Some(Permission::Admin),
            "maintain" => Some(Permission::Maintain),
            "write" => Some(Permission::Write),
            "triage" => Some(Permission::Triage),
            "read" => Some(Permission::Read),
            _ => None,
        };
        crate::forge::SignIn {
            identity: Identity {
                forge: ForgeKind::Github,
                id: self.id,
                name: Some(self.login.clone()),
                login: self.login,
                avatar_url: None,
                verified_emails: vec![email.to_lowercase()],
                site: String::new(),
            },
            repositories: self
                .repositories
                .iter()
                .filter_map(|(url, p)| Some((Repository::parse(url)?, permission(p)?)))
                .collect(),
        }
    }
}

/// Development and tests only (`settings.dev_login`): sign in as anyone.
#[debug_handler]
async fn dev_login(
    State(ctx): State<AppContext>,
    jar: CookieJar,
    Json(params): Json<DevLoginParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    if !settings.dev_login || ctx.environment == Environment::Production {
        return not_found();
    }
    if let Some(forge) = params.forge {
        let sign_in = forge.sign_in(&params.email);
        let current = user_from_jar(&ctx, &jar).await.ok();
        if settings.waitlist() && access::is_new_person(&ctx.db, &sign_in, current.as_ref()).await? {
            let source = crate::models::waitlist::source(&ctx.db, params.return_to.as_deref()).await?;
            crate::models::waitlist::record(&ctx.db, &sign_in.identity, &source).await?;
            return Ok(crate::models::waitlist::page(&sign_in.identity));
        }
        let (user, created) = access::user_for_sign_in(&ctx.db, &sign_in, current.as_ref()).await?;
        access::after_sign_in(&ctx.db, &settings, &user, &sign_in).await?;
        let return_to = params.return_to.as_deref().and_then(safe_return);
        let jar = signed_in(&ctx, jar, &user, created, return_to.as_deref(), "dev").await?;
        return Ok((jar, Json(serde_json::json!({ "ok": true }))).into_response());
    }
    let (user, created) =
        match users::Entity::find().filter(users::Column::Email.eq(&params.email)).one(&ctx.db).await? {
            Some(user) => (user, false),
            None => {
                let user = users::ActiveModel {
                    pid: Set(Uuid::new_v4()),
                    email: Set(params.email.clone()),
                    password: Set(String::new()),
                    api_key: Set(format!("lo-{}", Uuid::new_v4())),
                    name: Set(params.email.split('@').next().unwrap_or("dev").to_string()),
                    email_verified_at: Set(Some(chrono::Utc::now().into())),
                    heard_about_pending: Set(true),
                    ..Default::default()
                }
                .insert(&ctx.db)
                .await?;
                (user, true)
            }
        };
    let return_to = params.return_to.as_deref().and_then(safe_return);
    let jar = signed_in(&ctx, jar, &user, created, return_to.as_deref(), "dev").await?;
    Ok((jar, Json(serde_json::json!({ "ok": true }))).into_response())
}

/// Whether this browser is signed in, for visualci.com's static pages ("Open app" instead of "Sign in"). Only what
/// that button needs: no email, no ids. The site fetches it with credentials, so it answers CORS for the site's origin
/// alone (the session cookie is SameSite=Lax, and visualci.com and app.visualci.com are the same site), and is never
/// cached.
#[debug_handler]
async fn session(
    State(ctx): State<AppContext>,
    headers: axum::http::HeaderMap,
    jar: CookieJar,
    user: Option<CurrentUser>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    // The site's hint follows the answer: renewed while signed in, cleared once the session has gone.
    let hinted = jar.get(SIGNED_IN_HINT_COOKIE).is_some_and(|c| c.value() == "1");
    let jar = match (&user, hinted) {
        (Some(_), _) => jar.add(signed_in_hint(&ctx, true)),
        (None, true) => jar.add(signed_in_hint(&ctx, false)),
        (None, false) => jar,
    };
    let body = match user {
        Some(CurrentUser(user)) => {
            let orgs = crate::models::organizations::Model::for_user(&ctx.db, user.id).await?;
            // One organization: the button goes straight to it.
            let org = if orgs.len() == 1 { orgs.first().map(|o| o.slug.clone()) } else { None };
            serde_json::json!({ "signed_in": true, "name": user.name, "avatar_url": user.avatar_url, "org": org })
        }
        None => serde_json::json!({ "signed_in": false }),
    };
    let mut res = (jar, Json(body)).into_response();
    let h = res.headers_mut();
    h.insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
    h.insert(axum::http::header::VARY, axum::http::HeaderValue::from_static("Origin, Cookie"));
    let site = settings.hosts.as_ref().map(|hosts| hosts.site_url.trim_end_matches('/').to_string());
    if let (Some(origin), Some(site)) = (headers.get(axum::http::header::ORIGIN), site)
        && origin.to_str().is_ok_and(|o| o == site)
    {
        h.insert(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        h.insert(axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS, axum::http::HeaderValue::from_static("true"));
    }
    Ok(res)
}

#[debug_handler]
async fn logout(State(ctx): State<AppContext>, jar: CookieJar) -> Result<Response> {
    let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/").build()).add(signed_in_hint(&ctx, false));
    Ok((jar, Json(serde_json::json!({ "ok": true }))).into_response())
}

#[debug_handler]
async fn providers(State(ctx): State<AppContext>) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let forges: Vec<&str> = Forge::all(&settings).iter().map(|f| f.kind().as_str()).collect();
    format::json(serde_json::json!({
        "forges": forges,
        "dev_login": settings.dev_login && ctx.environment != Environment::Production,
    }))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/auth")
        .add("/providers", get(providers))
        .add("/{forge}", get(forge_start))
        .add("/{forge}/link", post(link_start))
        .add("/{forge}/callback", get(forge_callback))
        .add("/dev-login", post(dev_login))
        .add("/logout", post(logout))
        .add("/session", get(session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_finishes_only_the_sign_in_at_the_forge_that_started_it() {
        let cookie = state_value("gitlab-1", "s1", None);
        assert_eq!(check_state(Some(&cookie), "gitlab-1", "s1"), Some(None));
        assert_eq!(check_state(Some(&cookie), "github", "s1"), None, "another forge's callback");
        assert_eq!(check_state(Some(&cookie), "gitlab-1", "s2"), None);
        assert_eq!(check_state(None, "github", "s1"), None);
        let pid = Uuid::new_v4();
        assert_eq!(check_state(Some(&state_value("github", "s", Some(pid))), "github", "s"), Some(Some(pid)));
    }

    #[test]
    fn a_new_identity_is_linked_only_to_the_user_who_asked() {
        let me = (1, Uuid::new_v4());
        // Signed out: whoever the identity is (or a new account).
        assert!(!may_finish(None, None, Some(9)).unwrap());
        // Signed in, following a link nobody asked for: only my own identity again.
        assert!(may_finish(Some(me), None, Some(1)).unwrap());
        assert!(may_finish(Some(me), None, None).is_err(), "a new identity isn't linked to me");
        assert!(may_finish(Some(me), None, Some(9)).is_err(), "nor am I swapped into another account");
        // Asked to link: a new identity becomes mine; someone else's stays theirs.
        assert!(may_finish(Some(me), Some(me.1), None).unwrap());
        assert!(may_finish(Some(me), Some(me.1), Some(9)).is_err());
        assert!(may_finish(Some(me), Some(Uuid::new_v4()), None).is_err(), "a link started for someone else");
    }
}
