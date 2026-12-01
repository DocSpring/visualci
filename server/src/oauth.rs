//! OAuth for the MCP server, through oauth-provider (github.com/DocSpring/oauth-provider-rs): how MCP clients (Claude,
//! ChatGPT, Codex, Cursor, Executor) connect with a sign-in instead of a pasted token.
//!
//! - The issuer is the MCP host (`mcp.visualci.com`), which serves both metadata documents, registration, token and
//!   revocation. Tokens are bound to `<mcp_url>/mcp`.
//! - The authorization endpoint is on the app host (`app.visualci.com/oauth/authorize`), where the session is. Its
//!   pages are the React app's (`frontend/src/pages/AuthorizePage.tsx`): `Pages` serves the app's shell, and the page
//!   reads what to show from `/api/ui/oauth/authorize` with the same query.
//! - Someone without an account signs up inside the flow: "Continue with GitHub" carries the request through GitHub
//!   sign-in (`return_to`), the first sign-in creates their personal organization and a project, and the
//!   `vci_signed_up_for` cookie lets the consent page say the account is new.
//! - Two resources: `<mcp_url>/mcp` with scope `mcp` for everyone, and `<mcp_url>/mcp/admin` with scope `admin`,
//!   which only staff (`users.staff`) can grant (`granted_scopes`).
//! - Personal (`vcu_`) and project (`vci_`) tokens keep working on `/mcp`, for CI and scripts. OAuth access tokens are
//!   `vca_`, refresh tokens `vcr_`, client secrets `vcs_`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRequestParts, RawQuery, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use loco_rs::{environment::Environment, prelude::*};
use oauth_provider::consent::Verdict;
use oauth_provider::{Client, Prefixes, Provider};
use oauth_provider_axum::{AuthorizeApp, ConsentPage, Decision, Viewer};
use oauth_provider_postgres::PostgresStorage;
use serde_json::json;
use sha2::Sha256;

use crate::controllers::session::CurrentUser;
use crate::settings::Settings;

/// The server, in the shared store.
pub type OAuthProvider = Provider<PostgresStorage>;

/// The cookie that marks a session whose account was created to connect this client (its `client_id`).
pub const SIGNED_UP_COOKIE: &str = "vci_signed_up_for";
/// How long the marker lasts: long enough to finish the GitHub round trip and approve.
const SIGNED_UP_SECONDS: i64 = 15 * 60;

/// The resource OAuth access tokens are for: the MCP server.
#[must_use]
pub fn resource(settings: &Settings) -> String {
    format!("{}/mcp", settings.mcp_url())
}

/// The prefixes of what the server issues, distinct from personal (`vcu_`) and project (`vci_`) tokens.
#[must_use]
pub fn prefixes() -> Prefixes {
    Prefixes { access: "vca_".into(), refresh: "vcr_".into(), client_secret: "vcs_".into() }
}

/// Builds the server and puts it in the shared store (`App::after_context`).
///
/// # Errors
/// A mistake in the config, or no HTTP client.
pub fn install(ctx: &AppContext) -> Result<()> {
    let settings = Settings::from_context(ctx)?;
    let mut config =
        oauth_provider_mcp::mcp_config(settings.mcp_url(), &format!("{}/oauth/authorize", settings.app_url()))
            .with_service_name("VisualCI")
            .with_prefixes(prefixes())
            // `admin` is for the staff-only endpoint at `/mcp/admin` (`crate::mcp::admin`); `mcp` stays the default.
            .with_scopes(&["mcp", crate::mcp::admin::SCOPE])
            .with_resource(&crate::mcp::admin::resource(&settings))
            // Each endpoint's metadata names only its own scope, so clients never ask everyone for `admin`.
            .with_resource_scopes(&format!("{}/mcp", settings.mcp_url()), &["mcp"])
            .with_resource_scopes(&crate::mcp::admin::resource(&settings), &[crate::mcp::admin::SCOPE]);
    if let Some(site) = settings.hosts.as_ref().map(|h| h.site_url.trim_end_matches('/').to_string()) {
        config = config.with_service_documentation(&format!("{site}/docs/agents/"));
    }
    if ctx.environment != Environment::Production {
        config = config.allow_http();
    }
    let storage = PostgresStorage::new(ctx.db.get_postgres_connection_pool().clone());
    let provider = Provider::new(config, storage).map_err(|e| Error::string(&e.to_string()))?;
    let provider = if ctx.environment == Environment::Test {
        // Tests serve client metadata documents themselves (`TestDocuments`), or none.
        match ctx.shared_store.get::<TestDocuments>() {
            Some(docs) => provider.with_documents(docs),
            None => provider,
        }
    } else {
        provider.with_documents(oauth_provider_mcp::HttpDocuments::new().map_err(|e| Error::string(&e.to_string()))?)
    };
    ctx.shared_store.insert(Arc::new(provider));
    Ok(())
}

