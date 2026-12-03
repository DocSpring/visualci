//! The GitHub App's installations, and setting one up (sc-9027, onboarding).
//!
//! VisualCI hears of an installation two ways: a person's sign-in lists the ones they can reach ([`remember`]), and
//! the `installation` webhook says when one is made, suspended or removed ([`from_webhook`]). Setting one up
//! ([`set_up`]) gives it an organization and makes a project for each repository it was granted that the person can
//! maintain:
//!
//! - installed on the person's own GitHub account: their personal organization;
//! - installed on a GitHub organization (or someone else's account): the organization it was set up for before, else
//!   a new one named after it, slug the lowercased login (or `<login>-github` when that's taken), with the person as
//!   its admin. The other people with access join through the hourly forge sync.
//!
//! Repositories the person can't maintain are listed with why, not made into projects. Once set up, repositories added
//! to the installation on GitHub become projects in its organization too.

use laravel::db;
use serde::Serialize;
use serde_json::{Value, json};

use super::github_app;
use super::{Installation, Permission, Repository};
use crate::auth::Role;
use crate::config::GithubApp;
use crate::models::{Membership, Organization, Project, User};
use crate::models::{slug_from, valid_slug};

/// The most repositories one set-up looks at: an installation on "all repositories" of a large organization makes
/// projects for the first ones, and says so.
pub const REPOSITORY_LIMIT: usize = 100;

/// A project made or found for a repository.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Linked {
    pub project: String,
    pub repository: String,
}

/// A repository that wasn't made into a project, and why.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Skipped {
    pub repository: String,
    pub reason: String,
}

/// What setting an installation up did.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct SetUp {
    pub installation_id: String,
    pub account_login: String,
    /// The organization's slug.
    pub organization: String,
    pub organization_created: bool,
    /// Said once, such as why the organization's slug isn't the account's login.
    pub note: Option<String>,
    /// Projects made now.
    pub linked: Vec<Linked>,
    /// Repositories already linked to a project of this organization.
    pub already: Vec<Linked>,
    pub skipped: Vec<Skipped>,
    /// More repositories were granted than one set-up looks at ([`REPOSITORY_LIMIT`]).
    pub truncated: bool,
}

fn refused(status: u16, message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(status, message.into())
}

/// Record the installations a person's GitHub sign-in listed: each installation, and that they can reach exactly
/// these now.
///
/// # Errors
/// On a database error.
pub async fn remember(user_id: i64, found: &[Installation]) -> laravel::Result<()> {
    let found = found.to_vec();
    db::transaction(async |_| {
        for i in &found {
            upsert(i).await?;
        }
        db::query!("DELETE FROM user_installations WHERE user_id = {user_id}").delete().await?;
        for i in &found {
            let id = i.id.clone();
            db::query!(
                "INSERT INTO user_installations (user_id, installation_id, seen_at) VALUES ({user_id}, {id}, now()) \
                 ON CONFLICT (user_id, installation_id) DO UPDATE SET seen_at = now()"
            )
            .insert()
            .await?;
        }
        Ok(())
    })
    .await
}

/// An installation GitHub says exists: recorded, or brought up to date (its account may have been renamed), and no
/// longer marked removed.
async fn upsert(i: &Installation) -> laravel::Result<()> {
    let (id, account_id, login, kind) =
        (i.id.clone(), i.account_id.clone(), i.account_login.clone(), i.account_type.clone());
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ({id}, {account_id}, {login}, {kind}) \
         ON CONFLICT (installation_id) DO UPDATE SET account_id = EXCLUDED.account_id, \
           account_login = EXCLUDED.account_login, account_type = EXCLUDED.account_type, deleted_at = NULL, \
           updated_at = now()"
    )
    .insert()
    .await?;
    Ok(())
}

/// The VisualCI user with this GitHub account (its permanent ID).
async fn user_for_github(github_id: &str) -> laravel::Result<Option<User>> {
    let user_id: Option<i64> = db::query!(
        "SELECT user_id FROM identities WHERE forge = 'github' AND site = '' AND forge_user_id = {github_id} \
         ORDER BY id LIMIT 1"
    )
    .scalar()
    .await?;
    match user_id {
        Some(id) => User::find(id).await,
        None => Ok(None),
    }
}

