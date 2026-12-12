//! The hourly forge sync (sc-8900, the forge side), ported from today's `forge:sync` for GitHub:
//!
//! - links made before VisualCI stored GitHub's repository ID get it;
//! - links follow their repository's name by that ID, so a rename whose webhook was missed (an organization's rename
//!   sends none per repository) is followed within the hour ([`follow_renames`]);
//! - every linked repository's collaborators are kept from GitHub's latest answer ([`reach::reach`], asking again about
//!   answers over an hour old, as many as the run has time for) and everyone with a GitHub identity is rechecked from
//!   that, so access lost without a webhook goes within the hour or so;
//! - a project whose linker no longer maintains its repository (or whose repository the App can't see) is unlinked, so
//!   someone who lost access doesn't keep posting checks and comments through the App.
//!
//! Nobody's access changes until every linked repository has an answer from GitHub. When its rate limit runs low the
//! run stops and the next one picks up; that isn't a failure. `VISUALCI_FORGE_SYNC_HEARTBEAT` fails when GitHub or the database can't
//! answer, and when the App isn't configured. Each linked repository's visibility and licence are checked once a day per project
//! ([`recheck_due`]). Branches deleted without a pull request (GitHub doesn't send that event:
//! the App has no Contents permission) are found by asking about each branch with builds waiting for review, once a
//! day, and closed through `BranchClosed` ([`close_deleted_branches`], sc-8797). Those two can wait: a run starts no more
//! of them after [`SPARE_UNTIL`], so it ends within its timeout, and the next run carries on (VISUALCI-PROD-SERVER-B).
//! Each step logs how long it took. Self-managed GitLab follows (sc-8634).

use std::time::{Duration, Instant};

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};

use super::Permission;
use super::github_app;
use super::link_lost::Lost;
use super::reach::{self, Reach, Refresh};
use crate::config::GithubApp;

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub people: usize,
    pub changed: usize,
    /// Links whose repository was renamed or transferred (or its organization renamed) without a webhook saying so,
    /// given its URL now.
    pub renamed: usize,
    pub unlinked: usize,
    /// Projects made private, or no longer open source, by the daily recheck.
    pub open_source: usize,
    /// Branches found deleted, whose builds waiting for review were closed.
    pub branches_closed: usize,
    /// GitHub's rate limit ran low: nothing changed, the next run tries again.
    pub deferred: bool,
}

/// How far into a run the work that can wait for the next one (each project's daily licence check, the deleted-branch
/// check) may still start: the job's timeout is a minute, and a GitHub call already started may take a few seconds.
pub const SPARE_UNTIL: Duration = Duration::from_secs(40);

/// How far into a run [`reach::reach`] may still start asking GitHub about a repository (those it has no time for keep
/// their stored answers until the next run): before [`SPARE_UNTIL`], so the access is applied well inside the minute.
pub const REACH_UNTIL: Duration = Duration::from_secs(30);

/// Log that a step of the run finished, and how long it took.
fn took(step: &'static str, since: Instant) {
    tracing::info!(step, ms = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX), "forge sync step");
}

/// Run the sync for GitHub.
///
/// # Errors
/// When GitHub can't answer for some repository (other than a low rate limit: after doing everything else, its
/// stored answer standing until it's too old), or on a database error.
pub async fn sync_github(app: &GithubApp) -> laravel::Result<Synced> {
    let run = Instant::now();
    // Everyone is rechecked below: whoever a webhook queued before now needn't wait for their own run
    let started: Option<String> = db::query!("SELECT now()::text").scalar().await?;
    let people: Vec<i64> = db::query!("SELECT DISTINCT user_id FROM identities WHERE forge = 'github' AND site = ''")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("user_id"))
        .collect::<Result<_, _>>()?;
    let unseen = match backfill_ids(app).await {
        Ok(unseen) => unseen,
        Err(e) => return offline(&people, e).await,
    };
    took("backfill_ids", run);
    let step = Instant::now();
    let mut reach = match reach::reach(app, run + REACH_UNTIL, Refresh::Due).await {
        Ok(reach) => reach,
        Err(e) => return offline(&people, e).await,
    };
    took("reach", step);
    let step = Instant::now();
    let renamed = follow_renames(&reach).await?;
    let (changed, unlinked) = if reach.unanswered == 0 {
        let changed = reach::apply_reach(&reach, &people).await?;
        db::query!("DELETE FROM access_rechecks WHERE queued_at <= {started}::timestamptz").delete().await?;
        (changed, recheck_links(&reach, &unseen).await?)
    } else {
        // Applied once every linked repository has an answer: the next runs ask about the rest first
        tracing::info!(unanswered = reach.unanswered, "forge sync: not every linked repository has an answer yet");
        (0, 0)
    };
    took("apply_reach", step);
    let spare_until = run + SPARE_UNTIL;
    let step = Instant::now();
    // Each linked repository's visibility and licence, once a day per project, in an hour of its own
    let open_source = match recheck_due(app, spare_until).await {
        Ok(n) => n,
        Err(e) if github_app::rate_limited(&e) => 0,
        Err(e) => return Err(e),
    };
    took("recheck_due", step);
    let step = Instant::now();
    let branches_closed = match close_deleted_branches(app, 500, spare_until).await {
        Ok(n) => n,
        Err(e) if github_app::rate_limited(&e) => 0,
        Err(e) => return Err(e),
    };
    took("close_deleted_branches", step);
    // GitHub failed for some repository: the rest was done, and the run reports it
    if let Some(e) = reach.failed.take() {
        return Err(e);
    }
    Ok(Synced { people: people.len(), changed, renamed, unlinked, open_source, branches_closed, deferred: false })
}

