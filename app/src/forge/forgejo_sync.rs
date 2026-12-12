//! The hourly Forgejo sync (sc-8518): what the GitLab sync (`gitlab_sync`) does, for repositories on Codeberg (as
//! VisualCI's bot) and on the Forgejos organizations added (each with its own token). A delivery can be missed and
//! Forgejo sends no event for a rename, a transfer or a change of visibility, so each run:
//!
//! - queues a recheck for everyone who signed in with a Forgejo, with their own refresh token
//!   (`forgejo_access::recheck_all`):
//!   Forgejo shows only the person (and the repository's admins) what they can reach. The person who linked a project
//!   and is no longer an admin of its repository unlinks it, as on GitHub and GitLab;
//! - reads each linked repository by its ID (`/repositories/{id}`), so a renamed or transferred repository is
//!   followed, and unlinks one the bot or token can no longer write to;
//! - follows each repository's visibility and default branch;
//! - lists the pull requests merged since the last run, so a merge whose delivery was missed still carries its
//!   approvals (`PullRequestMerged`, safe to receive twice);
//! - asks, once a day, whether each branch with builds waiting for review still exists, and closes the deleted ones'.
//!
//! Each step starts nothing past its deadline, so a run ends inside the job's minute; the next carries on.
//! `VISUALCI_FORGEJO_SYNC_HEARTBEAT` fails when Codeberg or the database can't answer, or the bot isn't configured. An
//! organization's own Forgejo not answering is its organization's to fix, so it's only logged.

use std::time::{Duration, Instant};

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::Value;

use super::events::{BranchClosed, PullRequestMerged};
use super::gitlab_access::TOKEN;
use super::{Permission, Repository, forgejo};
use crate::config::Forgejo;

/// How far into a run another repository may still be read.
pub const REPOS_UNTIL: Duration = Duration::from_secs(38);
/// How far into a run another branch may still be asked about.
pub const BRANCHES_UNTIL: Duration = Duration::from_secs(46);

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// Access rechecks queued, one for each person signed in with a Forgejo.
    pub rechecks: usize,
    pub unlinked: usize,
    pub renamed: usize,
    pub merged: usize,
    pub branches_closed: usize,
    /// Where the run's time went, for its log line: queueing everyone's access recheck, the linked repositories (each one
    /// read and its merges listed), and the deleted-branch check.
    pub recheck_ms: u64,
    pub repositories_ms: u64,
    pub branches_ms: u64,
}

fn ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A linked project, and how this run reaches it.
struct Linked {
    id: i64,
    base: String,
    token: String,
    repository: Repository,
    /// When to list merges from (RFC 3339, UTC).
    merged_after: String,
    /// VisualCI's own Forgejo, whose failures fail the heartbeat.
    ours: bool,
}

/// Every project linked to a Forgejo that VisualCI reaches: as the bot on its own Forgejo (`bot`), or with the
/// project's token on an organization's. A token that doesn't open leaves its project out.
async fn linked(own: Option<(&str, &str)>) -> laravel::Result<Vec<Linked>> {
    let rows = db::query!(
        "SELECT id, repository_url, repository_id, forge_installation, forge_token_enc, \
           to_char(COALESCE(gitlab_merges_checked_at - interval '10 minutes', now() - interval '1 day') \
             AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS merged_after \
         FROM projects WHERE forge = 'forgejo' AND forge_installation IS NOT NULL \
           AND repository_url IS NOT NULL AND deleted_at IS NULL ORDER BY id"
    )
    .select()
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let url: String = r.try_get("repository_url")?;
        let Some(repository) = Repository::parse_forgejo(&url) else { continue };
        let repository = repository.with_id(r.try_get("repository_id")?);
        let installation: String = r.try_get("forge_installation")?;
        let (base, token, ours) = match (installation.as_str(), own) {
            (forgejo::BOT, Some((base, token))) if repository.site_url().eq_ignore_ascii_case(base) => {
                (base.to_string(), token.to_string(), true)
            }
            (TOKEN, _) => {
                let sealed: Option<String> = r.try_get("forge_token_enc")?;
                let Some(token) = sealed.and_then(|t| laravel::crypt::decrypt_string(&t).ok()) else { continue };
                (repository.site_url().to_string(), token, false)
            }
            _ => continue,
        };
        out.push(Linked {
            id: r.try_get("id")?,
            base,
            token,
            repository,
            merged_after: r.try_get("merged_after")?,
            ours,
        });
    }
    Ok(out)
}

