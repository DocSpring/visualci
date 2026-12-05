//! Personal and project tokens in the web app (sc-8900, the auth side), ported from today's server: a person's own
//! tokens (`vcu_…`, for the MCP server and scripts) and a project's (`vci_…`, CI's, for its admins). A token is shown
//! once, when it's made; only its SHA-256 and its first characters are kept. Making one emails a security notice.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Role;
use crate::models::{User, token_hash};
use crate::notify::{self, Kind, To};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/me/tokens", list_user_tokens);
    route.post("/api/ui/me/tokens", create_user_token);
    route.delete("/api/ui/me/tokens/{id}", delete_user_token);
    route.post("/api/ui/orgs/{org}/projects/{project}/tokens", create_project_token);
    route.delete("/api/ui/orgs/{org}/projects/{project}/tokens/{id}", delete_project_token);
}

/// The security notice for a token just made, once per token. The token exists by now and is about to be shown, its
/// only showing: a notice that can't be queued is logged, never allowed to lose it.
async fn notice(kind: &Kind, user_id: i64, org_id: Option<i64>, key: &str) {
    if let Err(e) = notify::queue(kind, To::User(user_id), org_id, key).await {
        tracing::error!(user_id, key, error = %e, "a token's security notice wasn't queued");
    }
}

/// A new token: the prefix and 40 letters and digits. Returns it, its hash and what's shown of it.
pub(crate) fn generate(prefix: &str) -> (String, String, String) {
    let token = format!("{prefix}{}", laravel::str::random(40));
    let shown = token[..prefix.len() + 6].to_string();
    (token.clone(), token_hash(&token), shown)
}

#[laravel::input]
#[validate(authenticated)]
pub struct CreateToken {
    #[validate(required, max_length(100))]
    name: String,
}

/// The signed-in person's personal tokens.
pub async fn list_user_tokens(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    let rows = db::query!(
        "SELECT id, name, token_prefix, to_char(last_used_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS last_used_at, \
         to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at \
         FROM user_tokens WHERE user_id = {user_id} ORDER BY id"
    )
    .select()
    .await?;
    let tokens: Vec<Value> = rows
        .iter()
        .map(|r| {
            Ok(json!({
                "id": r.try_get::<i64>("id")?,
                "name": r.try_get::<String>("name")?,
                "prefix": r.try_get::<String>("token_prefix")?,
                "last_used_at": r.try_get::<Option<String>>("last_used_at")?,
                "created_at": r.try_get::<String>("created_at")?,
            }))
        })
        .collect::<laravel::Result<_>>()?;
    Ok(Json(json!({ "tokens": tokens })))
}

/// A new personal token for `user_id`, named `name`, and its id. Only its hash is stored, so this is the one time
/// it's seen.
///
/// # Errors
/// On a database error.
pub async fn make_user_token(user_id: i64, name: &str) -> laravel::Result<(String, i64)> {
    let (token, hash, shown) = generate("vcu_");
    let id: i64 = db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({user_id}, {name}, {hash}, {shown}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("no token id"))?;
    Ok((token, id))
}

/// Make a personal token. It's shown once.
pub async fn create_user_token(
    Authenticated(user): Authenticated<User>,
    Valid(p): Valid<CreateToken>,
) -> laravel::Result<Json<Value>> {
    let name = p.name.trim().to_string();
    if name.is_empty() {
        return Err(laravel::abort_with(422, "give the token a name"));
    }
    let user_id = user.id;
    let (token, id) = make_user_token(user_id, &name).await?;
    let kind = Kind::TokenCreated { name: name.clone(), project: None };
    notice(&kind, user_id, None, &format!("token_created:user:{id}")).await;
    Ok(Json(json!({ "token": token })))
}

/// Delete one of the signed-in person's tokens (anyone else's is left alone).
pub async fn delete_user_token(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    db::query!("DELETE FROM user_tokens WHERE id = {id} AND user_id = {user_id}").delete().await?;
    Ok(Json(json!({ "ok": true })))
}

/// The project, with its organization, when the person is an admin there. A member gets a 403, anyone else a 404.
async fn admin_project(user: &User, org: &str, project: &str, action: &str) -> laravel::Result<(i64, i64, String)> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT p.id, p.organization_id, p.slug, m.role FROM projects p JOIN organizations o ON o.id = p.organization_id \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} \
         WHERE o.id IN (SELECT id FROM organizations WHERE slug = {org} UNION ALL \
           SELECT organization_id FROM previous_organization_slugs WHERE slug = {org}) AND p.slug = {project} AND p.deleted_at IS NULL"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    match row.try_get::<Option<String>>("role")?.as_deref().and_then(Role::parse) {
        Some(Role::Admin) => Ok((row.try_get("id")?, row.try_get("organization_id")?, row.try_get("slug")?)),
        Some(_) => Err(laravel::abort_with(403, format!("only admins can {action}"))),
        None => Err(laravel::abort(404)),
    }
}

/// Make a project token (admins). It's shown once; the person who made it gets a security notice.
pub async fn create_project_token(
    Authenticated(user): Authenticated<User>,
    Params((org, project)): Params<(String, String)>,
    Valid(p): Valid<CreateToken>,
) -> laravel::Result<Json<Value>> {
    let (project_id, _, _) = admin_project(&user, &org, &project, "create project tokens").await?;
    let (token, _) = make_project_token(&user, project_id, p.name.trim()).await?;
    Ok(Json(json!({ "token": token })))
}

/// A new token for project `project_id`, made by `by`, and its id. It's shown once: only its hash is stored. `by` gets
/// a security notice. The caller checks that `by` is an admin of the project's organization.
///
/// # Errors
/// On a database error, or when there's no such project.
pub async fn make_project_token(by: &User, project_id: i64, name: &str) -> laravel::Result<(String, i64)> {
    let row = db::query!("SELECT organization_id, slug FROM projects WHERE id = {project_id}")
        .select_one()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    let (org_id, project_slug): (i64, String) = (row.try_get("organization_id")?, row.try_get("slug")?);
    let name = name.trim().to_string();
    let (token, hash, shown) = generate("vci_");
    let id: i64 = db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, {name}, {hash}, {shown}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("no token id"))?;
    let kind = Kind::TokenCreated { name, project: Some(project_slug) };
    notice(&kind, by.id, Some(org_id), &format!("token_created:project:{id}")).await;
    Ok((token, id))
}

/// Delete a project token (admins).
pub async fn delete_project_token(
    Authenticated(user): Authenticated<User>,
    Params((org, project, id)): Params<(String, String, i64)>,
) -> laravel::Result<Json<Value>> {
    let (project_id, _, _) = admin_project(&user, &org, &project, "delete project tokens").await?;
    remove_project_token(project_id, id).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Delete project `project_id`'s token `id`; `false` when it has no such token. The caller checks the person may.
///
/// # Errors
/// On a database error.
pub async fn remove_project_token(project_id: i64, id: i64) -> laravel::Result<bool> {
    let deleted: Option<i64> =
        db::query!("DELETE FROM project_tokens WHERE id = {id} AND project_id = {project_id} RETURNING id")
            .scalar()
            .await?;
    Ok(deleted.is_some())
}