/// The person's role in an organization.
async fn role_in(organization_id: i64, user_id: i64) -> laravel::Result<Option<Role>> {
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {organization_id} AND user_id = {user_id}")
            .scalar()
            .await?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// Act on the App's `installation` and `installation_repositories` deliveries: record installations made, suspended
/// or removed, and make projects for repositories added to one that has been set up. Returns what it did, for the
/// delivery's log; `Value::Null` when the delivery isn't about installations.
///
/// # Errors
/// On a database error, or when GitHub can't be reached.
pub async fn from_webhook(app: &GithubApp, kind: &str, event: &Value) -> laravel::Result<Value> {
    let action = event["action"].as_str().unwrap_or_default();
    let Some(id) = event["installation"]["id"].as_i64().map(|i| i.to_string()) else { return Ok(Value::Null) };
    match (kind, action) {
        ("installation", "created" | "unsuspend" | "new_permissions_accepted") => {
            let Some(found) = super::github::installation_account(id.clone(), &event["installation"]["account"]) else {
                return Ok(Value::Null);
            };
            upsert(&found).await?;
            db::query!("UPDATE github_installations SET suspended_at = NULL WHERE installation_id = {id}")
                .update()
                .await?;
            if action == "created"
                && let Some(sender) = event["sender"]["id"].as_i64().map(|i| i.to_string())
            {
                db::query!("UPDATE github_installations SET installed_by = {sender} WHERE installation_id = {id}")
                    .update()
                    .await?;
            }
            // Whoever installed it can reach it: the setup page and checklist offer it to them before they sign in
            // again
            if let Some(sender) = event["sender"]["id"].as_i64().map(|i| i.to_string())
                && let Some(user) = user_for_github(&sender).await?
            {
                let user_id = user.id;
                db::query!(
                    "INSERT INTO user_installations (user_id, installation_id, seen_at) VALUES ({user_id}, {id}, now()) \
                     ON CONFLICT (user_id, installation_id) DO UPDATE SET seen_at = now()"
                )
                .insert()
                .await?;
            }
            Ok(json!({ "installation": "recorded" }))
        }
        ("installation", "suspend") => {
            db::query!(
                "UPDATE github_installations SET suspended_at = now(), updated_at = now() WHERE installation_id = {id}"
            )
            .update()
            .await?;
            Ok(json!({ "installation": "suspended" }))
        }
        ("installation", "deleted") => {
            // Kept, marked removed: its organization is found again by the account when the App is installed again
            db::query!(
                "UPDATE github_installations SET deleted_at = now(), updated_at = now() WHERE installation_id = {id}"
            )
            .update()
            .await?;
            db::query!("DELETE FROM user_installations WHERE installation_id = {id}").delete().await?;
            Ok(json!({ "installation": "removed" }))
        }
        ("installation_repositories", "added") => {
            let row = db::query!(
                "SELECT organization_id, set_up_by FROM github_installations \
                 WHERE installation_id = {id} AND organization_id IS NOT NULL AND deleted_at IS NULL \
                   AND suspended_at IS NULL"
            )
            .select_one()
            .await?;
            let Some(row) = row else { return Ok(json!({ "projects": "not set up" })) };
            let organization_id: i64 = row.try_get("organization_id")?;
            // The person who added them, if they're an admin there; else whoever set the installation up
            let mut by = None;
            if let Some(sender) = event["sender"]["id"].as_i64().map(|i| i.to_string())
                && let Some(user) = user_for_github(&sender).await?
                && role_in(organization_id, user.id).await? == Some(Role::Admin)
            {
                by = Some(user);
            }
            if by.is_none()
                && let Some(set_up_by) = row.try_get::<Option<i64>>("set_up_by")?
                && role_in(organization_id, set_up_by).await? == Some(Role::Admin)
            {
                by = User::find(set_up_by).await?;
            }
            let Some(by) = by else { return Ok(json!({ "projects": "no admin to link them" })) };
            let granted = event["repositories_added"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|r| {
                            Some(github_app::Granted {
                                full_name: r["full_name"].as_str()?.to_string(),
                                id: r["id"].as_i64().map(|i| i.to_string()),
                                archived: false,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let made = add_repositories(app, organization_id, &by, &id, granted).await?;
            Ok(json!({ "projects": made.linked.len(), "skipped": made.skipped.len() }))
        }
        _ => Ok(Value::Null),
    }
}

/// The installations a person can reach, for the checklist's "already installed" offers: each one's ID, account and
/// the organization it was set up for (`null` until it is).
///
/// # Errors
/// On a database error.
pub async fn offers(user_id: i64) -> laravel::Result<Vec<Value>> {
    let rows = db::query!(
        "SELECT g.installation_id, g.account_login, g.account_type, o.slug AS organization \
         FROM user_installations ui JOIN github_installations g ON g.installation_id = ui.installation_id \
         LEFT JOIN organizations o ON o.id = g.organization_id \
         WHERE ui.user_id = {user_id} AND g.deleted_at IS NULL AND g.suspended_at IS NULL \
         ORDER BY lower(g.account_login)"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "installation_id": r.try_get::<String>("installation_id")?,
                "account_login": r.try_get::<String>("account_login")?,
                "account_type": r.try_get::<String>("account_type")?,
                "organization": r.try_get::<Option<String>>("organization")?,
            }))
        })
        .collect()
}

/// Whether the person can reach the installation (as of their last sign-in, or because they installed it).
///
/// # Errors
/// On a database error.
pub async fn reachable(user_id: i64, installation_id: &str) -> laravel::Result<bool> {
    let id = installation_id.to_string();
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM user_installations ui JOIN github_installations g \
           ON g.installation_id = ui.installation_id \
         WHERE ui.user_id = {user_id} AND ui.installation_id = {id} AND g.deleted_at IS NULL)"
    )
    .scalar()
    .await?;
    Ok(found.unwrap_or(false))
}