/// The server, from the shared store.
///
/// # Errors
/// When `install` didn't run.
pub fn provider(ctx: &AppContext) -> Result<Arc<OAuthProvider>> {
    ctx.shared_store.get::<Arc<OAuthProvider>>().ok_or_else(|| Error::string("the OAuth provider isn't installed"))
}

/// Client metadata documents for tests, put in the shared store before `install`.
#[derive(Clone, Default)]
pub struct TestDocuments(pub Arc<std::sync::Mutex<HashMap<String, String>>>);

#[async_trait]
impl oauth_provider::Documents for TestDocuments {
    async fn get(&self, url: &str) -> std::result::Result<Vec<u8>, String> {
        let docs = self.0.lock().map_err(|e| e.to_string())?;
        docs.get(url).map(|d| d.clone().into_bytes()).ok_or_else(|| "404".to_string())
    }
}

/// The routes: the JSON endpoints, the authorization endpoint, and what its page reads.
///
/// # Errors
/// When `install` didn't run.
pub fn routes(ctx: &AppContext) -> Result<axum::Router> {
    let provider = provider(ctx)?;
    let pages = Arc::new(Pages { ctx: ctx.clone() });
    Ok(axum::Router::new()
        .merge(oauth_provider_axum::endpoints(provider.clone()))
        .merge(oauth_provider_axum::authorize(provider, pages))
        .merge(
            axum::Router::new()
                .route("/api/ui/oauth/authorize", axum::routing::get(page_data))
                .route("/api/ui/me/connections", axum::routing::get(connections).delete(disconnect))
                .with_state(ctx.clone()),
        ))
}

/// The consent form's CSRF token for a signed-in person: tied to their session's user and the server's secret.
fn csrf_token(ctx: &AppContext, user_pid: &str) -> Result<String> {
    use hmac::Mac;
    let secret = &ctx.config.get_jwt_config()?.secret;
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| Error::string(&e.to_string()))?;
    mac.update(b"oauth-consent:");
    mac.update(user_pid.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn query_client_id(parts: &Parts) -> Option<String> {
    let q = parts.uri.query()?;
    url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == "client_id").map(|(_, v)| v.into_owned())
}

fn signed_up_for(parts: &Parts, client_id: &str) -> bool {
    CookieJar::from_headers(&parts.headers).get(SIGNED_UP_COOKIE).is_some_and(|c| c.value() == client_id)
}

/// The cookie that marks a new account as made to connect `client_id`.
#[must_use]
pub fn signed_up_cookie(client_id: &str, secure: bool) -> Cookie<'static> {
    Cookie::build((SIGNED_UP_COOKIE, client_id.to_string()))
        .path("/")
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::seconds(SIGNED_UP_SECONDS))
        .build()
}

/// The `client_id` of a `return_to` that's an authorization request on this site.
#[must_use]
pub fn connecting_client(return_to: &str) -> Option<String> {
    let (path, query) = return_to.split_once('?')?;
    (path == "/oauth/authorize")
        .then(|| {
            url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "client_id").map(|(_, v)| v.into_owned())
        })
        .flatten()
}

/// The scopes to grant for a request to `resource`: `admin` alone on the admin endpoint, and only for staff (`Err`
/// says why not); `mcp` everywhere else, whatever else was asked for.
fn granted_scopes(
    settings: &Settings,
    resource: Option<&str>,
    staff: bool,
) -> std::result::Result<Vec<String>, &'static str> {
    let admin = crate::mcp::admin::resource(settings);
    if resource == Some(admin.as_str()) {
        if staff { Ok(vec![crate::mcp::admin::SCOPE.to_string()]) } else { Err(ADMIN_REFUSAL) }
    } else {
        Ok(vec!["mcp".to_string()])
    }
}

const ADMIN_REFUSAL: &str = "Admin access to all organizations is only for VisualCI staff.";

