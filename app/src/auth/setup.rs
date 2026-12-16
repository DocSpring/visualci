//! The "Set up VisualCI" checklist (sc-8900, ported from today's server): each step ticks itself from what has actually
//! happened, with no "mark done". It shows until it's complete; an organization's admins can hide it or show it again
//! at any time, complete or not (`organizations.setup_shown`, `NULL` until one of them chooses).

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Role;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/setup", update);
}

/// The steps, in order. Installing the GitHub App makes the projects (sc-9027), so it comes first; then the coding agent,
/// which adds VisualCI to CI over MCP. Someone signed in only with GitLab gets [`GITLAB_FIRST`] in its place, and
/// someone signed in only with Codeberg (or a Forgejo) [`FORGEJO_FIRST`].
pub const STEPS: &[&str] = &["install_github_app", "connect_agent", "add_to_ci", "review_changes"];

/// The first step for someone signed in only with GitLab: adding a GitLab project, on the Add repositories page (a
/// GitLab sign-up was offered the GitHub App, 10 Dec 2026). Done once the organization has a GitLab project.
pub const GITLAB_FIRST: &str = "add_gitlab_project";

/// The first step for someone signed in only with Codeberg or a Forgejo: adding a repository, on the Add repositories
/// page (which is Codeberg's for them). Done once the organization has a Forgejo project.
pub const FORGEJO_FIRST: &str = "add_forgejo_project";

/// The checklist as agents read it (MCP's `whoami` and `get_organization`): [`state`] without `complete`. That says a
/// build was approved somewhere in the organization, which an agent read as this repository being set up (stranger
/// run 3: `complete: true` while the repository it was setting up had no project). `next` is null once every step
/// is done; the agent checks its own repository's project with `get_project`.
///
/// # Errors
/// On a database error.
pub async fn for_agents(org_id: i64, user_pid: Option<laravel::str::Uuid>) -> laravel::Result<Value> {
    let mut setup = state(org_id, user_pid).await?;
    if let Some(fields) = setup.as_object_mut() {
        fields.remove("complete");
    }
    Ok(setup)
}

/// The checklist for an organization as `user_pid` sees it (a connected agent is per person: an MCP connection, or a
/// personal token that has been used; with no person, such as a project token, it isn't done): each step and whether
/// it's done, the next one (the coding agent's is passed over once a later step is done), whether it's complete (a
/// build has been approved) and whether it shows: an admin's choice, else until it's complete. Callers check first
/// that the person may see the organization: this reads it as asked.
///
/// # Errors
/// On a database error.
pub async fn state(org_id: i64, user_pid: Option<laravel::str::Uuid>) -> laravel::Result<Value> {
    // An OAuth token's subject is the person's pid as text; the users table is matched on the uuid, by its index
    let subject = user_pid.map(|p| p.to_string());
    let row = db::query!(
        "SELECT \
           {subject}::text IS NOT NULL AND ( \
             EXISTS (SELECT 1 FROM oauth_tokens t WHERE t.subject = {subject}) \
             OR EXISTS (SELECT 1 FROM user_tokens ut JOIN users u ON u.id = ut.user_id \
                        WHERE u.pid = {subject}::uuid AND ut.last_used_at IS NOT NULL)) AS connect_agent, \
           (EXISTS (SELECT 1 FROM projects WHERE organization_id = {org_id} AND forge_installation IS NOT NULL) \
            OR EXISTS (SELECT 1 FROM github_installations WHERE organization_id = {org_id} AND deleted_at IS NULL)) \
             AS install_github_app, \
           EXISTS (SELECT 1 FROM projects WHERE organization_id = {org_id} AND forge = 'gitlab') AS add_gitlab_project, \
           EXISTS (SELECT 1 FROM projects WHERE organization_id = {org_id} AND forge = 'forgejo') AS add_forgejo_project, \
           EXISTS (SELECT 1 FROM reviews r JOIN builds b ON b.id = r.build_id JOIN projects p ON p.id = b.project_id \
                   WHERE p.organization_id = {org_id} AND r.action = 'approve') AS review_changes, \
           (SELECT setup_shown FROM organizations WHERE id = {org_id}) AS shown, \
           (SELECT slug FROM organizations WHERE id = {org_id}) AS slug"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::Error::msg("no setup row"))?;
    let user_id: Option<i64> = match &subject {
        Some(pid) => db::query!("SELECT id FROM users WHERE pid = {pid}::uuid").scalar().await?,
        None => None,
    };
    // The forges they signed in with: no GitHub, so the first step is their forge's (as the Add repositories page
    // decides: GitLab when they have it, else Codeberg)
    let forges: Vec<String> = match user_id {
        Some(id) => db::query!("SELECT DISTINCT forge FROM identities WHERE user_id = {id}")
            .select()
            .await?
            .iter()
            .map(|r| r.try_get::<String>("forge"))
            .collect::<laravel::Result<_>>()?,
        None => Vec::new(),
    };
    let has = |forge: &str| forges.iter().any(|f| f == forge);
    let first = match (has("github"), has("gitlab"), has("forgejo")) {
        (false, true, _) => GITLAB_FIRST,
        (false, false, true) if crate::config::forgejo_sign_in() => FORGEJO_FIRST,
        _ => "install_github_app",
    };
    let mut steps = Vec::new();
    for key in STEPS {
        let key = if *key == "install_github_app" { first } else { *key };
        let done = if key == "add_to_ci" { ci_build_seen(org_id).await? } else { row.try_get::<bool>(key)? };
        steps.push((key, done));
    }
    // The first step left, except the coding agent's once a later step is done: someone who added VisualCI to CI
    // themselves goes on to the review, and the agent step stays offered without holding it back
    let later_done = |i: usize| steps[i + 1..].iter().any(|(_, done)| *done);
    let next = steps
        .iter()
        .enumerate()
        .find(|(i, (key, done))| !done && !(*key == "connect_agent" && later_done(*i)))
        .map(|(_, (key, _))| *key);
    let complete = steps.last().is_some_and(|(_, done)| *done);
    // The person's installations of the App (an offer to set one up that isn't yet), and what setting up this
    // organization's installations did (the repositories they couldn't add, and why)
    let (offers, github_sync) = match user_id {
        Some(id) => {
            (crate::forge::installations::offers(id).await?, crate::forge::sign_in_sync::state(id).await?.as_str())
        }
        None => (Vec::new(), "done"),
    };
    let set_up = db::query!(
        "SELECT installation_id, account_login, setup_result::text AS result FROM github_installations \
         WHERE organization_id = {org_id} AND deleted_at IS NULL ORDER BY lower(account_login)"
    )
    .select()
    .await?
    .iter()
    .map(|r| {
        let result: Option<String> = r.try_get("result")?;
        Ok(json!({
            "installation_id": r.try_get::<String>("installation_id")?,
            "account_login": r.try_get::<String>("account_login")?,
            "result": result.and_then(|t| serde_json::from_str::<Value>(&t).ok()),
        }))
    })
    .collect::<laravel::Result<Vec<_>>>()?;
    let mut setup = json!({
        "steps": steps.iter().map(|(key, done)| json!({ "key": key, "done": done })).collect::<Vec<_>>(),
        "next": next,
        "complete": complete,
        "shown": row.try_get::<Option<bool>>("shown")?.unwrap_or(!complete),
        // A full address: agents pass it on from MCP answers, where a path leads nowhere
        "install_url": format!("{}/github/install", crate::http::api::builds::app_url()),
        "installations": offers,
        // How the listing after their last GitHub sign-in is going (`sign_in_sync::State`): the offers above wait for it
        "github_sync": github_sync,
        "github": set_up,
    });
    if first != "install_github_app" {
        // Where an agent sends someone whose next step is adding a GitLab project or a Codeberg repository: the Add
        // repositories page, which is their forge's for them
        let slug: String = row.try_get("slug")?;
        let field = if first == GITLAB_FIRST { "gitlab_url" } else { "forgejo_url" };
        setup[field] = json!(format!("{}/{slug}/repositories", crate::http::api::builds::app_url()));
    }
    Ok(setup)
}

