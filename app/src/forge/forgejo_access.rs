//! How VisualCI reaches a linked Forgejo repository, and how it rechecks people's access (sc-8518).
//!
//! A repository on Codeberg (or the Forgejo `VISUALCI_FORGEJO_URL` names) is reached as VisualCI's bot, a collaborator
//! with Write access (`forge_installation` is `forgejo::BOT`). One on a server an organization added
//! (`forge::instances`) is reached with a token of a bot user the organization made there (`forge_installation` is
//! `gitlab_access::TOKEN`, sealed in `forge_token_enc`). Statuses, comments, the webhook and the sync all ask
//! [`access`].
//!
//! Forgejo shows a person's permission on a repository only to that person and the repository's admins, so the bot
//! can't recheck anyone. A sign-in instead stores the person's refresh token, sealed with the app key ([`remember`]),
//! and the hourly recheck ([`recheck_all`]) trades it for a new one and reads their repositories with it. A refresh
//! the server refuses (revoked, expired) removes the memberships that server gave until they sign in again: losing
//! access an hour late is better than keeping it.

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use super::gitlab_access::TOKEN;
use super::{ForgeKind, Identity, Repository, forgejo};
use crate::config::Forgejo;
use crate::models::Project;

/// How VisualCI reaches one linked repository.
pub struct Access {
    pub base: String,
    pub token: String,
    pub repository: Repository,
    /// VisualCI's own bot, rather than a token the organization gave.
    pub bot: bool,
}

/// How VisualCI reaches the project's linked Forgejo repository, when it does.
#[must_use]
pub fn access(project: &Project) -> Option<Access> {
    if project.forge.as_deref() != Some(ForgeKind::Forgejo.as_str()) {
        return None;
    }
    let repository = project.repository_url.as_deref().and_then(Repository::parse_forgejo)?;
    let repository = repository.with_id(project.repository_id.clone());
    match project.forge_installation.as_deref()? {
        forgejo::BOT => {
            let config = laravel::config();
            let forgejo = config.get::<Forgejo>()?;
            let base = forgejo.url.trim_end_matches('/').to_string();
            let token = forgejo.bot_token.clone().filter(|t| !t.is_empty())?;
            repository.site_url().eq_ignore_ascii_case(&base).then_some(Access { base, token, repository, bot: true })
        }
        TOKEN => {
            let token = laravel::crypt::decrypt_string(project.forge_token_enc.as_deref()?)
                .inspect_err(|_| tracing::warn!(project_id = project.id, "a project's Forgejo token doesn't open"))
                .ok()?;
            Some(Access { base: repository.site_url().to_string(), token, repository, bot: false })
        }
        _ => None,
    }
}

/// A stored refresh token, with the OAuth application that issued it: VisualCI's own (`instance` empty) or an
/// organization's server's (its ID), since a refresh token only works with the application it came from.
#[derive(Serialize, Deserialize)]
struct Stored {
    instance: Option<String>,
    token: String,
}