/// GitHub couldn't be asked (a low rate limit, or an error): access is still applied from the stored answers, without
/// a GitHub call, so an answer past [`reach::HARD_MAX_AGE`] stops granting access whether or not GitHub answers. Nothing
/// is unlinked. A rate limit defers the run; another error is reported.
async fn offline(people: &[i64], error: laravel::Error) -> laravel::Result<Synced> {
    let reach = reach::stored_reach().await?;
    let changed = reach::apply_reach(&reach, people).await?;
    if github_app::rate_limited(&error) {
        return Ok(Synced { people: people.len(), changed, deferred: true, ..Synced::default() });
    }
    Err(error)
}

/// How many projects' daily checks run at once. Each is a few GitHub calls in a row (the repository, its licence file
/// and the files beside it), so one at a time reached about 40 projects in a run's 30 seconds: after #772's migration
/// made every linked project due at once, the backlog took hours, and a customer's default branch with it.
const CHECKS_AT_ONCE: usize = 8;

/// Check the projects due for their daily check ([`super::open_source::due_now`]), those whose default branch was
/// never followed first, then the longest unchecked, [`CHECKS_AT_ONCE`] at a time, starting none after `until`: the
/// rest stay due for the next run, which the run's log line counts. Returns how many were made private or stopped
/// being open source.
///
/// # Errors
/// On a database error.
pub async fn recheck_due(app: &GithubApp, until: Instant) -> laravel::Result<usize> {
    let due = super::open_source::due_now().await?;
    let (mut changed, mut checked) = (0, 0);
    for ids in due.chunks(CHECKS_AT_ONCE) {
        if Instant::now() >= until {
            break;
        }
        let answers = futures_util::future::join_all(ids.iter().map(|id| super::open_source::refresh(app, *id))).await;
        checked += ids.len();
        for answer in answers {
            changed += usize::from(answer?);
        }
    }
    let left = due.len() - checked;
    tracing::info!(checked, left, "forge sync: daily repository checks");
    if left > 0 {
        tracing::info!("forge sync: out of time for the daily repository checks; the next run carries on");
    }
    Ok(changed)
}

/// Give links without GitHub's repository ID their ID. Returns the projects whose repository the App can't see.
async fn backfill_ids(app: &GithubApp) -> laravel::Result<Vec<i64>> {
    let rows = db::query!(
        "SELECT id, repository_url, forge_installation FROM projects \
         WHERE forge = 'github' AND repository_id IS NULL AND repository_url IS NOT NULL \
           AND forge_installation IS NOT NULL AND deleted_at IS NULL"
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
                // Not an ID another live project has: a repository has one project (`projects_repository_id_live`)
                db::query!(
                    "UPDATE projects SET repository_id = {repository_id}, updated_at = now() WHERE id = {id} \
                       AND NOT EXISTS (SELECT 1 FROM projects o WHERE o.forge = 'github' \
                         AND o.repository_id = {repository_id} AND o.deleted_at IS NULL)"
                )
                .update()
                .await?;
            }
            None => unseen.push(id),
        }
    }
    Ok(unseen)
}

