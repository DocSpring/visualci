//! Setting up the GitHub App from the app (sc-9027, onboarding).
//!
//! - `GET /github/install` sends someone to install the App, with a `state` kept in their session. Someone signed in
//!   whose GitHub accounts already have it goes to their repository picker instead: GitHub's install page would only
//!   send them to the App's settings, behind a password prompt. `GET /github/install/another` always goes to GitHub
//!   (the app's "Install on another account" and "Add a GitHub organization").
//! - `GET /github/setup?installation_id=…&state=…` is the App's Setup URL: GitHub sends people there after they
//!   install it, with that `state`. Someone signed out signs in first and comes back; an installation their account
//!   can't reach yet sends them through GitHub's sign-in once more, which refreshes the list. With the session's
//!   `state`, [`set_up`](installations::set_up) gives it an organization (no projects), and they land on the
//!   repository picker, where they choose which repositories become projects. Without it (a link from another site), it
//!   changes nothing: they land on their own organization's page, where the checklist offers the installation and a
//!   click sets it up.
//! - `POST /api/ui/installations/{id}/setup` is that click: it sets up an installation the checklist offers ("already
//!   installed on X: set it up"), and answers what it did as JSON.
//! - `GET /api/ui/orgs/{org}/repositories?q=…&page=…` is the picker (admins): the repositories the person can reach
//!   through the organization's installations, from their last GitHub sign-in, with no GitHub call. `POST` with
//!   `repository_ids` makes the chosen ones into projects through a queued job; `GET
//!   /api/ui/orgs/{org}/repository-imports/{id}` is its progress, and `POST …/retry` tries one that stopped on an
//!   error again, from the repository it stopped on.
//! - `POST /api/ui/github/sync` lists what their GitHub sign-in reaches again, after a listing failed: 202, or 409
//!   `sign_in_again` when the token from their sign-in has expired.

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;
use laravel::session::Session;

use crate::config::GithubApp;
use crate::forge::github_app;
use crate::forge::installations::{self, SetUp};
use crate::forge::sign_in_sync::{self, State};
use crate::http::panel::Panel;
use crate::models::User;
use crate::onboarding::{self, SetupOutcome as Outcome};

