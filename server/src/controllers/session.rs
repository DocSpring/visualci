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

#[debug_handler]
async fn forge_start(
    State(ctx): State<AppContext>,
    jar: CookieJar,
    Path(name): Path<String>,
    Query(params): Query<StartParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let forge = forge_named(&ctx, &settings, &name).await?;
    let state = Uuid::new_v4().to_string();
    let redirect_uri = format!("{}/auth/{name}/callback", settings.app_url());
    let jar = jar.add(
        Cookie::build((STATE_COOKIE, state.clone()))
            .path("/")
            .http_only(true)
            .secure(ctx.environment == Environment::Production)
            .same_site(SameSite::Lax)
            .max_age(time_seconds(600))
            .build(),
    );
    let jar = match params.return_to.as_deref().and_then(safe_return) {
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
    redirect_with(jar, &forge.authorize_url(&redirect_uri, &state))
}

#[derive(Deserialize)]
struct CallbackParams {
    code: String,
    state: String,
}

/// The end of a forge sign-in. Signed in already, it links the forge identity to the current user; otherwise it signs
/// in the identity's user (found by identity or verified email, or created). Either way, memberships follow the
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
    if jar.get(STATE_COOKIE).map(|c| c.value()) != Some(params.state.as_str()) {
        return bad_request("sign-in expired; try again");
    }
    let current = match jar.get(SESSION_COOKIE) {
        Some(_) => user_from_jar(&ctx, &jar).await.ok(),
        None => None,
    };
    let redirect_uri = format!("{}/auth/{name}/callback", settings.app_url());
    let sign_in = forge.sign_in(&params.code, &redirect_uri).await?;
    let (user, created) = access::user_for_sign_in(&ctx.db, &sign_in, current.as_ref()).await?;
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
    let mut jar = jar.add(session_cookie(ctx, user)?);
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
    access::accept_invitations(&ctx.db, &user, &[]).await?;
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
    user: Option<CurrentUser>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let body = match user {
        Some(CurrentUser(user)) => {
            let orgs = crate::models::organizations::Model::for_user(&ctx.db, user.id).await?;
            // One organization: the button goes straight to it.
            let org = if orgs.len() == 1 { orgs.first().map(|o| o.slug.clone()) } else { None };
            serde_json::json!({ "signed_in": true, "name": user.name, "avatar_url": user.avatar_url, "org": org })
        }
        None => serde_json::json!({ "signed_in": false }),
    };
    let mut res = Json(body).into_response();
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
async fn logout(State(_ctx): State<AppContext>, jar: CookieJar) -> Result<Response> {
    let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/").build());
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
        .add("/{forge}/callback", get(forge_callback))
        .add("/dev-login", post(dev_login))
        .add("/logout", post(logout))
        .add("/session", get(session))
}