/// Give links the URL their repository has now, by GitHub's ID ([`Reach::paths`]): a repository renamed or transferred,
/// or an organization renamed (which sends no per-repository `renamed` delivery), whose webhook was missed. Only links
/// through the installation that read it, and only where that installation could list its collaborators, so a project
/// is never pointed at an owner its installation doesn't cover. A URL is replaced only if it's still the one read before
/// GitHub was asked ([`Reach::links`]): a webhook that moved it meanwhile knows a newer name than this run read. The
/// repository picker's cached names follow too. Returns how many projects changed.
///
/// # Errors
/// On a database error.
pub async fn follow_renames(reach: &Reach) -> laravel::Result<usize> {
    let list: Vec<serde_json::Value> = reach
        .links
        .iter()
        .filter_map(|l| {
            let path = reach.paths.get(&(l.repository_id.clone(), l.installation.clone()))?;
            Some(serde_json::json!({
                "project": l.project_id, "url": l.url, "id": l.repository_id, "installation": l.installation,
                "path": path,
            }))
        })
        .collect();
    if list.is_empty() {
        return Ok(0);
    }
    let list = serde_json::Value::Array(list).to_string();
    // A GitHub project's URL is always on github.com: `Repository::parse` gives `forge = 'github'` only to github.com
    // (another `GITHUB_URL` is for testing and local only, `forge::check_github`), so the host is fixed here. The
    // picker's cache is updated in a data-modifying CTE, which Postgres runs whether or not the outer query reads it.
    let rows = db::query!(
        "WITH r AS (SELECT * FROM jsonb_to_recordset({list}::jsonb) \
           AS x(project bigint, url text, id text, installation text, path text)), \
         picker AS (UPDATE user_repositories u SET full_name = n.path \
           FROM (SELECT DISTINCT id, installation, path FROM r) n \
           WHERE u.repository_id = n.id AND u.installation_id = n.installation AND u.full_name <> n.path) \
         UPDATE projects p SET repository_url = 'https://github.com/' || r.path, updated_at = now() FROM r \
         WHERE p.id = r.project AND p.forge = 'github' AND p.repository_id = r.id \
           AND p.forge_installation = r.installation AND p.deleted_at IS NULL \
           AND p.repository_url IS NOT DISTINCT FROM r.url \
           AND p.repository_url IS DISTINCT FROM 'https://github.com/' || r.path \
         RETURNING p.id, p.repository_url"
    )
    .select()
    .await?;
    for r in &rows {
        let (id, url): (i64, String) = (r.try_get("id")?, r.try_get("repository_url")?);
        tracing::info!(project_id = id, url, "its repository was renamed: following it");
    }
    Ok(rows.len())
}

/// Unlink projects whose linker no longer has Maintain or Admin on the repository, or whose repository the App can't
/// see. Returns how many.
async fn recheck_links(reach: &Reach, unseen: &[i64]) -> laravel::Result<usize> {
    let rows = db::query!(
        "SELECT p.id, p.repository_id, i.forge_user_id FROM projects p \
         LEFT JOIN identities i ON i.user_id = p.linked_by AND i.forge = 'github' AND i.site = '' \
         WHERE p.forge = 'github' AND p.forge_installation IS NOT NULL AND p.linked_by IS NOT NULL \
           AND p.deleted_at IS NULL"
    )
    .select()
    .await?;
    // The App can't see these repositories any more: unseen by ID, or with no answer for its collaborators
    let mut gone: Vec<i64> = unseen.to_vec();
    let mut lost: Vec<i64> = unseen.to_vec();
    for r in rows {
        let (id, repository_id, linker): (i64, Option<String>, Option<String>) =
            (r.try_get("id")?, r.try_get("repository_id")?, r.try_get("forge_user_id")?);
        let Some(repository_id) = repository_id else { continue };
        // Too old an answer grants nothing, but says nothing about the linker either
        if reach.expired.contains(&repository_id) {
            continue;
        }
        let permission = linker
            .as_ref()
            .and_then(|linker| reach.repositories.get(&repository_id).and_then(|people| people.get(linker)));
        if !permission.is_some_and(|p| *p >= Permission::Maintain) {
            lost.push(id);
            if !reach.repositories.contains_key(&repository_id) {
                gone.push(id);
            }
        }
    }
    lost.sort_unstable();
    lost.dedup();
    for &id in &lost {
        tracing::info!(project_id = id, "unlinked: its linker lost access, or the App can't see the repository");
        let why = if gone.contains(&id) { Lost::Reach } else { Lost::Linker };
        super::link_lost::unlink_lost(id, why).await?;
    }
    Ok(lost.len())
}

