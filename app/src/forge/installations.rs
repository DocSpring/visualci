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
use laravel::queue::{Queueable, job};
use serde::Serialize;
use serde_json::{Value, json};

use super::github_app;
use super::{Installation, Permission, Reachable, Repository};
use crate::auth::Role;
use crate::config::GithubApp;
use crate::models::{Membership, Organization, Project, User};
use crate::models::{slug_from, valid_slug};

/// Repositories on a page of the picker.
pub const PAGE_SIZE: i64 = 50;

/// The most repositories one pick makes into projects.
pub const IMPORT_LIMIT: usize = 500;

/// The most repositories one person picks in an hour, and one organization in a day (sc-9144): each repository a pick
/// makes into a project takes about ten GitHub calls, some as the App itself, whose rate limit every customer shares.
/// Past either, the pick is refused with the time to try again.
pub const PICKS_PER_PERSON_PER_HOUR: i64 = 500;
pub const PICKS_PER_ORGANIZATION_PER_DAY: i64 = 2000;

/// How many repositories one run of [`ImportRepositories`] makes into projects; the next run starts
/// [`IMPORT_PAUSE_SECONDS`] later, so a large pick goes through the queue at a steady rate instead of holding a worker.
pub const IMPORT_BATCH: usize = 20;
pub const IMPORT_PAUSE_SECONDS: i64 = 15;

/// A project made or found for a repository.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Linked {
    pub project: String,
    pub repository: String,
}

/// A repository that wasn't made into a project, and why.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Skipped {
    pub repository: String,
    pub reason: String,
}

/// What setting an installation up did: the organization it's set up for. It makes no projects: people pick the
/// repositories they want ([`picker`], [`import`]).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct SetUp {
    pub installation_id: String,
    pub account_login: String,
    /// The organization's slug.
    pub organization: String,
    pub organization_created: bool,
    /// Said once, such as why the organization's slug isn't the account's login.
    pub note: Option<String>,
}

fn refused(status: u16, message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(status, message.into())
}

/// Record the installations a person's GitHub sign-in listed, and the repositories they can reach through each (for
/// the repository picker): each installation, and that they can reach exactly these now. Inside the caller's
/// transaction, which holds the person's lock (`sign_in_sync`).
///
/// # Errors
/// On a database error.
pub async fn remember(user_id: i64, found: &[Installation], reachable: &[Reachable]) -> laravel::Result<()> {
    // Three statements however many there are, each list one JSON parameter (4 Dec 2026: a row at a time, hundreds of
    // repositories made the sign-in seconds slower)
    let installations = Value::Array(
        found
            .iter()
            .map(
                |i| json!({ "id": i.id, "account_id": i.account_id, "login": i.account_login, "kind": i.account_type }),
            )
            .collect(),
    )
    .to_string();
    let repositories = Value::Array(
        reachable
            .iter()
            .filter(|r| found.iter().any(|i| i.id == r.installation_id))
            .filter_map(|r| {
                Some(json!({
                    "installation_id": r.installation_id,
                    "repository_id": r.repository.id.clone()?,
                    "full_name": r.repository.path,
                    "permission": r.permission.as_str(),
                    "private": r.private,
                    "archived": r.archived,
                }))
            })
            .collect(),
    )
    .to_string();
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
             SELECT id, account_id, login, kind \
             FROM jsonb_to_recordset({installations}::jsonb) AS i(id text, account_id text, login text, kind text) \
             ON CONFLICT (installation_id) DO UPDATE SET account_id = EXCLUDED.account_id, \
               account_login = EXCLUDED.account_login, account_type = EXCLUDED.account_type, deleted_at = NULL, \
               updated_at = now()"
    )
    .statement()
    .await?;
    db::query!(
        "DELETE FROM user_installations WHERE user_id = {user_id} AND installation_id NOT IN \
               (SELECT id FROM jsonb_to_recordset({installations}::jsonb) AS i(id text))"
    )
    .delete()
    .await?;
    db::query!(
        "INSERT INTO user_installations (user_id, installation_id, seen_at) \
             SELECT {user_id}, id, now() FROM jsonb_to_recordset({installations}::jsonb) AS i(id text) \
             ON CONFLICT (user_id, installation_id) DO UPDATE SET seen_at = now()"
    )
    .statement()
    .await?;
    db::query!("DELETE FROM user_repositories WHERE user_id = {user_id}").delete().await?;
    db::query!(
        "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission, private, \
               archived) \
             SELECT {user_id}, installation_id, repository_id, full_name, permission, private, archived \
             FROM jsonb_to_recordset({repositories}::jsonb) AS r(installation_id text, repository_id text, \
               full_name text, permission text, private boolean, archived boolean) \
             ON CONFLICT (user_id, installation_id, repository_id) DO UPDATE SET full_name = EXCLUDED.full_name, \
               permission = EXCLUDED.permission, private = EXCLUDED.private, archived = EXCLUDED.archived, \
               seen_at = now()"
    )
    .statement()
    .await?;
    Ok(())
}