/// Whether the organization has a build that came from CI (`add_to_ci`): [`ci_build_seen_in`] its projects.
///
/// # Errors
/// On a database error.
pub async fn ci_build_seen(org_id: i64) -> laravel::Result<bool> {
    ci_build_seen_in(Some(org_id), None).await
}

/// Whether a build came from CI in the organization, or in the one project. A build's `mode` isn't enough: MCP's
/// `create_build` makes `ci` builds by default, and `visualci publish --mode ci` can run on a laptop. What CI sends
/// is a `provider` in `environment_info`: the CLI names it whenever it runs in CI (null when only `CI=true` says so),
/// and the fork and OIDC endpoints name `github`. Outside CI the CLI sends the user and machine instead, and an agent
/// over MCP sends nothing. A project whose builds were all sent by hand still shows how to add VisualCI to CI.
///
/// # Errors
/// On a database error.
pub async fn ci_build_seen_in(org_id: Option<i64>, project_id: Option<i64>) -> laravel::Result<bool> {
    let seen: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM builds b JOIN projects p ON p.id = b.project_id \
           WHERE (p.organization_id = {org_id} OR p.id = {project_id}) AND b.mode = 'ci' \
             AND b.environment_info -> 'provider' IS NOT NULL)"
    )
    .scalar()
    .await?;
    Ok(seen.unwrap_or(false))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SetupInput {
    shown: bool,
}

/// `POST /api/ui/orgs/{org}/setup` (admins): show the checklist or hide it, complete or not.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<SetupInput>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT o.id, m.role FROM organizations o \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE o.id IN (SELECT id FROM organizations WHERE slug = {org} UNION ALL \
           SELECT organization_id FROM previous_organization_slugs WHERE slug = {org})"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let org_id: i64 = row.try_get("id")?;
    match row.try_get::<Option<String>>("role")?.as_deref().and_then(Role::parse) {
        Some(Role::Admin) => {}
        Some(_) => return Err(laravel::abort_with(403, "only admins can change the setup checklist")),
        None => return Err(laravel::abort(404)),
    }
    let shown = p.shown;
    db::query!("UPDATE organizations SET setup_shown = {shown}, updated_at = now() WHERE id = {org_id}")
        .update()
        .await?;
    Ok(Json(state(org_id, Some(user.pid)).await?))
}
