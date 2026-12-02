//! The hourly forge sync (sc-8900, the forge side), ported from today's `forge:sync` for GitHub:
//!
//! - links made before VisualCI stored GitHub's repository ID get it;
//! - every linked repository's collaborators are listed once ([`webhooks::reach`]) and everyone with a GitHub identity
//!   is rechecked from that, so access lost without a webhook goes within the hour;
//! - a project whose linker no longer maintains its repository (or whose repository the App can't see) is unlinked, so
//!   someone who lost access doesn't keep posting checks and comments through the App.
//!
//! Nothing changes unless GitHub answered for every repository. When its rate limit runs low the run stops and the
//! next one picks up; that isn't a failure. `VISUALCI_FORGE_SYNC_HEARTBEAT` fails when GitHub or the database can't
//! answer, and when the App isn't configured. Each linked repository's visibility and licence are checked once a day per project
//! (`open_source::recheck_due`). Branches deleted without a pull request (GitHub doesn't send that event:
//! the App has no Contents permission) are found by asking about each branch with builds waiting for review, once a
//! day, and closed through `BranchClosed` ([`close_deleted_branches`], sc-8797). Self-managed GitLab follows (sc-8634).

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};

use super::Permission;
use super::github_app::{self, GithubApp};
use super::webhooks::{self, Reach};

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub people: usize,
    pub changed: usize,
    pub unlinked: usize,
    /// Projects made private, or no longer open source, by the daily recheck.
    pub open_source: usize,
    /// Branches found deleted, whose builds waiting for review were closed.
    pub branches_closed: usize,
    /// GitHub's rate limit ran low: nothing changed, the next run tries again.
    pub deferred: bool,
}

/// Run the sync for GitHub.
///
/// # Errors
/// When GitHub can't answer for some repository (other than a low rate limit), or on a database error.
pub async fn sync_github(app: &GithubApp) -> laravel::Result<Synced> {
    let unseen = match backfill_ids(app).await {
        Ok(unseen) => unseen,
        Err(e) if github_app::rate_limited(&e) => return Ok(Synced { deferred: true, ..Synced::default() }),
        Err(e) => return Err(e),
    };
    let reach = match webhooks::reach(app).await {
        Ok(reach) => reach,
        Err(e) if github_app::rate_limited(&e) => return Ok(Synced { deferred: true, ..Synced::default() }),
        Err(e) => return Err(e),
    };
    let people: Vec<i64> = db::query!("SELECT DISTINCT user_id FROM identities WHERE forge = 'github' AND site = ''")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("user_id"))
        .collect::<Result<_, _>>()?;
    let changed = webhooks::apply_reach(&reach, &people).await?;
    let unlinked = recheck_links(&reach, &unseen).await?;
    // Each linked repository's visibility and licence, once a day per project, in an hour of its own
    let open_source = match super::open_source::recheck_due(app).await {
        Ok(n) => n,
        Err(e) if github_app::rate_limited(&e) => 0,
        Err(e) => return Err(e),
    };
    let branches_closed = match close_deleted_branches(app, 500).await {
        Ok(n) => n,
        Err(e) if github_app::rate_limited(&e) => 0,
        Err(e) => return Err(e),
    };
    Ok(Synced { people: people.len(), changed, unlinked, open_source, branches_closed, deferred: false })
}

/// Give links without GitHub's repository ID their ID. Returns the projects whose repository the App can't see.
async fn backfill_ids(app: &GithubApp) -> laravel::Result<Vec<i64>> {
    let rows = db::query!(
        "SELECT id, repository_url, forge_installation FROM projects \
         WHERE forge = 'github' AND repository_id IS NULL AND repository_url IS NOT NULL \
           AND forge_installation IS NOT NULL"
    )
    .select()
    .await?;
    let mut unseen = Vec::new();
    for r in rows {
        let (id, url, installation): (i64, String, String) =
            (r.try_get("id")?, r.try_get("repository_url")?, r.try_get("forge_installation")?);
        let Some(repository) = super::Repository::parse(&url) else { continue };
        let token = github_app::installation_token(app, &installation).await?;
        match github_app::repository_id(&token, &repository.path).await? {
            Some(repository_id) => {
                db::query!("UPDATE projects SET repository_id = {repository_id}, updated_at = now() WHERE id = {id}")
                    .update()
                    .await?;
            }
            None => unseen.push(id),
        }
    }
    Ok(unseen)
}