/// Record how many of each installation's repositories a person's sign-in listed, of how many GitHub has (the picker
/// shows both, and searches GitHub for an installation it didn't list completely).
///
/// # Errors
/// On a database error.
pub async fn remember_listings(user_id: i64, listings: &[super::Listing]) -> laravel::Result<()> {
    for l in listings {
        let (id, listed, total) = (l.installation_id.clone(), l.listed, l.total);
        let complete = total.is_some_and(|t| listed >= t);
        db::query!(
            "UPDATE user_installations SET repositories_listed = {listed}, repositories_total = {total}, \
               repositories_complete = {complete} WHERE user_id = {user_id} AND installation_id = {id}"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// Searches of GitHub one person's picker makes in a minute.
pub const SEARCHES_PER_MINUTE: u32 = 30;

/// For a picker search over installations whose repositories the person's sign-in didn't list completely: search
/// GitHub for them as the person (one call, [`super::github::search_repositories`]), and record what it finds in
/// `user_repositories`, so the picker lists them like the rest. Returns how the search went: `local` (every
/// installation in scope was listed completely: no GitHub call), `github`, `rate_limited` (past
/// [`SEARCHES_PER_MINUTE`]), `sign_in_again` (their GitHub token from signing in has expired) or `unavailable`.
async fn search_github(
    user_id: i64,
    organization_id: i64,
    installation: Option<&str>,
    q: &str,
) -> laravel::Result<&'static str> {
    let only = installation.map(str::to_string);
    let capped = db::query!(
        "SELECT g.installation_id, g.account_login, g.account_type FROM user_installations ui \
         JOIN github_installations g ON g.installation_id = ui.installation_id \
         WHERE ui.user_id = {user_id} AND g.organization_id = {organization_id} AND g.deleted_at IS NULL \
           AND g.suspended_at IS NULL AND ({only}::text IS NULL OR g.installation_id = {only}) \
           AND NOT ui.repositories_complete \
         ORDER BY g.installation_id LIMIT 5"
    )
    .select()
    .await?;
    if capped.is_empty() || q.chars().count() < 2 {
        return Ok("local");
    }
    let mut accounts = Vec::new();
    let mut by_login = std::collections::HashMap::new();
    for r in &capped {
        let login: String = r.try_get("account_login")?;
        accounts.push((login.clone(), r.try_get::<String>("account_type")? == "Organization"));
        by_login.insert(login.to_lowercase(), r.try_get::<String>("installation_id")?);
    }
    let limit = laravel::rate_limit::Limit::per_minute(SEARCHES_PER_MINUTE);
    if laravel::rate_limit::attempt(&format!("picker-search:{user_id}"), limit).await?.is_err() {
        return Ok("rate_limited");
    }
    let Some(token) = super::github::user_token(user_id).await else { return Ok("sign_in_again") };
    let found = match super::github::search_repositories(&token, q, &accounts).await {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!(user_id, error = %e, "the picker's GitHub search failed");
            return Ok("unavailable");
        }
    };
    for f in found {
        let Some(installation_id) = by_login.get(&f.owner.to_lowercase()).cloned() else { continue };
        let Some(repository_id) = f.repository.id.clone() else { continue };
        let (name, permission, private, archived) =
            (f.repository.path.clone(), f.permission.as_str(), f.private, f.archived);
        db::query!(
            "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission, private, \
               archived) \
             VALUES ({user_id}, {installation_id}, {repository_id}, {name}, {permission}, {private}, {archived}) \
             ON CONFLICT (user_id, installation_id, repository_id) DO UPDATE SET full_name = EXCLUDED.full_name, \
               permission = EXCLUDED.permission, private = EXCLUDED.private, archived = EXCLUDED.archived, \
               seen_at = now()"
        )
        .insert()
        .await?;
    }
    Ok("github")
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

/// Act on the App's `installation` deliveries: record installations made, suspended or removed. Returns what it did,
/// for the delivery's log; `Value::Null` when the delivery isn't about installations. An account renamed
/// (`installation_target`) is `account_renames::account_renamed`'s, which checks the rename isn't stale first.
///
/// # Errors
/// On a database error.
pub async fn from_webhook(kind: &str, event: &Value) -> laravel::Result<Value> {
    let action = event["action"].as_str().unwrap_or_default();
    let Some(id) = event["installation"]["id"].as_i64().map(|i| i.to_string()) else { return Ok(Value::Null) };
    match (kind, action) {
        ("installation", "created" | "unsuspend" | "new_permissions_accepted") => {
            // A login that isn't one (`read_event` checks a rename's the same way) isn't stored: it goes into URLs
            let Some(found) = super::github::installation_account(id.clone(), &event["installation"]["account"])
                .filter(|found| super::webhooks::login(&found.account_login))
            else {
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
        // Repositories added on GitHub aren't made into projects: people pick the ones they want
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

/// Whether the person's last GitHub sign-in listed any repositories of the installation (the picker reads them).
///
/// # Errors
/// On a database error.
pub async fn knows_repositories(user_id: i64, installation_id: &str) -> laravel::Result<bool> {
    let id = installation_id.to_string();
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM user_repositories WHERE user_id = {user_id} AND installation_id = {id})"
    )
    .scalar()
    .await?;
    Ok(found.unwrap_or(false))
}

/// Set an installation up for `user`: find or make its organization and map the installation to it, with no projects
/// (people pick repositories next: [`picker`]). Quick, a few GitHub calls at most, and safe to run again.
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
    let outcome = SetUp {
        installation_id: id.clone(),
        account_login: login,
        organization: organization.slug,
        organization_created: created,
        note,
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
        if Organization::slug_taken(&slug).await? {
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

/// A page of the repository picker: the repositories `user_id` can reach through the organization's installations
/// (as of their last GitHub sign-in), matching `query`, with their permission and the organization's project already
/// linked to each (only `installation`'s, when given). Read from the database, so it pages hundreds at once; a search
/// over an installation the sign-in didn't list completely first asks GitHub once ([`search_github`], answered as
/// `search`). `can_add` is a repository they maintain or administer, not archived and not linked yet. Also the
/// organization's installations they reach, each with how many of its repositories were `listed` of its `total`, and
/// its newest pick still being made (for its progress).
///
/// # Errors
/// On a database error.
pub async fn picker(
    user_id: i64,
    organization_id: i64,
    installation: Option<&str>,
    query: &str,
    page: i64,
) -> laravel::Result<Value> {
    let q = query.trim().to_lowercase();
    let search = if q.is_empty() || page > 1 {
        "local"
    } else {
        search_github(user_id, organization_id, installation, query.trim()).await?
    };
    let only = installation.map(str::to_string);
    let page = page.max(1);
    let (limit, offset) = (PAGE_SIZE, (page - 1) * PAGE_SIZE);
    let rows = db::query!(
        "SELECT ur.installation_id, ur.repository_id, ur.full_name, ur.permission, ur.private, ur.archived, \
           (SELECT p.slug FROM projects p WHERE p.organization_id = {organization_id} AND p.forge = 'github' \
              AND p.deleted_at IS NULL \
              AND (p.repository_id = ur.repository_id OR lower(p.repository_url) LIKE '%/' || lower(ur.full_name)) \
            ORDER BY p.id LIMIT 1) AS project \
         FROM user_repositories ur JOIN github_installations g ON g.installation_id = ur.installation_id \
         WHERE ur.user_id = {user_id} AND g.organization_id = {organization_id} AND g.deleted_at IS NULL \
           AND g.suspended_at IS NULL AND strpos(lower(ur.full_name), {q}) > 0 \
           AND ({only}::text IS NULL OR ur.installation_id = {only}) \
         ORDER BY lower(ur.full_name) LIMIT {limit} OFFSET {offset}"
    )
    .select()
    .await?;
    let total: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM user_repositories ur JOIN github_installations g ON g.installation_id = ur.installation_id \
         WHERE ur.user_id = {user_id} AND g.organization_id = {organization_id} AND g.deleted_at IS NULL \
           AND g.suspended_at IS NULL AND strpos(lower(ur.full_name), {q}) > 0 \
           AND ({only}::text IS NULL OR ur.installation_id = {only})"
    )
    .scalar()
    .await?;
    let repositories = rows
        .iter()
        .map(|r| {
            let permission: String = r.try_get("permission")?;
            let archived: bool = r.try_get("archived")?;
            let project: Option<String> = r.try_get("project")?;
            let maintains = Permission::parse(&permission).is_some_and(|p| p >= Permission::Maintain);
            Ok(json!({
                "installation_id": r.try_get::<String>("installation_id")?,
                "repository_id": r.try_get::<String>("repository_id")?,
                "full_name": r.try_get::<String>("full_name")?,
                "permission": permission,
                "private": r.try_get::<bool>("private")?,
                "archived": archived,
                "can_add": maintains && !archived && project.is_none(),
                "project": project,
            }))
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let installations = db::query!(
        "SELECT g.installation_id, g.account_login, ui.repositories_listed, ui.repositories_total \
         FROM github_installations g \
         JOIN user_installations ui ON ui.installation_id = g.installation_id AND ui.user_id = {user_id} \
         WHERE g.organization_id = {organization_id} AND g.deleted_at IS NULL ORDER BY lower(g.account_login)"
    )
    .select()
    .await?
    .iter()
    .map(|r| {
        Ok(json!({
            "installation_id": r.try_get::<String>("installation_id")?,
            "account_login": r.try_get::<String>("account_login")?,
            "listed": r.try_get::<i32>("repositories_listed")?,
            "total": r.try_get::<Option<i32>>("repositories_total")?,
        }))
    })
    .collect::<laravel::Result<Vec<_>>>()?;
    let running: Option<i64> = db::query!(
        "SELECT id FROM repository_imports WHERE organization_id = {organization_id} AND user_id = {user_id} \
           AND finished_at IS NULL ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    let running = match running {
        Some(id) => import_state(organization_id, id).await?,
        None => Value::Null,
    };
    Ok(json!({
        "repositories": repositories,
        "total": total.unwrap_or(0),
        "page": page,
        "per_page": PAGE_SIZE,
        "query": query,
        "installations": installations,
        "running": running,
        "search": search,
        // How the listing after their last GitHub sign-in is going (`sign_in_sync::State`): the repositories above are
        // what the one before listed until it's `done`
        "sync": super::sign_in_sync::state(user_id).await?.as_str(),
    }))
}

/// Make the chosen repositories (GitHub's IDs) into projects of the organization: checked against what the person
/// can reach through its installations and maintain (in one query), then made by a queued job
/// ([`ImportRepositories`]) [`IMPORT_BATCH`] at a time. Repositories already linked are left out. Returns the pick's ID,
/// for its progress ([`import_state`]).
///
/// # Errors
/// 422 for none, more than [`IMPORT_LIMIT`], or one they can't add; 429 past [`PICKS_PER_PERSON_PER_HOUR`] or
/// [`PICKS_PER_ORGANIZATION_PER_DAY`], saying when to try again; database and queue errors.
pub async fn import(user: &User, organization_id: i64, repository_ids: &[String]) -> laravel::Result<i64> {
    if repository_ids.is_empty() {
        return Err(refused(422, "pick at least one repository"));
    }
    if repository_ids.len() > IMPORT_LIMIT {
        return Err(refused(422, format!("pick at most {IMPORT_LIMIT} repositories at a time")));
    }
    let user_id = user.id;
    let ids = Value::Array(repository_ids.iter().map(|i| Value::String(i.clone())).collect()).to_string();
    let rows = db::query!(
        "SELECT DISTINCT ON (ur.repository_id) ur.repository_id, ur.installation_id, ur.full_name, ur.permission, \
           ur.archived, EXISTS (SELECT 1 FROM projects p WHERE p.organization_id = {organization_id} \
             AND p.forge = 'github' AND p.deleted_at IS NULL AND (p.repository_id = ur.repository_id \
               OR lower(p.repository_url) LIKE '%/' || lower(ur.full_name))) AS linked \
         FROM user_repositories ur JOIN github_installations g ON g.installation_id = ur.installation_id \
         WHERE ur.user_id = {user_id} AND ur.repository_id IN (SELECT jsonb_array_elements_text({ids}::jsonb)) \
           AND g.organization_id = {organization_id} AND g.deleted_at IS NULL AND g.suspended_at IS NULL \
         ORDER BY ur.repository_id, ur.installation_id"
    )
    .select()
    .await?;
    let mut found = std::collections::HashMap::new();
    for r in &rows {
        found.insert(r.try_get::<String>("repository_id")?, r);
    }
    let mut requested = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for repository_id in repository_ids {
        if !seen.insert(repository_id.clone()) {
            continue;
        }
        let row = found
            .get(repository_id)
            .ok_or_else(|| refused(422, format!("repository {repository_id} isn't one you can add here")))?;
        let name: String = row.try_get("full_name")?;
        if row.try_get::<bool>("linked")? {
            continue;
        }
        let permission: String = row.try_get("permission")?;
        if row.try_get::<bool>("archived")?
            || !Permission::parse(&permission).is_some_and(|p| p >= Permission::Maintain)
        {
            return Err(refused(
                422,
                format!("{name}: only an admin or maintainer can add it (you have {permission} access)"),
            ));
        }
        requested.push(json!({
            "installation_id": row.try_get::<String>("installation_id")?,
            "repository_id": repository_id,
            "full_name": name,
        }));
    }
    if requested.is_empty() {
        return Err(refused(422, "those repositories are already projects here"));
    }
    let wanted = requested.len();
    let requested = Value::Array(requested).to_string();
    // The limits checked and the pick recorded under the organization's and the person's locks, so picks made at once
    // can't each fit under a limit the sum passes
    let id = db::transaction(async |_| {
        let (org_lock, user_lock) =
            (format!("repository-imports:org:{organization_id}"), format!("repository-imports:user:{user_id}"));
        db::query!("SELECT pg_advisory_xact_lock(hashtext({org_lock}))").statement().await?;
        db::query!("SELECT pg_advisory_xact_lock(hashtext({user_lock}))").statement().await?;
        within_pick_limits(user_id, organization_id, wanted).await?;
        let id: Option<i64> = db::query!(
            "INSERT INTO repository_imports (organization_id, user_id, requested) \
             VALUES ({organization_id}, {user_id}, {requested}::jsonb) RETURNING id"
        )
        .scalar()
        .await?;
        id.ok_or_else(|| laravel::Error::msg("no import row"))
    })
    .await?;
    ImportRepositories { import_id: id }.dispatch().await?;
    Ok(id)
}

/// Picks (repositories, and the time each pick leaves the window) within a window, oldest first.
async fn picks_in_window(user_id: Option<i64>, organization_id: Option<i64>) -> laravel::Result<Vec<(i64, String)>> {
    let rows = match (user_id, organization_id) {
        (Some(user_id), _) => {
            db::query!(
                "SELECT jsonb_array_length(requested)::BIGINT AS n, \
                   to_char((created_at + interval '1 hour') AT TIME ZONE 'UTC', 'HH24:MI') || ' UTC' || \
                     CASE WHEN ((created_at + interval '1 hour') AT TIME ZONE 'UTC')::date \
                       <> (now() AT TIME ZONE 'UTC')::date \
                     THEN to_char((created_at + interval '1 hour') AT TIME ZONE 'UTC', ' \"on\" FMDD Mon') ELSE '' END \
                     AS free_at \
                 FROM repository_imports WHERE user_id = {user_id} AND created_at > now() - interval '1 hour' \
                 ORDER BY created_at"
            )
            .select()
            .await?
        }
        (None, Some(organization_id)) => {
            db::query!(
                "SELECT jsonb_array_length(requested)::BIGINT AS n, \
                   to_char((created_at + interval '1 day') AT TIME ZONE 'UTC', 'HH24:MI') || ' UTC' || \
                     CASE WHEN ((created_at + interval '1 day') AT TIME ZONE 'UTC')::date \
                       <> (now() AT TIME ZONE 'UTC')::date \
                     THEN to_char((created_at + interval '1 day') AT TIME ZONE 'UTC', ' \"on\" FMDD Mon') ELSE '' END \
                     AS free_at \
                 FROM repository_imports WHERE organization_id = {organization_id} \
                   AND created_at > now() - interval '1 day' ORDER BY created_at"
            )
            .select()
            .await?
        }
        (None, None) => Vec::new(),
    };
    rows.iter().map(|r| Ok((r.try_get::<i64>("n")?, r.try_get::<String>("free_at")?))).collect()
}

/// When a pick of `wanted` fits under `limit`, given the picks in the window: `None` now, else the time enough of them
/// have left it (`14:20 UTC`, with the day when it isn't today: `09:05 UTC on 5 Dec`).
#[must_use]
pub fn fits_at(picks: &[(i64, String)], wanted: i64, limit: i64) -> Option<String> {
    let used: i64 = picks.iter().map(|(n, _)| n).sum();
    let mut over = used + wanted - limit;
    if over <= 0 {
        return None;
    }
    for (n, free_at) in picks {
        over -= n;
        if over <= 0 {
            return Some(free_at.clone());
        }
    }
    picks.last().map(|(_, at)| at.clone())
}

/// Refuse a pick of `wanted` repositories past either limit, saying when to try again.
async fn within_pick_limits(user_id: i64, organization_id: i64, wanted: usize) -> laravel::Result<()> {
    let wanted = i64::try_from(wanted).unwrap_or(i64::MAX);
    let mine = picks_in_window(Some(user_id), None).await?;
    if let Some(at) = fits_at(&mine, wanted, PICKS_PER_PERSON_PER_HOUR) {
        let used: i64 = mine.iter().map(|(n, _)| n).sum();
        return Err(refused(
            429,
            format!(
                "You've added {used} repositories in the last hour, and the most is {PICKS_PER_PERSON_PER_HOUR} an hour: \
                 try again at {at}."
            ),
        ));
    }
    let theirs = picks_in_window(None, Some(organization_id)).await?;
    if let Some(at) = fits_at(&theirs, wanted, PICKS_PER_ORGANIZATION_PER_DAY) {
        let used: i64 = theirs.iter().map(|(n, _)| n).sum();
        return Err(refused(
            429,
            format!(
                "This organization has added {used} repositories in the last day, and the most is \
                 {PICKS_PER_ORGANIZATION_PER_DAY} a day: try again at {at}."
            ),
        ));
    }
    Ok(())
}

/// A pick's progress: how many repositories it asked for, the projects made and the repositories not made (with
/// why) so far, and whether it's finished (or stopped on an error). `Value::Null` for another organization's.
///
/// # Errors
/// On a database error.
pub async fn import_state(organization_id: i64, id: i64) -> laravel::Result<Value> {
    let row = db::query!(
        "SELECT id, jsonb_array_length(requested) AS total, linked::text AS linked, skipped::text AS skipped, \
           finished_at IS NOT NULL AS finished, error FROM repository_imports \
         WHERE id = {id} AND organization_id = {organization_id}"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(Value::Null) };
    let parse = |t: String| serde_json::from_str::<Value>(&t).unwrap_or_else(|_| json!([]));
    Ok(json!({
        "id": row.try_get::<i64>("id")?,
        "total": row.try_get::<i32>("total")?,
        "linked": parse(row.try_get("linked")?),
        "skipped": parse(row.try_get("skipped")?),
        "finished": row.try_get::<bool>("finished")?,
        "error": row.try_get::<Option<String>>("error")?,
    }))
}

/// Make a pick's repositories into projects ([`import`]), one by one, saving its progress after each.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ImportRepositories {
    pub import_id: i64,
}

#[job]
impl ImportRepositories {
    async fn handle(self) -> laravel::Result<()> {
        use laravel::time::ToSpan;
        let more = super::calls::in_job("ImportRepositories", import_batch(self.import_id)).await?;
        if more {
            ImportRepositories { import_id: self.import_id }.dispatch().delay(IMPORT_PAUSE_SECONDS.seconds()).await?;
        }
        Ok(())
    }
}

/// Make the next [`IMPORT_BATCH`] of a pick's repositories into projects, saving progress after each. Returns whether
/// any are left for the next run.
///
/// # Errors
/// On a database error.
pub async fn import_batch(id: i64) -> laravel::Result<bool> {
    let Some(row) = db::query!(
        "SELECT organization_id, user_id, requested::text AS requested, linked::text AS linked, \
           skipped::text AS skipped, finished_at IS NOT NULL AS finished \
         FROM repository_imports WHERE id = {id}"
    )
    .select_one()
    .await?
    else {
        return Ok(false);
    };
    if row.try_get::<bool>("finished")? {
        return Ok(false);
    }
    fn parse<T: serde::de::DeserializeOwned>(t: &str) -> laravel::Result<T> {
        serde_json::from_str(t).map_err(|e| laravel::Error::msg(e.to_string()))
    }
    let organization_id: i64 = row.try_get("organization_id")?;
    let requested: Vec<Value> = parse(&row.try_get::<String>("requested")?)?;
    let mut linked: Vec<Linked> = parse(&row.try_get::<String>("linked")?)?;
    let mut skipped: Vec<Skipped> = parse(&row.try_get::<String>("skipped")?)?;
    let user = match row.try_get::<Option<i64>>("user_id")? {
        Some(u) => User::find(u).await?,
        None => None,
    };
    let Some(user) = user else {
        finish(id, Some("the person who picked these repositories is gone")).await?;
        return Ok(false);
    };
    // Each batch only while they're still an admin of the organization
    if role_in(organization_id, user.id).await? != Some(Role::Admin) {
        finish(id, Some("the person who picked these repositories isn't an admin of this organization any more"))
            .await?;
        return Ok(false);
    }
    let start = linked.len() + skipped.len();
    for r in requested.iter().skip(start).take(IMPORT_BATCH) {
        let name = r["full_name"].as_str().unwrap_or_default().to_string();
        let Some(repository) =
            Repository::parse(&name).map(|repo| repo.with_id(r["repository_id"].as_str().map(str::to_string)))
        else {
            skipped.push(Skipped { repository: name, reason: "not a repository name".into() });
            save_progress(id, &linked, &skipped).await?;
            continue;
        };
        match add_one(organization_id, &user, &repository).await {
            Ok(Ok(l)) => linked.push(l),
            Ok(Err(s)) => skipped.push(s),
            Err(e) => {
                save_progress(id, &linked, &skipped).await?;
                tracing::warn!(import = id, error = %e, "repository import stopped");
                finish(id, Some(&format!("{name}: {e}"))).await?;
                return Ok(false);
            }
        }
        save_progress(id, &linked, &skipped).await?;
    }
    if linked.len() + skipped.len() < requested.len() {
        return Ok(true);
    }
    finish(id, None).await?;
    Ok(false)
}

async fn save_progress(id: i64, linked: &[Linked], skipped: &[Skipped]) -> laravel::Result<()> {
    let linked = serde_json::to_string(linked).map_err(|e| laravel::Error::msg(e.to_string()))?;
    let skipped = serde_json::to_string(skipped).map_err(|e| laravel::Error::msg(e.to_string()))?;
    db::query!(
        "UPDATE repository_imports SET linked = {linked}::jsonb, skipped = {skipped}::jsonb, updated_at = now() \
         WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(())
}

async fn finish(id: i64, error: Option<&str>) -> laravel::Result<()> {
    let error = error.map(str::to_string);
    db::query!(
        "UPDATE repository_imports SET finished_at = now(), error = {error}, updated_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Make one repository into a project of the organization, linked through `link_repository`'s checks (the person's
/// permission, the installation): `Ok(Ok)` with the project (or the one already linked), `Ok(Err)` with why not.
async fn add_one(organization_id: i64, by: &User, repository: &Repository) -> laravel::Result<Result<Linked, Skipped>> {
    let path = repository.path.clone();
    if let Some(project) = linked_here(repository, organization_id).await? {
        return Ok(Ok(Linked { project, repository: path }));
    }
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    let Some(project) = new_project(organization_id, &name).await? else {
        return Ok(Err(Skipped { repository: path, reason: "no free project slug".into() }));
    };
    let (project_id, slug) = (project.id, project.slug.clone());
    match super::link::link_repository(project, by, &repository.url, None, false).await {
        Ok(_) => Ok(Ok(Linked { project: slug, repository: path })),
        Err(e) if e.status().is_client_error() => {
            db::query!("DELETE FROM projects WHERE id = {project_id}").delete().await?;
            Ok(Err(Skipped { repository: path, reason: e.to_string() }))
        }
        Err(e) => {
            db::query!("DELETE FROM projects WHERE id = {project_id}").delete().await?;
            Err(e)
        }
    }
}

/// The slug of a project of this organization already linked to the repository.
async fn linked_here(repository: &Repository, organization_id: i64) -> laravel::Result<Option<String>> {
    let (url, repo_id) = (repository.url.to_lowercase(), repository.id.clone());
    db::query!(
        "SELECT slug FROM projects \
         WHERE forge = 'github' AND organization_id = {organization_id} AND deleted_at IS NULL \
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