pub fn routes(route: &mut Router) {
    route.get("/github/install", install);
    route.get("/github/install/another", install_another);
    route.get("/github/setup", setup_page);
    route.post("/api/ui/installations/{id}/setup", setup);
    route.get("/api/ui/orgs/{org}/repositories", picker);
    route.post("/api/ui/orgs/{org}/repositories", import);
    route.get("/api/ui/orgs/{org}/repository-imports/{id}", import_progress);
    route.post("/api/ui/orgs/{org}/repository-imports/{id}/retry", retry_import);
    route.post("/api/ui/github/sync", sync_again);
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

/// Where a set-up lands: the organization's repository picker.
#[must_use]
pub fn landing(outcome: &SetUp) -> String {
    format!("/{}/repositories?installation={}", outcome.organization, outcome.installation_id)
}

/// `GET /github/install`: off to GitHub to install the App, with a `state` that brings the set-up back to this
/// browser's session; or, for someone signed in whose accounts already have it, to their repository picker
/// ([`already_installed`]).
pub async fn install(auth: Auth<User>, session: Session) -> laravel::Result<Redirect> {
    if let Some(user) = auth.user().await? {
        if let Some(to) = already_installed(user.id, &session).await? {
            return Ok(Redirect::to(to));
        }
        // For the stuck alert: on to GitHub's page
        crate::onboarding::note(user.id, crate::onboarding::Step::InstallClicked).await;
    }
    Ok(install_another(session).await)
}

/// `GET /github/install/another`: always off to GitHub's install page, to install the App on another account.
pub async fn install_another(session: Session) -> Redirect {
    let state = laravel::str::random(32);
    session.put(STATE, state.clone());
    Redirect::to(format!("{}?state={state}", github_app::install_url()))
}

/// Where someone whose GitHub accounts already have the App goes instead of GitHub: the picker of the one organization
/// its installations are set up for; one installation not set up yet, through [`setup_page`] (which sets it up and
/// lands on its picker); several organizations, the list of them. `None` when they have none.
async fn already_installed(user_id: i64, session: &Session) -> laravel::Result<Option<String>> {
    let offers = installations::offers(user_id).await?;
    let mut orgs: Vec<&str> = offers.iter().filter_map(|o| o["organization"].as_str()).collect();
    orgs.sort_unstable();
    orgs.dedup();
    let unset: Vec<&str> =
        offers.iter().filter(|o| o["organization"].is_null()).filter_map(|o| o["installation_id"].as_str()).collect();
    Ok(match (orgs.as_slice(), unset.as_slice()) {
        ([], []) => None,
        ([org], []) => Some(format!("/{org}/repositories")),
        ([], [id]) => {
            let state = laravel::str::random(32);
            session.put(STATE, state.clone());
            Some(format!("/github/setup?installation_id={id}&state={state}"))
        }
        _ => Some("/".to_string()),
    })
}

/// Back to this page after signing in with GitHub. The ID is digits and the state letters and digits, so both are
/// safe in the URL as they are.
fn sign_in_url(installation_id: &str, state: Option<&str>) -> String {
    let state = state
        .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or(String::new(), |s| format!("%26state%3D{s}"));
    format!("/auth/github?return_to=%2Fgithub%2Fsetup%3Finstallation_id%3D{installation_id}{state}%26refreshed%3D1")
}

fn through_sign_in(installation_id: &str, state: Option<&str>) -> Redirect {
    Redirect::to(sign_in_url(installation_id, state))
}

/// `GET /github/setup`: GitHub's redirect after someone installs the App. Where it leaves someone signed in is
/// recorded for the stuck alert ([`Outcome`]).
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
        if let Some(user) = auth.user().await? {
            onboarding::setup_reached(user.id, None, &Outcome::Approval).await;
        }
        return Ok(page(
            "Waiting for GitHub",
            "GitHub hasn't installed the VisualCI GitHub App yet: an owner of the organization may need to approve \
             the request. Once they have, come back and set it up from your organization's page.",
        ));
    };
    let Some(user) = auth.user().await? else {
        return Ok(laravel::http::Response::new(through_sign_in(&id, q.state.as_deref())));
    };
    let mut known = installations::reachable(user.id, &id).await?;
    // Back from the sign-in that refreshes their installations: its listing runs after it (`sign_in_sync`), so wait
    // for it while it hasn't found this one yet
    if q.refreshed.is_some() && !(known && installations::knows_repositories(user.id, &id).await?) {
        match sign_in_sync::state(user.id).await? {
            State::Syncing => {
                onboarding::setup_reached(user.id, Some(&id), &Outcome::Listing).await;
                return Ok(waiting_page());
            }
            State::Failed | State::SignInAgain => {
                let error = Outcome::Error("Couldn't read your GitHub repositories".into());
                onboarding::setup_reached(user.id, Some(&id), &error).await;
                let again = sign_in_url(&id, q.state.as_deref());
                return Ok(Panel::new("Couldn't read your GitHub repositories")
                    .message("GitHub didn't list your installations of the VisualCI GitHub App this time.")
                    .action(&again, "Try again")
                    .action("/", "Go to VisualCI")
                    .response());
            }
            State::Done => known = installations::reachable(user.id, &id).await?,
        }
    }
    // Reachable only through the `installation` webhook (they installed it): sign in once more for its repositories
    if known && q.refreshed.is_none() && !installations::knows_repositories(user.id, &id).await? {
        onboarding::setup_reached(user.id, Some(&id), &Outcome::SignInAgain).await;
        return Ok(laravel::http::Response::new(through_sign_in(&id, q.state.as_deref())));
    }
    if !known {
        if q.refreshed.is_none() {
            onboarding::setup_reached(user.id, Some(&id), &Outcome::SignInAgain).await;
            return Ok(laravel::http::Response::new(through_sign_in(&id, q.state.as_deref())));
        }
        onboarding::setup_reached(user.id, Some(&id), &Outcome::Error("That installation isn't yours".into())).await;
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
        onboarding::setup_reached(user_id, Some(&id), &Outcome::OrgPage).await;
        return Ok(laravel::http::Response::new(Redirect::to(to)));
    }
    match installations::set_up(&app, &user, &id).await {
        Ok(outcome) => {
            onboarding::setup_reached(user.id, Some(&id), &Outcome::SetUp).await;
            Ok(laravel::http::Response::new(Redirect::to(landing(&outcome))))
        }
        Err(e) => {
            let error = Outcome::Error(format!("Couldn't set VisualCI up: {e}"));
            onboarding::setup_reached(user.id, Some(&id), &error).await;
            if e.status().is_client_error() { Ok(page("Couldn't set VisualCI up", &e.to_string())) } else { Err(e) }
        }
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

/// A one-message page, with the way back to the app.
fn page(title: &str, message: &str) -> laravel::http::Response {
    Panel::new(title).message(message).action("/", "Go to VisualCI").response()
}

/// The page shown while the listing after their sign-in runs: it loads itself again every second.
fn waiting_page() -> laravel::http::Response {
    Panel::new("Finding your GitHub repositories…").message("This takes a few seconds.").waiting(1).response()
}

/// The organization's ID, for an admin of it (404 for anyone else, so it doesn't say the organization exists).
async fn admin_of(user: &User, org: &str) -> laravel::Result<i64> {
    let user_id = user.id;
    let row = laravel::db::query!(
        "SELECT o.id, m.role FROM organizations o \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE o.id IN (SELECT id FROM organizations WHERE slug = {org} UNION ALL \
           SELECT organization_id FROM previous_organization_slugs WHERE slug = {org})"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    match row.try_get::<Option<String>>("role")?.as_deref().and_then(crate::auth::Role::parse) {
        Some(crate::auth::Role::Admin) => Ok(row.try_get("id")?),
        Some(_) => Err(laravel::abort_with(403, "only the organization's admins add repositories")),
        None => Err(laravel::abort(404)),
    }
}

#[derive(serde::Deserialize)]
pub struct PickerQuery {
    /// Only this installation's repositories.
    installation: Option<String>,
    q: Option<String>,
    page: Option<i64>,
}

/// `GET /api/ui/orgs/{org}/repositories` (admins): a page of the repository picker.
pub async fn picker(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    axum::extract::Query(q): axum::extract::Query<PickerQuery>,
) -> laravel::Result<Json<serde_json::Value>> {
    let org_id = admin_of(&user, &org).await?;
    let query: String = q.q.unwrap_or_default().chars().take(100).collect();
    Ok(Json(installations::picker(user.id, org_id, q.installation.as_deref(), &query, q.page.unwrap_or(1)).await?))
}

#[laravel::input]
#[validate(authenticated)]
pub struct ImportInput {
    repository_ids: Vec<String>,
}

/// `POST /api/ui/orgs/{org}/repositories` (admins): make the chosen repositories into projects, in the background.
/// Answers the pick's progress.
pub async fn import(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<ImportInput>,
) -> laravel::Result<Json<serde_json::Value>> {
    let org_id = admin_of(&user, &org).await?;
    let id = installations::import(&user, org_id, &p.repository_ids).await?;
    Ok(Json(installations::import_state(org_id, id).await?))
}

/// `GET /api/ui/orgs/{org}/repository-imports/{id}` (admins): a pick's progress.
pub async fn import_progress(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, i64)>,
) -> laravel::Result<Json<serde_json::Value>> {
    let org_id = admin_of(&user, &org).await?;
    let state = installations::import_state(org_id, id).await?;
    if state.is_null() {
        return Err(laravel::abort(404));
    }
    Ok(Json(state))
}

/// `POST /api/ui/orgs/{org}/repository-imports/{id}/retry` (admins): try a pick that stopped on an error again. 404
/// for a pick that didn't stop.
pub async fn retry_import(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, i64)>,
) -> laravel::Result<Json<serde_json::Value>> {
    let org_id = admin_of(&user, &org).await?;
    let state = installations::retry_import(org_id, id).await?;
    if state.is_null() {
        return Err(laravel::abort(404));
    }
    Ok(Json(state))
}

/// `POST /api/ui/github/sync`: list what their GitHub sign-in reaches again (the picker's "Try again"). 409 with
/// `sign_in_again` when the token from their sign-in has expired, so they sign in again instead.
pub async fn sync_again(Authenticated(user): Authenticated<User>) -> laravel::Result<laravel::http::Response> {
    if crate::forge::github::user_token(user.id).await.is_none() {
        return Ok(laravel::http::Response::new(Json(serde_json::json!({
            "error": "sign_in_again",
            "message": "Sign in with GitHub again to list your repositories",
        })))
        .with_status(409));
    }
    let limit = laravel::rate_limit::Limit::per_minute(6);
    if laravel::rate_limit::attempt(&format!("github-sync:{}", user.id), limit).await?.is_err() {
        return Err(laravel::abort_with(429, "too many tries: try again in a minute"));
    }
    sign_in_sync::request(user.id).await?;
    Ok(laravel::http::Response::new(Json(serde_json::json!({ "sync": "syncing" }))).with_status(202))
}