/// The React app's shell, which renders the authorization page.
fn app_shell() -> Response {
    let html = std::fs::read_to_string("frontend/dist/index.html").unwrap_or_else(|_| {
        // Only where the frontend isn't built (the Rust tests): production images always have it.
        tracing::warn!("frontend/dist/index.html is missing; serving an empty app shell");
        "<!doctype html><meta charset=\"utf-8\"><title>VisualCI</title><div id=\"root\"></div>\n".to_string()
    });
    let mut res = Html(html).into_response();
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    res
}

/// The authorization endpoint's pages and the person, for oauth-provider.
struct Pages {
    ctx: AppContext,
}

#[async_trait]
impl AuthorizeApp for Pages {
    async fn viewer(&self, parts: &mut Parts) -> Option<Viewer> {
        let CurrentUser(user) = CurrentUser::from_request_parts(parts, &self.ctx).await.ok()?;
        let just_signed_up = query_client_id(parts).is_some_and(|c| signed_up_for(parts, &c));
        Some(Viewer { subject: user.pid.to_string(), just_signed_up })
    }

    async fn sign_in(&self, _parts: &mut Parts, _return_to: String, _client: &Client) -> Response {
        app_shell()
    }

    async fn consent_page(&self, _parts: &mut Parts, _page: ConsentPage) -> Response {
        let mut res = app_shell();
        // No `form-action`: Chrome applies it to every redirect after the form posts, and a client's callback may
        // redirect again (Executor's loopback relay sends the code on to its server), which it would block. The CSRF
        // token and the Origin check guard the form.
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("frame-ancestors 'none'"));
        res
    }

    async fn error_page(&self, _parts: &mut Parts, status: StatusCode, _message: &str) -> Response {
        let mut res = app_shell();
        *res.status_mut() = status;
        res
    }

    async fn decision(&self, parts: &mut Parts, form: &HashMap<String, String>) -> Decision {
        let refuse = |status: StatusCode, message: &'static str| {
            Decision::Respond((status, [(header::CACHE_CONTROL, "no-store")], message).into_response())
        };
        let settings = match Settings::from_context(&self.ctx) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(error = %e, "oauth consent: settings unreadable");
                return refuse(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong on our side. Try again.");
            }
        };
        // A second check besides the CSRF token: the form must come from the app's own page. The consent page sends
        // `Referrer-Policy: same-origin`, so a browser posts it with the app's Origin; `null` means it came from
        // somewhere else (a sandboxed frame, a data: page).
        let origin = parts.headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(|o| o.trim_end_matches('/'));
        if let Some(origin) = origin
            && origin != settings.app_url()
        {
            tracing::warn!(origin, expected = settings.app_url(), "oauth consent: form posted from another origin");
            return refuse(StatusCode::FORBIDDEN, "This form came from another site, so it wasn't accepted.");
        }
        let Ok(CurrentUser(user)) = CurrentUser::from_request_parts(parts, &self.ctx).await else {
            // Signed out since the page loaded: back to the request, which offers sign-in again.
            tracing::info!("oauth consent: no session on the decision");
            let mut q = url::form_urlencoded::Serializer::new(String::new());
            for k in oauth_provider::provider::AUTHORIZE_PARAMS {
                if let Some(v) = form.get(k) {
                    q.append_pair(k, v);
                }
            }
            let to = format!("/oauth/authorize?{}", q.finish());
            return Decision::Respond((StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response());
        };
        let pid = user.pid.to_string();
        let expected = match csrf_token(&self.ctx, &pid) {
            Ok(t) => t,
            Err(e) => {
                tracing::error!(error = %e, "oauth consent: couldn't compute the CSRF token");
                return refuse(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong on our side. Try again.");
            }
        };
        if !form.get("csrf").is_some_and(|c| oauth_provider::token::digests_match(c, &expected)) {
            tracing::warn!(user = %pid, sent = form.contains_key("csrf"), "oauth consent: CSRF token didn't match");
            return refuse(
                StatusCode::FORBIDDEN,
                "This page was opened for a different sign-in. Reload it and approve again.",
            );
        }
        match form.get("decision").map(String::as_str) {
            Some("approve") => match granted_scopes(&settings, form.get("resource").map(String::as_str), user.staff) {
                Ok(scopes) => Decision::Approve { subject: pid, scopes: Some(scopes) },
                Err(why) => refuse(StatusCode::FORBIDDEN, why),
            },
            _ => Decision::Deny,
        }
    }

    async fn finish(&self, parts: &mut Parts, _client: &Client, _approved: bool, mut response: Response) -> Response {
        if CookieJar::from_headers(&parts.headers).get(SIGNED_UP_COOKIE).is_some() {
            let gone = Cookie::build((SIGNED_UP_COOKIE, "")).path("/").max_age(time::Duration::ZERO).build();
            if let Ok(v) = HeaderValue::from_str(&gone.to_string()) {
                response.headers_mut().append(header::SET_COOKIE, v);
            }
        }
        response
    }
}

