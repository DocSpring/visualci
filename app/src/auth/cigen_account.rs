//! cigen's pass store on the account page (sc-9205; `domain::cigen_account` has the rules): the GitHub owners whose
//! passes the signed-in person sees, each with its usage and repositories; a repository's passes; why a job ran;
//! purges; and trusted refs. Someone who doesn't see an owner gets a 404 for it, and someone who sees but doesn't
//! manage it a 403 for a change.

use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::domain::cigen_account::{self as account, Owner, Purge};
use crate::domain::cigen_store::Settings;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/me/cigen", owners);
    route.get("/api/ui/me/cigen/{owner}/repositories/{repository}/passes", passes);
    route.get("/api/ui/me/cigen/{owner}/repositories/{repository}/why", why);
    route.post("/api/ui/me/cigen/{owner}/purge", purge);
    route.put("/api/ui/me/cigen/{owner}/repositories/{repository}/trusted-refs", set_trusted);
}

/// The owner, when the person sees it (else a 404), and may change it if `change` names the change (else a 403).
async fn seen(user: &User, owner: &str, change: Option<&str>) -> laravel::Result<Owner> {
    let id = owner.parse::<i64>().map_err(|_| laravel::abort(404))?;
    let owner = account::owner(user.id, id).await?.ok_or_else(|| laravel::abort(404))?;
    match change {
        Some(change) if !owner.manage => {
            Err(laravel::abort_with(403, format!("only {}'s admins can {change}", owner.login)))
        }
        _ => Ok(owner),
    }
}

/// The repository, when it holds a live pass of the owner's (else a 404).
async fn repository(owner: &Owner, repository: &str) -> laravel::Result<i64> {
    let id = repository.parse::<i64>().map_err(|_| laravel::abort(404))?;
    if account::holds(owner.id, id).await? { Ok(id) } else { Err(laravel::abort(404)) }
}

/// `GET /api/ui/me/cigen`: each owner the person sees that holds passes, with its usage and repositories, their own
/// account first. `owners` is empty for someone with none.
pub async fn owners(
    Authenticated(user): Authenticated<User>,
    settings: Section<Settings>,
) -> laravel::Result<Json<Value>> {
    let mut list = Vec::new();
    for owner in account::owners(user.id).await? {
        let summary = account::summary(&owner, settings.passes_per_owner).await?;
        if summary["passes"].as_i64().unwrap_or(0) > 0 {
            list.push(summary);
        }
    }
    Ok(Json(json!({ "owners": list })))
}

#[laravel::query]
pub struct PassesQuery {
    job: Option<String>,
}

/// `GET /api/ui/me/cigen/{owner}/repositories/{repository}/passes?job=`: the repository's newest passes, one job's
/// when `job` is given.
pub async fn passes(
    Authenticated(user): Authenticated<User>,
    Params((owner, repo)): Params<(String, String)>,
    Query(q): Query<PassesQuery>,
) -> laravel::Result<Json<Value>> {
    let owner = seen(&user, &owner, None).await?;
    let repo = repository(&owner, &repo).await?;
    let job = q.job.filter(|j| !j.is_empty());
    Ok(Json(account::passes(owner.id, repo, job.as_deref()).await?))
}

#[laravel::query]
pub struct WhyQuery {
    key: String,
}

/// `GET /api/ui/me/cigen/{owner}/repositories/{repository}/why?key=`: why a job with that key ran.
pub async fn why(
    Authenticated(user): Authenticated<User>,
    Params((owner, repo)): Params<(String, String)>,
    Query(q): Query<WhyQuery>,
) -> laravel::Result<Json<Value>> {
    let owner = seen(&user, &owner, None).await?;
    let repo = repository(&owner, &repo).await?;
    let key = q.key.trim();
    if !crate::domain::cigen_store::valid_key(key) {
        return Err(laravel::abort_with(
            422,
            "paste a key as cigen prints it: cigen/<scheme>/<generation>/<job>/<hash>",
        ));
    }
    Ok(Json(account::why(owner.id, repo, key).await?))
}

#[laravel::input]
#[validate(authenticated)]
pub struct PurgeInput {
    repository_id: Option<String>,
    job: Option<String>,
    prefix: Option<String>,
}

/// `POST /api/ui/me/cigen/{owner}/purge`: delete the owner's passes, one repository's, or one job's or key prefix's
/// in a repository. `purged` counts them.
pub async fn purge(
    Authenticated(user): Authenticated<User>,
    Params(owner): Params<String>,
    Valid(p): Valid<PurgeInput>,
) -> laravel::Result<Json<Value>> {
    let owner = seen(&user, &owner, Some("purge passes")).await?;
    let repository_id = match p.repository_id.filter(|r| !r.is_empty()) {
        Some(r) => Some(repository(&owner, &r).await?),
        None => None,
    };
    let blank = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let what = Purge { repository_id, job: blank(p.job), prefix: blank(p.prefix) }
        .checked()
        .map_err(|e| laravel::abort_with(422, e))?;
    Ok(Json(json!({ "purged": account::purge(owner.id, user.id, &what).await? })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct TrustedInput {
    patterns: Vec<String>,
}

/// `PUT /api/ui/me/cigen/{owner}/repositories/{repository}/trusted-refs`: the repository's trusted refs, replaced.
pub async fn set_trusted(
    Authenticated(user): Authenticated<User>,
    Params((owner, repo)): Params<(String, String)>,
    Valid(p): Valid<TrustedInput>,
) -> laravel::Result<Json<Value>> {
    let owner = seen(&user, &owner, Some("change trusted refs")).await?;
    let repo = repository(&owner, &repo).await?;
    let patterns = account::trusted_patterns(&p.patterns).map_err(|e| laravel::abort_with(422, e))?;
    account::set_trusted(owner.id, repo, &patterns, user.id).await?;
    Ok(Json(json!({ "trusted_refs": patterns })))
}