/// Unlink a project: it posts nothing more, and its organization's people stop getting roles through it. An admin
/// removing the server it's on uses this; a sync that finds the link lost uses [`super::link_lost::unlink_lost`],
/// which says why.
///
/// # Errors
/// On a database error.
pub async fn unlink(id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE projects SET forge_installation = NULL, forge_token_enc = NULL, forge_token_expires_on = NULL, forge_webhook_at = NULL, gitlab_webhook_secret_enc = NULL, \
           linked_by = NULL, updated_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Ask GitHub about up to `limit` branches with CI builds waiting for review (not a fork's, not asked in the last
/// day), longest unasked first, starting none after `until`, and close the ones that are gone through
/// `BranchClosed { why: "branch_deleted" }`, which the domain handles. A project linked to no repository is asked about
/// through the repository its builds name (`environment_info.repository_url`), when its organization's own GitHub
/// installation is on that repository's account: a project that uploads with a token alone kept its deleted branches'
/// builds waiting for ever (docspring/visualci-smoke, 24 builds of a deleted probe branch, 9 Dec 2026). Each repository is
/// asked about once per run, then each of its branches. A branch GitHub couldn't answer for is asked about again the next day, not every hour.
/// Returns how many were gone.
///
/// # Errors
/// When GitHub's rate limit is low, or on a database error.
pub async fn close_deleted_branches(app: &GithubApp, limit: i64, until: Instant) -> laravel::Result<usize> {
    let rows = db::query!(
        "SELECT b.project_id, b.branch, p.repository_id, \
           COALESCE(p.repository_url, MAX(b.environment_info->>'repository_url')) AS repository_url, \
           COALESCE(p.forge_installation, MAX(g.installation_id)) AS forge_installation \
         FROM builds b JOIN projects p ON p.id = b.project_id \
         LEFT JOIN github_installations g ON p.forge IS NULL AND g.organization_id = p.organization_id \
           AND g.deleted_at IS NULL AND g.suspended_at IS NULL \
           AND lower(g.account_login) = lower(split_part( \
             substring(b.environment_info->>'repository_url' from '^https://github\\.com/(.+)$'), '/', 1)) \
         LEFT JOIN branch_checks c ON c.project_id = b.project_id AND c.branch = b.branch \
         WHERE b.review_state = 'pending' AND b.mode = 'ci' AND b.branch <> '' AND position(':' in b.branch) = 0 \
           AND p.deleted_at IS NULL \
           AND ((p.forge = 'github' AND p.forge_installation IS NOT NULL) OR g.installation_id IS NOT NULL) \
           AND (c.checked_at IS NULL OR c.checked_at < now() - interval '1 day') \
         GROUP BY b.project_id, b.branch, p.repository_id, p.repository_url, p.forge_installation, c.checked_at \
         ORDER BY c.checked_at NULLS FIRST, b.project_id, b.branch LIMIT {limit}"
    )
    .select()
    .await?;
    let mut closed = 0;
    let mut tokens: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    // Whether the installation sees each repository, asked once per run
    let mut seen: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    for r in rows {
        if Instant::now() >= until {
            tracing::info!("forge sync: out of time for the deleted-branch check; the next run carries on");
            break;
        }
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
        // By GitHub's ID when known, so a renamed repository or organization is still found
        let Some(path) = github_app::linked_repo_api(repository_id.as_deref(), url.as_deref()) else { continue };
        let exists = async {
            let visible = match seen.get(&path) {
                Some(v) => *v,
                None => {
                    let v = github_app::get(&token, &path).await?.is_some();
                    seen.insert(path.clone(), v);
                    v
                }
            };
            if !visible {
                return Ok(None);
            }
            let encoded: String = branch
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect();
            Ok::<_, laravel::Error>(Some(
                github_app::get(&token, &format!("{path}/branches/{encoded}")).await?.is_some(),
            ))
        };
        match exists.await {
            Ok(Some(false)) => {
                super::events::BranchClosed { project_id, branch: branch.clone(), why: "branch_deleted".into() }
                    .dispatch()
                    .await?;
                closed += 1;
            }
            Ok(_) => {}
            Err(e) if github_app::rate_limited(&e) => return Err(e),
            Err(e) => tracing::warn!(error = %e, repo = path, branch, "asking whether a branch exists"),
        }
        super::gitlab_sync::branch_checked(project_id, &branch).await?;
    }
    Ok(closed)
}

/// The hourly run.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncForges;

#[job]
impl SyncForges {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        if app.app_id.as_deref().is_none_or(str::is_empty) {
            let health =
                Err("the GitHub App isn't configured (VISUALCI_GITHUB_APP_ID), so nobody's access is rechecked".into());
            crate::heartbeat::push(crate::heartbeat::Heartbeat::ForgeSync, health).await;
            return Ok(());
        }
        let result = super::calls::in_job("SyncForges", sync_github(&app)).await;
        let health = match &result {
            Err(e) => Err(e.to_string()),
            Ok(s) => {
                tracing::info!(
                    people = s.people,
                    changed = s.changed,
                    renamed = s.renamed,
                    unlinked = s.unlinked,
                    open_source = s.open_source,
                    branches_closed = s.branches_closed,
                    deferred = s.deferred,
                    "forge sync"
                );
                Ok(())
            }
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::ForgeSync, health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(SyncForges).hourly().without_overlapping().blocking();
}