/// What the authorization page shows, for the same query as `/oauth/authorize`: an error, the sign-in step, or the
/// consent step with everything its form posts back.
async fn page_data(State(ctx): State<AppContext>, RawQuery(raw): RawQuery, mut parts: Parts) -> Result<Response> {
    let provider = provider(&ctx)?;
    let settings = Settings::from_context(&ctx)?;
    let p = match oauth_provider::parse_params(raw.as_deref().unwrap_or_default()) {
        Ok(p) => p,
        Err(message) => return format::json(json!({ "status": "error", "message": message })),
    };
    let req = match provider.authorization(&p).await {
        Ok(r) => r,
        Err(e) => return format::json(json!({ "status": "error", "message": e.message })),
    };
    let screen = provider.consent(&req);
    let (verdict, source, lookalike_of) = match &screen.verdict {
        Verdict::Verified { source } => ("verified", Some(source.clone()), None),
        Verdict::Lookalike { of, source } => ("lookalike", source.clone(), Some(of.clone())),
        Verdict::Unreviewed { source } => ("unreviewed", source.clone(), None),
        _ => ("unreviewed", None, None),
    };
    let app = json!({
        "name": req.client.name,
        "verdict": verdict,
        "source": source,
        "lookalike_of": lookalike_of,
        "about": screen.about("VisualCI"),
        "warning": screen.warning(),
    });
    let Ok(CurrentUser(user)) = CurrentUser::from_request_parts(&mut parts, &ctx).await else {
        let return_to = req.return_to(&format!("{}/oauth/authorize", settings.app_url()));
        let forges: Vec<&str> = crate::forge::Forge::all(&settings).iter().map(|f| f.kind().as_str()).collect();
        let dev_login = settings.dev_login && ctx.environment != Environment::Production;
        return format::json(json!({ "status": "sign_in", "app": app, "return_to": return_to, "forges": forges,
            "dev_login": dev_login }));
    };
    let scopes = match granted_scopes(&settings, Some(req.resource.as_str()), user.staff) {
        Ok(s) => s,
        Err(why) => return format::json(json!({ "status": "error", "message": why })),
    };
    let pid = user.pid.to_string();
    format::json(json!({
        "status": "consent",
        "app": app,
        "scopes": scopes,
        "account": { "name": user.name, "email": user.email,
            "login": crate::models::identities::login_of(&ctx.db, user.id).await?, "avatar_url": user.avatar_url },
        "just_signed_up": signed_up_for(&parts, &req.client.client_id),
        "hidden": req.params,
        "csrf": csrf_token(&ctx, &pid)?,
    }))
}

/// The apps connected to the signed-in user (a refresh token that still works), for the account page.
async fn connections(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    use oauth_provider::Storage;
    let provider = provider(&ctx)?;
    let list = provider
        .storage()
        .connections(&user.pid.to_string(), provider.now())
        .await
        .map_err(|e| Error::string(&e.to_string()))?;
    let apps: Vec<serde_json::Value> = list
        .into_iter()
        .map(|c| {
            json!({
                "client_id": c.client_id,
                "name": c.name,
                "verified": provider.config().known(&c.client_id).is_some(),
                "connected_at": c.connected_at.to_rfc3339(),
                "last_used_at": c.last_used_at.map(|t| t.to_rfc3339()),
            })
        })
        .collect();
    format::json(json!({ "connections": apps }))
}

#[derive(serde::Deserialize)]
struct DisconnectParams {
    client_id: String,
}

/// Ends every connection of one app to the signed-in user: its tokens stop working at once.
async fn disconnect(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    axum::extract::Query(p): axum::extract::Query<DisconnectParams>,
) -> Result<Response> {
    use oauth_provider::Storage;
    let provider = provider(&ctx)?;
    let revoked = provider
        .storage()
        .disconnect(&user.pid.to_string(), &p.client_id, provider.now())
        .await
        .map_err(|e| Error::string(&e.to_string()))?;
    format::json(json!({ "revoked": revoked }))
}

/// An MCP request's OAuth grant: the client that acts for the user, for recording who did what.
#[derive(Debug, Clone)]
pub struct OAuthClient {
    pub client_id: String,
}