/// Set an installation up for `user`: find or make its organization and make a project for each repository it was
/// granted that they can maintain. Safe to run again: repositories already linked are left as they are.
///
/// # Errors
/// 404 when the person can't reach the installation, 409 when it's suspended, 403 when it's set up for an
/// organization they aren't an admin of; GitHub and database errors.
pub async fn set_up(app: &GithubApp, user: &User, installation_id: &str) -> laravel::Result<SetUp> {
    if !reachable(user.id, installation_id).await? {
        return Err(refused(
            404,
            "this installation of the VisualCI GitHub App isn't one your GitHub account can reach: sign in with the \
             GitHub account that installed it",
        ));
    }
    let id = installation_id.to_string();
    let row = db::query!(
        "SELECT account_id, account_login, account_type, organization_id, installed_by, \
           suspended_at IS NOT NULL AS suspended \
         FROM github_installations WHERE installation_id = {id}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let (account_id, login, account_type): (String, String, String) =
        (row.try_get("account_id")?, row.try_get("account_login")?, row.try_get("account_type")?);
    let installed_by: Option<String> = row.try_get("installed_by")?;
    if row.try_get::<bool>("suspended")? {
        return Err(refused(
            409,
            format!("the VisualCI GitHub App is suspended on {login}: unsuspend it in GitHub's settings first"),
        ));
    }
    let mapped: Option<i64> = match row.try_get::<Option<i64>>("organization_id")? {
        Some(o) => Some(o),
        // Installed again after being removed: the organization it was set up for before
        None => {
            db::query!(
                "SELECT organization_id FROM github_installations \
                 WHERE account_id = {account_id} AND organization_id IS NOT NULL ORDER BY updated_at DESC LIMIT 1"
            )
            .scalar()
            .await?
        }
    };
    let (organization, created, note) = match mapped {
        // Already set up: only that organization's admins add to it
        Some(o) => (Organization::find(o).await?.ok_or_else(|| laravel::abort(404))?, false, None),
        None => {
            // A new claim: checked live on GitHub before anything is written, since reaching one repository through
            // an installation says nothing about owning the account it's on
            let own =
                may_claim(app, user, installation_id, &account_id, &login, &account_type, installed_by.as_deref())
                    .await?;
            if own {
                (personal(user).await?, false, None)
            } else {
                let token = github_app::installation_token(app, installation_id).await?;
                let name = github_app::account_name(&token, &login, &account_type).await?;
                let (org, note) = create_for_account(user, &login, &name).await?;
                (org, true, note)
            }
        }
    };
    if role_in(organization.id, user.id).await? != Some(Role::Admin) {
        return Err(refused(
            403,
            format!(
                "VisualCI is set up for {login} in the organization {}: ask one of its admins to make you an admin",
                organization.slug
            ),
        ));
    }
    let (org_id, user_id) = (organization.id, user.id);
    // Only if nobody mapped it elsewhere meanwhile (two people setting it up at once)
    let mapped_now = db::query!(
        "UPDATE github_installations SET organization_id = {org_id}, \
           set_up_by = COALESCE(set_up_by, {user_id}), updated_at = now() \
         WHERE installation_id = {id} AND (organization_id IS NULL OR organization_id = {org_id})"
    )
    .update()
    .await?;
    if mapped_now == 0 {
        if created {
            db::query!("DELETE FROM memberships WHERE organization_id = {org_id}").delete().await?;
            db::query!("DELETE FROM organizations WHERE id = {org_id}").delete().await?;
        }
        return Err(refused(409, format!("someone else has just set VisualCI up for {login}: reload the page")));
    }
    let granted = {
        let token = github_app::installation_token(app, installation_id).await?;
        github_app::installation_repositories(&token, REPOSITORY_LIMIT + 1).await?
    };
    let truncated = granted.len() > REPOSITORY_LIMIT;
    let granted = granted.into_iter().take(REPOSITORY_LIMIT).collect();
    let made = add_repositories(app, organization.id, user, installation_id, granted).await?;
    let outcome = SetUp {
        installation_id: id.clone(),
        account_login: login,
        organization: organization.slug,
        organization_created: created,
        note,
        linked: made.linked,
        already: made.already,
        skipped: made.skipped,
        truncated,
    };
    let result = serde_json::to_string(&outcome).map_err(|e| laravel::Error::msg(e.to_string()))?;
    db::query!("UPDATE github_installations SET setup_result = {result}::jsonb WHERE installation_id = {id}")
        .update()
        .await?;
    Ok(outcome)
}

/// The person's GitHub account's permanent ID.
async fn github_id(user_id: i64) -> laravel::Result<Option<String>> {
    db::query!(
        "SELECT forge_user_id FROM identities WHERE user_id = {user_id} AND forge = 'github' AND site = '' \
         ORDER BY id LIMIT 1"
    )
    .scalar()
    .await
}

/// The person's own organization, the one signing up made (a new one if it's gone).
async fn personal(user: &User) -> laravel::Result<Organization> {
    let user_id = user.id;
    let found: Option<Option<i64>> =
        db::query!("SELECT personal_organization_id FROM users WHERE id = {user_id}").scalar().await?;
    let found = found.flatten();
    match found {
        Some(id) => Organization::find(id).await?.ok_or_else(|| laravel::abort(404)),
        None => Organization::create_personal(user).await,
    }
}

/// Whether `user` may set up an installation nobody has set up yet, checked live on GitHub: `Ok(true)` for their own
/// account, `Ok(false)` for a GitHub organization they own or installed the App on. Anything else is a 403: another
/// person's account, or an organization where they're only a member.
async fn may_claim(
    app: &GithubApp,
    user: &User,
    installation_id: &str,
    account_id: &str,
    login: &str,
    account_type: &str,
    installed_by: Option<&str>,
) -> laravel::Result<bool> {
    let Some(me) = github_id(user.id).await? else {
        return Err(refused(403, "sign in with GitHub first"));
    };
    if account_type != "Organization" {
        if me == account_id {
            return Ok(true);
        }
        return Err(refused(
            403,
            format!("the VisualCI GitHub App is installed on {login}'s own GitHub account: only {login} can set it up"),
        ));
    }
    if installed_by == Some(me.as_str()) {
        return Ok(false);
    }
    let token = github_app::installation_token(app, installation_id).await?;
    if github_app::organization_role(&token, login, &me).await?.as_deref() == Some("admin") {
        return Ok(false);
    }
    Err(refused(
        403,
        format!(
            "only an owner of {login} on GitHub, or whoever installed the VisualCI GitHub App there, can set it up: \
             ask one of them"
        ),
    ))
}

/// A new organization for a GitHub account, with `user` as its admin: slug the lowercased login, else
/// `<login>-github` (then `-2`, `-3`…), with a note saying why.
async fn create_for_account(user: &User, login: &str, name: &str) -> laravel::Result<(Organization, Option<String>)> {
    let wanted = login.to_lowercase();
    let base = if valid_slug(&wanted) { wanted.clone() } else { slug_from(login) };
    let mut candidates = vec![base.clone(), format!("{base}-github")];
    candidates.extend((2..=20).map(|n| format!("{base}-github-{n}")));
    for slug in candidates.into_iter().filter(|s| valid_slug(s)) {
        if Organization::query().filter(Organization::slug.eq(slug.as_str())).exists().await? {
            continue;
        }
        let user_id = user.id;
        let made = db::transaction(async |_| {
            let org =
                laravel::model::create!(Organization { pid: laravel::str::uuid7(), slug: slug.as_str(), name: name })
                    .await?;
            laravel::model::create!(Membership {
                organization_id: org.id,
                user_id: user_id,
                role: "admin",
                source: "created",
            })
            .await?;
            Ok(org)
        })
        .await;
        match made {
            Ok(org) => {
                let note = (org.slug != wanted).then(|| {
                    format!("{wanted} is already taken on VisualCI, so this organization's address is {}", org.slug)
                });
                return Ok((org, note));
            }
            Err(e) if laravel::db::is_unique_violation(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Err(laravel::Error::msg("no free organization slug"))
}

/// What [`add_repositories`] did.
struct Added {
    linked: Vec<Linked>,
    already: Vec<Linked>,
    skipped: Vec<Skipped>,
}

/// Make a project for each repository `by` can maintain, linked through `link_repository`'s checks; list the rest.
async fn add_repositories(
    app: &GithubApp,
    organization_id: i64,
    by: &User,
    installation_id: &str,
    granted: Vec<github_app::Granted>,
) -> laravel::Result<Added> {
    let mut added = Added { linked: Vec::new(), already: Vec::new(), skipped: Vec::new() };
    let forge_user = github_id(by.id).await?;
    for repo in granted {
        let Some(repository) = Repository::parse(&repo.full_name).map(|r| r.with_id(repo.id.clone())) else {
            continue;
        };
        let path = repository.path.clone();
        if let Some(project) = linked_here(&repository, organization_id).await? {
            added.already.push(Linked { project, repository: path });
            continue;
        }
        if repo.archived {
            added.skipped.push(Skipped { repository: path, reason: "it's archived".into() });
            continue;
        }
        let Some(forge_user) = forge_user.as_deref() else {
            added.skipped.push(Skipped { repository: path, reason: "sign in with GitHub first".into() });
            continue;
        };
        let permission = github_app::permission(app, &path, installation_id, forge_user).await?;
        if !permission.is_some_and(|p| p >= Permission::Maintain) {
            let you = permission.map_or("not a collaborator".to_string(), |p| format!("{p:?}").to_lowercase());
            let owner = path.split('/').next().unwrap_or_default();
            added.skipped.push(Skipped {
                repository: path.clone(),
                reason: format!(
                    "only an admin or maintainer can add it (you're {you}): ask an admin of {owner} to set it up"
                ),
            });
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let Some(project) = new_project(organization_id, &name).await? else {
            added.skipped.push(Skipped { repository: path, reason: "no free project slug".into() });
            continue;
        };
        let (project_id, slug) = (project.id, project.slug.clone());
        match super::link::link_repository(project, by, &repository.url, None, false).await {
            Ok(_) => added.linked.push(Linked { project: slug, repository: path }),
            Err(e) if e.status().is_client_error() => {
                db::query!("DELETE FROM projects WHERE id = {project_id}").delete().await?;
                added.skipped.push(Skipped { repository: path, reason: e.to_string() });
            }
            Err(e) => {
                db::query!("DELETE FROM projects WHERE id = {project_id}").delete().await?;
                return Err(e);
            }
        }
    }
    Ok(added)
}

/// The slug of a project of this organization already linked to the repository.
async fn linked_here(repository: &Repository, organization_id: i64) -> laravel::Result<Option<String>> {
    let (url, repo_id) = (repository.url.to_lowercase(), repository.id.clone());
    db::query!(
        "SELECT slug FROM projects WHERE forge = 'github' AND organization_id = {organization_id} \
           AND ((repository_id IS NOT NULL AND repository_id = {repo_id}) OR lower(repository_url) = {url}) \
         ORDER BY id LIMIT 1"
    )
    .scalar()
    .await
}

/// A project slug from a repository's name: lowercase letters and digits, other runs as one dash, at most 50.
#[must_use]
pub fn project_slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(50).collect();
    let slug = slug.trim_end_matches('-').to_string();
    if crate::domain::projects::valid_slug(&slug) {
        slug
    } else {
        format!("{slug}-project").trim_start_matches('-').to_string()
    }
}

/// A project named after a repository, slug from its name (`-2`, `-3`… when taken).
async fn new_project(organization_id: i64, name: &str) -> laravel::Result<Option<Project>> {
    let base = project_slug(name);
    for n in 1..=20 {
        let slug = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        if let Ok(project) = crate::domain::projects::create(organization_id, &slug, name).await? {
            return Ok(Some(project));
        }
    }
    Ok(None)
}