/// Run the sync. `own` is VisualCI's Forgejo and its bot's token, when they're configured.
///
/// # Errors
/// When VisualCI's own Forgejo can't answer for some repository (after doing what the rest allowed), or on a database
/// error.
pub async fn sync(own: Option<(&str, &str)>) -> laravel::Result<Synced> {
    let run = Instant::now();
    let started: Option<String> = db::query!("SELECT now()::text").scalar().await?;
    let mut synced = Synced { rechecks: super::forgejo_access::recheck_all().await?, ..Synced::default() };
    synced.recheck_ms = ms(run);
    let repositories_started = Instant::now();
    let mut failed: Option<laravel::Error> = None;
    let mut fail = |p: &Linked, e: laravel::Error, what: &str| {
        tracing::warn!(project_id = p.id, base = p.base, error = %e, what, "forgejo sync");
        if p.ours {
            failed.get_or_insert(e);
        }
    };
    let mut visible = Vec::new();
    for p in linked(own).await? {
        if run.elapsed() >= REPOS_UNTIL {
            tracing::info!("forgejo sync: out of time for repositories; the next run carries on");
            break;
        }
        match repository(&p, &mut synced).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                fail(&p, e, "reading the repository");
                continue;
            }
        }
        match forgejo::merged_since(&p.base, &p.token, &p.repository.path, &p.merged_after).await {
            Ok(list) => {
                for event in list.iter().flatten().filter_map(|pr| merged_event(p.id, pr)) {
                    event.dispatch().await?;
                    synced.merged += 1;
                }
                let id = p.id;
                db::query!("UPDATE projects SET gitlab_merges_checked_at = {started}::timestamptz WHERE id = {id}")
                    .update()
                    .await?;
            }
            Err(e) => fail(&p, e, "listing merged pull requests"),
        }
        visible.push(p);
    }
    synced.repositories_ms = ms(repositories_started);
    let branches_started = Instant::now();
    let closed = close_deleted_branches(&visible, run + BRANCHES_UNTIL).await;
    synced.branches_ms = ms(branches_started);
    match closed {
        Ok(n) => synced.branches_closed = n,
        Err(e) => {
            failed.get_or_insert(e);
        }
    }
    failed.map_or(Ok(synced), Err)
}

/// Read a linked repository by its ID and follow it: its new URL after a rename or transfer, its visibility and
/// default branch. Unlinks it when the bot or token can't write to it any more. `Ok(false)` when it was unlinked.
async fn repository(p: &Linked, synced: &mut Synced) -> laravel::Result<bool> {
    let api = match &p.repository.id {
        Some(id) => format!("/repositories/{id}"),
        None => format!("/repos/{}", p.repository.path),
    };
    let repo = forgejo::get(&p.base, &p.token, &api).await?;
    let writes = repo.as_ref().and_then(forgejo::permission_of).is_some_and(|w| w >= Permission::Write);
    let Some(repo) = repo.filter(|_| writes) else {
        tracing::info!(project_id = p.id, "unlinked: VisualCI can't write to its Forgejo repository any more");
        super::link_lost::unlink_lost(p.id, super::link_lost::Lost::Reach).await?;
        synced.unlinked += 1;
        return Ok(false);
    };
    let id = p.id;
    if let Some(now) = repo["html_url"].as_str().and_then(Repository::parse_forgejo)
        && now.url != p.repository.url
        && now.site_url().eq_ignore_ascii_case(&p.base)
    {
        let url = now.url;
        db::query!("UPDATE projects SET repository_url = {url}, updated_at = now() WHERE id = {id}").update().await?;
        tracing::info!(project_id = id, from = p.repository.url, to = url, "a Forgejo repository moved");
        synced.renamed += 1;
    }
    if let Some(facts) = forgejo::facts_of(&repo) {
        if p.repository.id.is_none() {
            let repo_id = facts.id.clone();
            db::query!("UPDATE projects SET repository_id = {repo_id} WHERE id = {id} AND repository_id IS NULL")
                .update()
                .await?;
        }
        super::visibility::follow_repository(id, facts.public).await?;
        super::default_branch::follow(id, &facts.default_branch).await?;
    }
    Ok(true)
}

