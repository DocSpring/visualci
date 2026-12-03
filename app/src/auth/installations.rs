//! Setting up the GitHub App from the app (sc-9027, onboarding).
//!
//! - `GET /github/install` sends someone to install the App, with a `state` kept in their session.
//! - `GET /github/setup?installation_id=…&state=…` is the App's Setup URL: GitHub sends people there after they
//!   install it, with that `state`. Someone signed out signs in first and comes back; an installation their account
//!   can't reach yet sends them through GitHub's sign-in once more, which refreshes the list. With the session's
//!   `state`, [`set_up`](installations::set_up) gives it an organization and projects, and they land on the
//!   organization's page with the next step (adding VisualCI to CI) open. Without it (a link from another site), it
//!   changes nothing: they land on their own organization's page, where the checklist offers the installation and a
//!   click sets it up.
//! - `POST /api/ui/installations/{id}/setup` is that click: it sets up an installation the checklist offers ("already
//!   installed on X: set it up"), and answers what it did as JSON.

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;
use laravel::session::Session;

use crate::config::GithubApp;
use crate::forge::github_app;
use crate::forge::installations::{self, SetUp};
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.get("/github/install", install);
    route.get("/github/setup", setup_page);
    route.post("/api/ui/installations/{id}/setup", setup);
}

/// The session key holding the `state` sent to GitHub with an install.
const STATE: &str = "github.install_state";

#[laravel::query]
pub struct SetupQuery {
    installation_id: Option<String>,
    /// What `/github/install` sent GitHub, back from it.
    state: Option<String>,
    /// Set on the way back from the sign-in that refreshed their installations, so it happens once.
    refreshed: Option<String>,
}

/// Where the organization's page opens after a set-up: the next step, adding VisualCI to CI.
#[must_use]
pub fn landing(outcome: &SetUp) -> String {
    format!("/{}?setup=add_to_ci&installation={}", outcome.organization, outcome.installation_id)
}

/// `GET /github/install`: off to GitHub to install the App, with a `state` that brings the set-up back to this
/// browser's session.
pub async fn install(session: Session) -> Redirect {
    let state = laravel::str::random(32);
    session.put(STATE, state.clone());
    Redirect::to(format!("{}?state={state}", github_app::install_url()))
}

/// Back to this page after signing in with GitHub. The ID is digits and the state letters and digits, so both are
/// safe in the URL as they are.
fn through_sign_in(installation_id: &str, state: Option<&str>) -> Redirect {
    let state = state
        .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or(String::new(), |s| format!("%26state%3D{s}"));
    Redirect::to(format!(
        "/auth/github?return_to=%2Fgithub%2Fsetup%3Finstallation_id%3D{installation_id}{state}%26refreshed%3D1"
    ))
}

/// `GET /github/setup`: GitHub's redirect after someone installs the App.
pub async fn setup_page(
    auth: Auth<User>,
    app: laravel::config::Section<GithubApp>,
    session: Session,
    Query(q): Query<SetupQuery>,
) -> laravel::Result<laravel::http::Response> {
    // GitHub sends no installation ID when an organization's owner still has to approve the request
    let Some(id) =
        q.installation_id.filter(|i| !i.is_empty() && i.len() <= 20 && i.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Ok(page(
            "Waiting for GitHub",
            "GitHub hasn't installed the VisualCI GitHub App yet: an owner of the organization may need to approve \
             the request. Once they have, come back and set it up from your organization's page.",
        ));
    };
    let Some(user) = auth.user().await? else {
        return Ok(laravel::http::Response::new(through_sign_in(&id, q.state.as_deref())));
    };
    if !installations::reachable(user.id, &id).await? {
        if q.refreshed.is_none() {
            return Ok(laravel::http::Response::new(through_sign_in(&id, q.state.as_deref())));
        }
        return Ok(page(
            "That installation isn't yours",
            "Your GitHub account can't reach this installation of the VisualCI GitHub App. Sign in to VisualCI with \
             the GitHub account that installed it.",
        ));
    }
    // Only the install this browser started sets anything up from a GET; anything else asks for a click first
    let expected: Option<String> = session.pull(STATE);
    if expected.is_none() || expected != q.state {
        let user_id = user.id;
        let personal: Option<String> = laravel::db::query!(
            "SELECT o.slug FROM users u JOIN organizations o ON o.id = u.personal_organization_id WHERE u.id = {user_id}"
        )
        .scalar()
        .await?;
        let to = personal.map_or_else(|| "/".to_string(), |slug| format!("/{slug}?setup=install_github_app"));
        return Ok(laravel::http::Response::new(Redirect::to(to)));
    }
    match installations::set_up(&app, &user, &id).await {
        Ok(outcome) => Ok(laravel::http::Response::new(Redirect::to(landing(&outcome)))),
        Err(e) if e.status().is_client_error() => Ok(page("Couldn't set VisualCI up", &e.to_string())),
        Err(e) => Err(e),
    }
}

/// `POST /api/ui/installations/{id}/setup`: set up an installation the person can reach. Answers what it did, and
/// where to go next (`landing`).
pub async fn setup(
    Authenticated(user): Authenticated<User>,
    app: laravel::config::Section<GithubApp>,
    Params(id): Params<String>,
) -> laravel::Result<Json<serde_json::Value>> {
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(laravel::abort(404));
    }
    let outcome = installations::set_up(&app, &user, &id).await?;
    let mut body = serde_json::to_value(&outcome).map_err(|e| laravel::Error::msg(e.to_string()))?;
    body["landing"] = landing(&outcome).into();
    Ok(Json(body))
}

/// A one-message page, in the sign-in page's style.
fn page(title: &str, message: &str) -> laravel::http::Response {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width, initial-scale=1\"><title>{t} · VisualCI</title><style>body{{font:16px/1.5 \
         system-ui,sans-serif;margin:0;min-height:100vh;display:grid;place-items:center;padding:16px;color:#1a1a1a;\
         background:#fff}}@media (prefers-color-scheme:dark){{body{{color:#eee;background:#111}}a{{color:#9cf}}}}\
         main{{max-width:34rem}}h1{{font-size:1.25rem;margin:0 0 8px}}p{{margin:0 0 12px}}</style></head><body><main>\
         <h1>{t}</h1><p>{m}</p><p><a href=\"/\">Go to VisualCI</a></p></main></body></html>",
        t = esc(title),
        m = esc(message)
    );
    laravel::http::Response::new(laravel::view::Html::raw(html))
}