/// Store a Forgejo sign-in's refresh token on the person's identity, sealed. A sign-in without one (a server that
/// issued none) leaves the identity without one, and the recheck passes it by.
///
/// # Errors
/// On a database or encryption error.
pub async fn remember(
    user_id: i64,
    identity: &Identity,
    refresh: Option<&str>,
    instance: Option<&str>,
) -> laravel::Result<()> {
    let sealed = match refresh.filter(|t| !t.is_empty()) {
        Some(token) => {
            let stored = Stored { instance: instance.map(str::to_string), token: token.to_string() };
            let json = serde_json::to_string(&stored).map_err(|e| laravel::Error::msg(e.to_string()))?;
            Some(laravel::crypt::encrypt_string(&json).map_err(|e| laravel::Error::msg(e.to_string()))?)
        }
        None => None,
    };
    let (forge, site, forge_user_id) = (ForgeKind::Forgejo.as_str(), identity.site.clone(), identity.id.clone());
    db::query!(
        "UPDATE identities SET refresh_token_enc = {sealed}, refresh_failed_at = NULL, updated_at = now() \
         WHERE user_id = {user_id} AND forge = {forge} AND site = {site} AND forge_user_id = {forge_user_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Their memberships follow what the server lists for them, right after a sign-in: the callback answers at once and
/// leaves the listing to [`SyncForgejoAccess`], on the sign-in queue. It uses the refresh token the sign-in stored, as
/// the hourly recheck does, so no token goes on the queue.
///
/// # Errors
/// On a queue error.
pub async fn request(user_id: i64, site: &str) -> laravel::Result<()> {
    SyncForgejoAccess { user_id, site: site.to_string() }.dispatch().await?;
    Ok(())
}

#[derive(Queueable)]
pub struct SyncForgejoAccess {
    pub user_id: i64,
    pub site: String,
}

#[job(queue = "sign-in", tries = 1, timeout = 60.seconds())]
impl SyncForgejoAccess {
    async fn handle(self) -> laravel::Result<()> {
        let (forge, user_id, site) = (ForgeKind::Forgejo.as_str(), self.user_id, self.site);
        let id: Option<i64> = db::query!(
            "SELECT id FROM identities WHERE user_id = {user_id} AND forge = {forge} AND site = {site} \
             ORDER BY updated_at DESC LIMIT 1"
        )
        .scalar()
        .await?;
        let Some(id) = id else { return Ok(()) };
        match recheck(&Due { id, user_id, site }).await? {
            Rechecked::Skipped(why) => tracing::info!(identity = id, why, "Forgejo access not listed after a sign-in"),
            done => tracing::info!(identity = id, ?done, "Forgejo access listed after a sign-in"),
        }
        Ok(())
    }
}

/// One identity to recheck.
struct Due {
    id: i64,
    user_id: i64,
    site: String,
}

/// What one recheck did.
#[derive(Debug, PartialEq, Eq)]
pub enum Rechecked {
    /// Their memberships follow the server again; how many changed.
    Followed(usize),
    /// The server refused the refresh token: the memberships it gave were removed.
    Refused(usize),
    /// Nothing to do (no OAuth application to refresh with, a token that doesn't open).
    Skipped(&'static str),
}

/// How much of the hour the rechecks are spread over, leaving the rest for the last ones to run before the next sync.
pub const SPREAD_SECONDS: i64 = 50 * 60;

/// The queue the rechecks go on, after builds and sign-ins (`queue:work --queue=sign-in,default,low`).
pub const LOW_QUEUE: &str = "low";

/// Recheck everyone with a stored Forgejo refresh token: each one's memberships follow the repositories the server
/// lists for them now, in a job of their own ([`RecheckForgejoAccess`]). Codeberg takes about 8 s to answer
/// `/user/repos`, even for no repositories (11 Dec 2026), so rechecking everyone in the hourly sync would outgrow its
/// minute. The jobs go on the [`LOW_QUEUE`], spread evenly over [`SPREAD_SECONDS`]: Codeberg is run by volunteers, and
/// gets one call at a time from us, never a burst on the hour. Someone whose last recheck hasn't run yet isn't queued
/// again, unless it was queued over two hours ago (a job lost with its worker). One that fails (the server down) is
/// logged and tried again next hour. Returns how many were queued.
///
/// # Errors
/// On a database or queue error.
pub async fn recheck_all() -> laravel::Result<usize> {
    let forge = ForgeKind::Forgejo.as_str();
    let rows = db::query!(
        "UPDATE identities SET access_recheck_queued_at = now() \
         WHERE forge = {forge} AND refresh_token_enc IS NOT NULL \
           AND (access_recheck_queued_at IS NULL OR access_recheck_queued_at < now() - interval '2 hours') \
         RETURNING id, user_id, site"
    )
    .select()
    .await?;
    let mut rows: Vec<Due> = rows
        .iter()
        .map(|r| Ok(Due { id: r.try_get("id")?, user_id: r.try_get("user_id")?, site: r.try_get("site")? }))
        .collect::<laravel::Result<_>>()?;
    rows.sort_by_key(|d| d.id);
    let gap = SPREAD_SECONDS / i64::try_from(rows.len().max(1)).unwrap_or(i64::MAX);
    for (i, due) in (0i64..).zip(&rows) {
        RecheckForgejoAccess { id: due.id, user_id: due.user_id, site: due.site.clone() }
            .dispatch()
            .delay((i * gap).seconds())
            .await?;
    }
    Ok(rows.len())
}

/// One identity's hourly recheck ([`recheck_all`]).
#[derive(Queueable)]
pub struct RecheckForgejoAccess {
    pub id: i64,
    pub user_id: i64,
    pub site: String,
}

#[job(queue = "low", tries = 1, timeout = 60.seconds())]
impl RecheckForgejoAccess {
    async fn handle(self) -> laravel::Result<()> {
        let due = Due { id: self.id, user_id: self.user_id, site: self.site };
        match recheck(&due).await {
            Ok(Rechecked::Skipped(why)) => tracing::info!(identity = due.id, why, "Forgejo access not rechecked"),
            Ok(_) => {}
            Err(e) => tracing::warn!(identity = due.id, error = %e, "rechecking Forgejo access failed"),
        }
        let id = due.id;
        db::query!("UPDATE identities SET access_recheck_queued_at = NULL WHERE id = {id}").update().await?;
        Ok(())
    }
}

/// The base URL and OAuth application (ID, secret) a stored token belongs to.
async fn client_for(site: &str, stored: &Stored) -> laravel::Result<Option<(String, String, String)>> {
    match (&stored.instance, site) {
        (None, "") => {
            let config = laravel::config();
            let base = config.get::<Forgejo>().map(|f| f.url.trim_end_matches('/').to_string());
            let client = config.get::<laravel::config::social::Social>().and_then(|s| s.client("forgejo").cloned());
            Ok(base.zip(client).map(|(base, c)| (base, c.client_id, c.client_secret)))
        }
        (Some(pid), _) => {
            let Some(instance) = super::instances::named(&format!("forgejo-{pid}")).await.ok().flatten() else {
                return Ok(None);
            };
            let secret = instance.client_secret()?;
            Ok(Some((instance.base_url.clone(), instance.client_id.clone(), secret)))
        }
        (None, _) => Ok(None),
    }
}

/// A fresh access token for an identity, from its stored refresh token, with the server's base URL. The identity's row
/// is locked from reading the refresh token to storing the new one: Forgejo issues a new refresh token on each use,
/// and a second use of the old one (the hourly recheck and a link at once) would revoke the whole grant.
/// `Ok(Err(why))` when there's none to use; `Ok(Ok(None))` when the server refused it.
async fn fresh_token(identity_id: i64) -> laravel::Result<Result<Option<(String, String)>, &'static str>> {
    db::transaction(async |tx| {
        let sealed: Option<String> =
            db::query!(tx, "SELECT refresh_token_enc FROM identities WHERE id = {identity_id} FOR UPDATE")
                .scalar()
                .await?
                .flatten();
        let site: String =
            db::query!(tx, "SELECT site FROM identities WHERE id = {identity_id}").scalar().await?.unwrap_or_default();
        let Some(sealed) = sealed else { return Ok(Err("no refresh token is stored")) };
        let Ok(stored) = laravel::crypt::decrypt_string(&sealed)
            .map_err(|e| e.to_string())
            .and_then(|json| serde_json::from_str::<Stored>(&json).map_err(|e| e.to_string()))
        else {
            return Ok(Err("its refresh token doesn't open"));
        };
        let Some((base, client_id, secret)) = client_for(&site, &stored).await? else {
            return Ok(Err("the OAuth application it came from is gone"));
        };
        let Some((access, next)) = forgejo::refresh(&base, (&client_id, &secret), &stored.token).await? else {
            return Ok(Ok(None));
        };
        let json = serde_json::to_string(&Stored { instance: stored.instance, token: next })
            .map_err(|e| laravel::Error::msg(e.to_string()))?;
        let sealed = laravel::crypt::encrypt_string(&json).map_err(|e| laravel::Error::msg(e.to_string()))?;
        db::query!(
            tx,
            "UPDATE identities SET refresh_token_enc = {sealed}, updated_at = now() WHERE id = {identity_id}"
        )
        .update()
        .await?;
        Ok(Ok(Some((base, access))))
    })
    .await
}

async fn recheck(due: &Due) -> laravel::Result<Rechecked> {
    let ms = |since: std::time::Instant| u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
    let started = std::time::Instant::now();
    match fresh_token(due.id).await? {
        Err(why) => Ok(Rechecked::Skipped(why)),
        Ok(None) => refused(due.id, due.user_id, &due.site).await.map(Rechecked::Refused),
        Ok(Some((base, access))) => {
            // The token refresh, the `/user/repos` pages, then the database: each one's time in the log line
            let refresh_ms = ms(started);
            let listed = std::time::Instant::now();
            let (repositories, whole) = forgejo::repositories_listed(&base, &access).await?;
            let list_ms = ms(listed);
            let applied = std::time::Instant::now();
            let site = due.site.as_str();
            unlink_lost(due.user_id, &base, &repositories, whole).await?;
            let changed = crate::auth::memberships::apply(due.user_id, ForgeKind::Forgejo, site, &repositories).await?;
            tracing::info!(
                identity = due.id,
                repositories = repositories.len(),
                changed,
                refresh_ms,
                list_ms,
                apply_ms = ms(applied),
                "Forgejo access rechecked"
            );
            Ok(Rechecked::Followed(changed))
        }
    }
}

/// Unlink the projects `user_id` linked to repositories on `base` they're no longer an admin of, as the GitHub and
/// GitLab syncs do. A repository missing from their list counts only when the list is whole.
async fn unlink_lost(
    user_id: i64,
    base: &str,
    repositories: &[(Repository, super::Permission)],
    whole: bool,
) -> laravel::Result<()> {
    let forge = ForgeKind::Forgejo.as_str();
    let prefix = format!("{}/", base.trim_end_matches('/').to_ascii_lowercase());
    let rows = db::query!(
        "SELECT id, repository_id FROM projects WHERE forge = {forge} AND linked_by = {user_id} \
           AND repository_id IS NOT NULL AND deleted_at IS NULL AND starts_with(lower(repository_url), {prefix})"
    )
    .select()
    .await?;
    for row in rows {
        let (id, repo_id): (i64, String) = (row.try_get("id")?, row.try_get("repository_id")?);
        let permission = repositories.iter().find(|(r, _)| r.id.as_deref() == Some(repo_id.as_str())).map(|(_, p)| *p);
        let lost = match permission {
            Some(p) => p < super::Permission::Maintain,
            None => whole,
        };
        if lost {
            tracing::info!(project_id = id, user_id, "unlinked: its linker isn't an admin of the repository any more");
            super::link_lost::unlink_lost(id, super::link_lost::Lost::Linker).await?;
        }
    }
    Ok(())
}

/// The server refused the refresh token: the memberships it gave go, and the token is forgotten until they sign in.
async fn refused(identity_id: i64, user_id: i64, site: &str) -> laravel::Result<usize> {
    db::query!(
        "UPDATE identities SET refresh_token_enc = NULL, refresh_failed_at = now(), updated_at = now() \
         WHERE id = {identity_id}"
    )
    .update()
    .await?;
    tracing::info!(identity_id, user_id, "a Forgejo refresh token was refused: its access is removed");
    crate::auth::memberships::apply(user_id, ForgeKind::Forgejo, site, &[]).await
}

/// The person's own permission on a repository (`owner/name`) on the Forgejo at `site` ('' for VisualCI's own), read
/// with their stored refresh token. `Ok(Err(message))`, for them, when there's no token to read it with: they sign
/// in with that Forgejo again.
///
/// # Errors
/// When the server can't be reached or fails; on a database error.
pub async fn permission(
    user_id: i64,
    site: &str,
    path: &str,
) -> laravel::Result<Result<Option<super::Permission>, String>> {
    let forge = ForgeKind::Forgejo.as_str();
    let identity: Option<i64> = db::query!(
        "SELECT id FROM identities WHERE user_id = {user_id} AND forge = {forge} AND site = {site} ORDER BY id LIMIT 1"
    )
    .scalar()
    .await?;
    let again = |why: &str| Err(format!("sign in with {} again, to show you can manage {path} ({why})", label(site)));
    let Some(identity) = identity else { return Ok(again("not signed in there yet")) };
    match fresh_token(identity).await? {
        Err(why) => Ok(again(why)),
        Ok(None) => {
            refused(identity, user_id, site).await?;
            Ok(again("its sign-in was revoked"))
        }
        Ok(Some((base, access))) => {
            Ok(Ok(forgejo::repo(&base, &access, path).await?.as_ref().and_then(forgejo::permission_of)))
        }
    }
}

/// A Forgejo's name for messages: Codeberg (or the configured one's), else its address.
fn label(site: &str) -> String {
    if site.is_empty() { forgejo::name().to_string() } else { site.to_string() }
}