/// A merged pull request as the event its webhook delivery would have dispatched. A fork's is `None`: its branch name
/// could be the repository's own branch of the same name.
#[must_use]
pub fn merged_event(project_id: i64, pr: &Value) -> Option<PullRequestMerged> {
    let (head_repo, base_repo) = (pr["head"]["repo"]["id"].as_i64(), pr["base"]["repo"]["id"].as_i64());
    if head_repo.is_none() || head_repo != base_repo || pr["merged"] != true {
        return None;
    }
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let head = text(&pr["head"]["ref"])?;
    let base = text(&pr["base"]["ref"])?;
    let head_sha = text(&pr["head"]["sha"]);
    let merge_commit = text(&pr["merge_commit_sha"]).or_else(|| head_sha.clone())?;
    Some(PullRequestMerged { project_id, head, base, merge_commit, head_sha })
}

/// Ask about the branches with CI builds waiting for review in `visible` repositories (not asked in the last day),
/// longest unasked first, starting none after `until`, and close the deleted ones' builds. Returns how many.
async fn close_deleted_branches(visible: &[Linked], until: Instant) -> laravel::Result<usize> {
    let mut closed = 0;
    for (project_id, branch) in super::gitlab_sync::branches_to_check("forgejo", None).await? {
        let Some(p) = visible.iter().find(|p| p.id == project_id) else { continue };
        if Instant::now() >= until {
            tracing::info!("forgejo sync: out of time for the deleted-branch check; the next run carries on");
            break;
        }
        match forgejo::branch_exists(&p.base, &p.token, &p.repository.path, &branch).await {
            Ok(true) => {}
            Ok(false) => {
                BranchClosed { project_id, branch: branch.clone(), why: "branch_deleted".into() }.dispatch().await?;
                closed += 1;
            }
            Err(e) if p.ours => return Err(e),
            Err(e) => {
                tracing::info!(project_id, error = %e, "forgejo sync: an organization's Forgejo didn't answer");
                continue;
            }
        }
        super::gitlab_sync::branch_checked(project_id, &branch).await?;
    }
    Ok(closed)
}

/// The hourly run.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncForgejo;

#[job]
impl SyncForgejo {
    async fn handle(self, forgejo: laravel::config::Section<Forgejo>) -> laravel::Result<()> {
        let base = forgejo.url.trim_end_matches('/').to_string();
        let token = forgejo.bot_token.clone().filter(|t| !t.is_empty());
        let result = super::calls::in_job("SyncForgejo", sync(token.as_deref().map(|t| (base.as_str(), t)))).await;
        let health = match (&result, &token) {
            (Err(e), _) => Err(e.to_string()),
            (Ok(_), None) => {
                Err("Forgejo's bot isn't configured (VISUALCI_FORGEJO_BOT_TOKEN), so Codeberg isn't synced".to_string())
            }
            (Ok(s), Some(_)) => {
                tracing::info!(
                    rechecks = s.rechecks,
                    unlinked = s.unlinked,
                    renamed = s.renamed,
                    merged = s.merged,
                    branches_closed = s.branches_closed,
                    recheck_ms = s.recheck_ms,
                    repositories_ms = s.repositories_ms,
                    branches_ms = s.branches_ms,
                    "forgejo sync"
                );
                Ok(())
            }
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::ForgejoSync, health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(SyncForgejo).hourly_at(45).without_overlapping().blocking();
}