/// Unlink projects whose linker no longer has Maintain or Admin on the repository, or whose repository the App can't
/// see. Returns how many.
async fn recheck_links(reach: &Reach, unseen: &[i64]) -> laravel::Result<usize> {
    let rows = db::query!(
        "SELECT p.id, p.repository_id, i.forge_user_id FROM projects p \
         LEFT JOIN identities i ON i.user_id = p.linked_by AND i.forge = 'github' AND i.site = '' \
         WHERE p.forge = 'github' AND p.forge_installation IS NOT NULL AND p.linked_by IS NOT NULL"
    )
    .select()
    .await?;
    let mut lost: Vec<i64> = unseen.to_vec();
    for r in rows {
        let (id, repository_id, linker): (i64, Option<String>, Option<String>) =
            (r.try_get("id")?, r.try_get("repository_id")?, r.try_get("forge_user_id")?);
        let Some(repository_id) = repository_id else { continue };
        let permission = linker
            .as_ref()
            .and_then(|linker| reach.repositories.get(&repository_id).and_then(|people| people.get(linker)));
        if !permission.is_some_and(|p| *p >= Permission::Maintain) {
            lost.push(id);
        }
    }
    lost.sort_unstable();
    lost.dedup();
    for &id in &lost {
        tracing::info!(project_id = id, "unlinked: its linker lost access, or the App can't see the repository");
        db::query!(
            "UPDATE projects SET forge_installation = NULL, forge_token_enc = NULL, forge_webhook_at = NULL, \
               linked_by = NULL, updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
    }
    Ok(lost.len())
}

/// Ask GitHub about up to `limit` branches with CI builds waiting for review (not a fork's, not asked in the last
/// day), and close the ones that are gone through `BranchClosed { why: "branch_deleted" }`, which the domain handles.
/// Returns how many were gone.
///
/// # Errors
/// When GitHub's rate limit is low, or on a database error; one branch GitHub can't answer for is skipped.
pub async fn close_deleted_branches(app: &GithubApp, limit: i64) -> laravel::Result<usize> {
    let rows = db::query!(
        "SELECT DISTINCT b.project_id, b.branch, p.repository_id, p.repository_url, p.forge_installation \
         FROM builds b JOIN projects p ON p.id = b.project_id \
         LEFT JOIN branch_checks c ON c.project_id = b.project_id AND c.branch = b.branch \
         WHERE b.review_state = 'pending' AND b.mode = 'ci' AND b.branch <> '' AND position(':' in b.branch) = 0 \
           AND p.forge = 'github' AND p.forge_installation IS NOT NULL \
           AND (c.checked_at IS NULL OR c.checked_at < now() - interval '1 day') \
         ORDER BY b.project_id, b.branch LIMIT {limit}"
    )
    .select()
    .await?;
    let mut closed = 0;
    let mut tokens: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for r in rows {
        let (project_id, branch, installation): (i64, String, String) =
            (r.try_get("project_id")?, r.try_get("branch")?, r.try_get("forge_installation")?);
        let (repository_id, url): (Option<String>, Option<String>) =
            (r.try_get("repository_id")?, r.try_get("repository_url")?);
        let token = match tokens.get(&installation) {
            Some(t) => t.clone(),
            None => {
                let t = github_app::installation_token(app, &installation).await?;
                tokens.insert(installation.clone(), t.clone());
                t
            }
        };
        let path = match repository_id.as_deref() {
            Some(id) => github_app::repository_path(&token, id).await?,
            None => url.as_deref().and_then(super::Repository::parse).map(|r| r.path),
        };
        let Some(path) = path else { continue };
        match github_app::branch_exists(&token, &path, &branch).await {
            Ok(Some(false)) => {
                super::events::BranchClosed { project_id, branch: branch.clone(), why: "branch_deleted".into() }
                    .dispatch()
                    .await?;
                closed += 1;
            }
            Ok(_) => {}
            Err(e) if github_app::rate_limited(&e) => return Err(e),
            Err(e) => {
                tracing::warn!(error = %e, repo = path, branch, "asking whether a branch exists");
                continue;
            }
        }
        db::query!(
            "INSERT INTO branch_checks (project_id, branch, checked_at) VALUES ({project_id}, {branch}, now()) \
             ON CONFLICT (project_id, branch) DO UPDATE SET checked_at = now()"
        )
        .statement()
        .await?;
    }
    Ok(closed)
}

/// The hourly run.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncForges;

#[job]
impl SyncForges {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        let mut problems = Vec::new();
        // GitLab: memberships, webhooks not working yet, and the bot's token, whether or not GitHub is set up here
        match super::gitlab_sync::sync_gitlab().await {
            Ok(s) => {
                tracing::info!(people = s.people, changed = s.changed, failed_sites = ?s.failed_sites, "GitLab sync");
                if !s.failed_sites.is_empty() {
                    problems.push(format!("GitLab couldn't be read at {}", s.failed_sites.join(", ")));
                }
            }
            Err(e) => problems.push(format!("GitLab sync: {e}")),
        }
        match super::gitlab_hooks::add_waiting().await {
            Ok(0) => {}
            Ok(added) => tracing::info!(added, "GitLab webhooks added"),
            Err(e) => tracing::warn!(error = %e, "adding GitLab webhooks"),
        }
        problems.extend(super::gitlab_sync::bot_token_problem().await);
        let result = if app.app_id.as_deref().is_none_or(str::is_empty) {
            problems.push("the GitHub App isn't configured (GITHUB_APP_ID), so nobody's access is rechecked".into());
            Ok(())
        } else {
            let result = sync_github(&app).await;
            match &result {
                Err(e) => problems.push(e.to_string()),
                Ok(s) => tracing::info!(
                    people = s.people,
                    changed = s.changed,
                    unlinked = s.unlinked,
                    open_source = s.open_source,
                    branches_closed = s.branches_closed,
                    deferred = s.deferred,
                    "forge sync"
                ),
            }
            result.map(|_| ())
        };
        let health = if problems.is_empty() { Ok(()) } else { Err(problems.join("; ")) };
        crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", health).await;
        result
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(SyncForges).hourly().without_overlapping();
}
