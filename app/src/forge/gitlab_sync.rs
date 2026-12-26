//! The hourly GitLab sync (sc-11969): what the GitHub sync (`forge::sync`) does, for projects linked through VisualCI's
//! GitLab bot, and (sc-12318) for those linked with their own token on an organization's GitLab. Project hooks carry no member events and a delivery can be missed, so each run:
//!
//! - lists everyone with access to each linked project (`/projects/:id/members/all`, inherited and invited groups'
//!   members included) and recomputes the memberships of everyone who signed in with that GitLab from them, as a
//!   sign-in does ([`crate::auth::memberships::apply`]): access lost in GitLab goes within the hour, not at the
//!   person's next sign-in;
//! - unlinks a project whose bot is gone or below Developer, or whose linker is below Maintainer, as the GitHub sync
//!   unlinks one whose linker lost Maintain;
//! - reads each project's visibility, which its VisualCI project follows: public exactly when GitLab says it is
//!   (sc-12351, `visibility::follow_repository`);
//! - lists the merge requests merged since its last run, so a merge whose delivery was missed still carries its
//!   approvals (`PullRequestMerged`, safe to receive twice);
//! - asks, once a day, whether each branch with builds waiting for review still exists, and closes the deleted ones'
//!   (`BranchClosed`).
//!
//! Nobody's access changes unless every linked project answered: a project missing from a run would take away
//! everyone's access through it. GitLab answers members in one call per 100, so a run is a few calls per project;
//! the steps start nothing past their deadlines ([`MEMBERS_UNTIL`] and the rest), so a run ends inside the job's
//! minute however many projects there are, and the next carries on. Projects on the GitLabs organizations added run in
//! their own job ([`SyncGitlabInstances`], [`sync_instances`]), each with its own token, so a slow one never takes the
//! minute gitlab.com's need.
//! `VISUALCI_GITLAB_SYNC_HEARTBEAT` fails when the database can't answer, GitLab refuses or fails two runs in a row, or
//! the bot isn't configured, and from [`BOT_TOKEN_WARN_DAYS`] before the bot's token expires (GitLab caps a personal
//! access token at a year, and an expired one stops every status and note): `docs/deploy.md` says how to make one.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::Value;

use super::events::{BranchClosed, PullRequestMerged};
use super::{ForgeKind, Permission, Repository, gitlab};
use crate::config::Gitlab;

/// How far into a run the members of another project may still be asked for.
pub const MEMBERS_UNTIL: Duration = Duration::from_secs(30);
/// How far into a run another project's merges may still be listed.
pub const MERGES_UNTIL: Duration = Duration::from_secs(38);
/// How far into a run another branch may still be asked about.
pub const BRANCHES_UNTIL: Duration = Duration::from_secs(44);

/// How many days before the bot's token expires the heartbeat starts failing.
pub const BOT_TOKEN_WARN_DAYS: i64 = 30;

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub people: usize,
    pub changed: usize,
    pub unlinked: usize,
    /// Merged merge requests read, each dispatched as `PullRequestMerged`.
    pub merged: usize,
    pub branches_closed: usize,
}

/// A linked project, and how this run reaches it.
struct Linked {
    id: i64,
    /// The token VisualCI calls GitLab with for it: the bot's, or the project's own.
    token: String,
    /// The GitLab user that token acts as (`None`: GitLab didn't say, so the project counts as unanswered).
    agent: Option<String>,
    repository: Repository,
    /// GitLab's project ID, else its path.
    reference: String,
    linked_by: Option<i64>,
    /// When to list merges from (RFC 3339).
    merged_after: String,
}

/// Log that a step of the run finished, and how long it took.
fn took(step: &'static str, since: Instant) {
    tracing::info!(step, ms = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX), "gitlab sync step");
}

/// Run the sync against VisualCI's GitLab, as its bot (`token`).
///
/// # Errors
/// When GitLab can't answer for some project (after doing what the rest allowed), or on a database error.
pub async fn sync(base: &str, token: &str) -> laravel::Result<Synced> {
    let run = Instant::now();
    let base = base.trim_end_matches('/');
    let started: Option<String> = db::query!("SELECT now()::text").scalar().await?;
    let bot = gitlab::user_id(base, token).await?;
    let mut linked = linked(gitlab::BOT).await?;
    linked.retain(|p| p.repository.site_url().eq_ignore_ascii_case(base));
    for p in &mut linked {
        (p.token, p.agent) = (token.to_string(), Some(bot.clone()));
    }
    let (synced, failed) = sync_site(base, &linked, gitlab::BOT, run, started.as_deref()).await?;
    failed.map_or(Ok(synced), Err)
}

/// Run the sync for each GitLab an organization added, with each project's own token. A GitLab that doesn't answer is
/// its organization's to fix, not VisualCI's: it's logged, and nothing changes on it until it answers. Sites run in
/// turn, each starting none of a step past its deadline, counted from the run's start.
///
/// # Errors
/// On a database error.
pub async fn sync_instances() -> laravel::Result<Synced> {
    let run = Instant::now();
    let started: Option<String> = db::query!("SELECT now()::text").scalar().await?;
    let token = super::gitlab_access::TOKEN;
    let mut sites: std::collections::BTreeMap<String, Vec<Linked>> = std::collections::BTreeMap::new();
    for p in linked(token).await? {
        sites.entry(p.repository.site_url().to_ascii_lowercase()).or_default().push(p);
    }
    let mut total = Synced::default();
    for (base, mut projects) in sites {
        for p in &mut projects {
            p.agent = gitlab::user_id(&base, &p.token)
                .await
                .inspect_err(|e| tracing::info!(project_id = p.id, base, error = %e, "gitlab sync: whose token?"))
                .ok();
        }
        let (s, failed) = sync_site(&base, &projects, token, run, started.as_deref()).await?;
        if let Some(e) = failed {
            tracing::warn!(base, error = %e, "gitlab sync: an organization's GitLab didn't answer for every project");
        }
        total.people += s.people;
        total.changed += s.changed;
        total.unlinked += s.unlinked;
        total.merged += s.merged;
        total.branches_closed += s.branches_closed;
    }
    Ok(total)
}

/// One GitLab's run: `linked` are its projects, reached as `installation`. Returns what it did, and the first error
/// GitLab gave, if any.
///
/// # Errors
/// On a database error.
async fn sync_site(
    base: &str,
    linked: &[Linked],
    installation: &str,
    run: Instant,
    started: Option<&str>,
) -> laravel::Result<(Synced, Option<laravel::Error>)> {
    let site = gitlab::site_of(base);
    let step = Instant::now();
    let mut failed: Option<laravel::Error> = None;
    let mut answers: HashMap<i64, Option<HashMap<String, i64>>> = HashMap::new();
    for p in linked {
        if run.elapsed() >= MEMBERS_UNTIL {
            tracing::info!(base, "gitlab sync: out of time for members; nobody's access changes this run");
            break;
        }
        if p.agent.is_none() {
            failed.get_or_insert_with(|| laravel::Error::msg("GitLab didn't say whose a project's token is"));
            continue;
        }
        match gitlab::members(base, &p.token, &p.reference).await {
            Ok(members) => {
                answers.insert(p.id, members.map(|m| m.into_iter().collect()));
            }
            Err(e) => {
                tracing::warn!(project_id = p.id, error = %e, "gitlab sync: couldn't list a project's members");
                failed.get_or_insert(e);
            }
        }
    }
    took("members", step);

    let step = Instant::now();
    let people = people(&site).await?;
    let (mut changed, mut unlinked) = (0, 0);
    let mut lost: HashSet<i64> = HashSet::new();
    if answers.len() == linked.len() {
        for p in linked {
            let members = answers.get(&p.id).and_then(Option::as_ref);
            let bot_level = members.and_then(|m| p.agent.as_ref().and_then(|a| m.get(a))).copied().unwrap_or(0);
            let linker = p.linked_by.and_then(|u| people.iter().find(|(id, _)| *id == u)).map(|(_, g)| g);
            let linker_level = linker.and_then(|g| members.and_then(|m| m.get(g))).copied().unwrap_or(0);
            if bot_level < 30 || (p.linked_by.is_some() && linker_level < 40) {
                tracing::info!(
                    project_id = p.id,
                    bot_level,
                    linker_level,
                    "unlinked: the bot or its linker lost access"
                );
                let why = if bot_level < 30 { super::link_lost::Lost::Reach } else { super::link_lost::Lost::Linker };
                super::link_lost::unlink_lost(p.id, why).await?;
                lost.insert(p.id);
            }
        }
        unlinked = lost.len();
        for (user_id, gitlab_id) in &people {
            let list: Vec<(Repository, Permission)> = linked
                .iter()
                .filter(|p| !lost.contains(&p.id))
                .filter_map(|p| {
                    let level = answers.get(&p.id)?.as_ref()?.get(gitlab_id)?;
                    Some((p.repository.clone(), gitlab::permission_from_level(*level)?))
                })
                .collect();
            changed += crate::auth::memberships::apply(*user_id, ForgeKind::Gitlab, &site, &list).await?;
        }
    } else {
        tracing::info!(answered = answers.len(), linked = linked.len(), "gitlab sync: not every project answered");
    }
    took("apply", step);

    // Only projects the bot could see this run, and still linked
    let visible: HashMap<i64, &Linked> = linked
        .iter()
        .filter(|p| !lost.contains(&p.id) && answers.get(&p.id).is_some_and(Option::is_some))
        .map(|p| (p.id, p))
        .collect();
    let step = Instant::now();
    let mut merged = 0;
    for p in visible.values() {
        if run.elapsed() >= MERGES_UNTIL {
            tracing::info!("gitlab sync: out of time for merges; the next run carries on");
            break;
        }
        // The project follows its repository's visibility (sc-12351): public exactly when GitLab says it is.
        match gitlab::project_facts(base, &p.token, &p.reference).await {
            Ok(Some(facts)) => {
                // Made public or private on gitlab.com: whether it's open source is checked again at once (sc-12722),
                // as GitHub's `repository` webhook does. A self-managed GitLab's projects are never open source.
                if super::visibility::follow_repository(p.id, facts.public).await?
                    && installation == gitlab::BOT
                    && gitlab::site_of(base).is_empty()
                {
                    super::open_source_refresh::RefreshOpenSource { project_id: p.id }.dispatch().await?;
                }
                super::default_branch::follow(p.id, &facts.default_branch).await?;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(project_id = p.id, error = %e, "gitlab sync: couldn't read a project's visibility");
                failed.get_or_insert(e);
            }
        }
        match gitlab::merged_since(base, &p.token, &p.reference, &p.merged_after).await {
            Ok(list) => {
                for event in list.iter().flatten().filter_map(|mr| merged_event(p.id, mr)) {
                    event.dispatch().await?;
                    merged += 1;
                }
                let id = p.id;
                db::query!("UPDATE projects SET gitlab_merges_checked_at = {started}::timestamptz WHERE id = {id}")
                    .update()
                    .await?;
            }
            Err(e) => {
                tracing::warn!(project_id = p.id, error = %e, "gitlab sync: couldn't list merged merge requests");
                failed.get_or_insert(e);
            }
        }
    }
    took("merges", step);

    let step = Instant::now();
    let branches_closed = match close_deleted_branches(installation, &visible, run + BRANCHES_UNTIL).await {
        Ok(n) => n,
        Err(e) => {
            failed.get_or_insert(e);
            0
        }
    };
    took("branches", step);
    Ok((Synced { people: people.len(), changed, unlinked, merged, branches_closed }, failed))
}

/// The projects linked as `installation` (the bot, or each with its own token, unsealed here), on any GitLab. A token
/// that doesn't open leaves its project out.
async fn linked(installation: &str) -> laravel::Result<Vec<Linked>> {
    let rows = db::query!(
        "SELECT id, repository_url, repository_id, linked_by, forge_token_enc, \
           to_char(COALESCE(gitlab_merges_checked_at - interval '10 minutes', now() - interval '1 day') \
             AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS merged_after \
         FROM projects WHERE forge = 'gitlab' AND forge_installation = {installation} \
           AND repository_url IS NOT NULL AND deleted_at IS NULL ORDER BY id"
    )
    .select()
    .await?;
    let mut linked = Vec::new();
    for r in rows {
        let url: String = r.try_get("repository_url")?;
        let id: Option<String> = r.try_get("repository_id")?;
        let Some(repository) = Repository::parse_gitlab(&url) else { continue };
        let sealed: Option<String> = r.try_get("forge_token_enc")?;
        let token = sealed.and_then(|t| laravel::crypt::decrypt_string(&t).ok()).unwrap_or_default();
        if installation != gitlab::BOT && token.is_empty() {
            continue;
        }
        linked.push(Linked {
            id: r.try_get("id")?,
            token,
            agent: None,
            reference: id.clone().unwrap_or_else(|| repository.path.clone()),
            repository: repository.with_id(id),
            linked_by: r.try_get("linked_by")?,
            merged_after: r.try_get("merged_after")?,
        });
    }
    Ok(linked)
}

/// Everyone who signed in with this GitLab: their user ID and GitLab user ID.
async fn people(site: &str) -> laravel::Result<Vec<(i64, String)>> {
    let rows = db::query!(
        "SELECT DISTINCT user_id, forge_user_id FROM identities WHERE forge = 'gitlab' AND site = {site} ORDER BY user_id"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok((r.try_get("user_id")?, r.try_get("forge_user_id")?))).collect()
}

/// A merged merge request as the event its webhook delivery would have dispatched: its merge commit, else its squash
/// commit, else (a fast-forward) the commit it merged as, else its last commit. A fork's is `None`: its branch name
/// could be the project's own branch of the same name.
#[must_use]
pub fn merged_event(project_id: i64, mr: &Value) -> Option<PullRequestMerged> {
    let (source, target) = (mr["source_project_id"].as_i64(), mr["target_project_id"].as_i64());
    if source.is_none() || source != target {
        return None;
    }
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let head = text(&mr["source_branch"])?;
    let base = text(&mr["target_branch"])?;
    let head_sha = text(&mr["sha"]);
    let merge_commit = text(&mr["merge_commit_sha"])
        .or_else(|| text(&mr["squash_commit_sha"]))
        .or_else(|| text(&mr["merged_commit_sha"]))
        .or_else(|| head_sha.clone())?;
    Some(PullRequestMerged { project_id, head, base, merge_commit, head_sha })
}

/// Ask GitLab about the branches with CI builds waiting for review in `visible` projects (not asked in the last day),
/// longest unasked first, starting none after `until`, and close the deleted ones' builds. Returns how many.
///
/// # Errors
/// When GitLab can't answer, or on a database error.
async fn close_deleted_branches(
    installation: &str,
    visible: &HashMap<i64, &Linked>,
    until: Instant,
) -> laravel::Result<usize> {
    let mut closed = 0;
    for (project_id, branch) in branches_to_check("gitlab", Some(installation)).await? {
        let Some(p) = visible.get(&project_id) else { continue };
        if Instant::now() >= until {
            tracing::info!("gitlab sync: out of time for the deleted-branch check; the next run carries on");
            break;
        }
        let base = p.repository.site_url();
        if !gitlab::branch_exists(base, &p.token, &p.reference, &branch).await? {
            BranchClosed { project_id, branch: branch.clone(), why: "branch_deleted".into() }.dispatch().await?;
            closed += 1;
        }
        branch_checked(project_id, &branch).await?;
    }
    Ok(closed)
}

/// The branches of `forge`'s projects (those linked through `installation`, when given) with CI builds waiting for
/// review, not asked about in the last day, longest unasked first: at most 500. A fork's branch (`owner:branch`) isn't
/// the repository's, so it's never asked about.
///
/// # Errors
/// On a database error.
pub(crate) async fn branches_to_check(forge: &str, installation: Option<&str>) -> laravel::Result<Vec<(i64, String)>> {
    let rows = db::query!(
        "SELECT b.project_id, b.branch FROM builds b JOIN projects p ON p.id = b.project_id \
         LEFT JOIN branch_checks c ON c.project_id = b.project_id AND c.branch = b.branch \
         WHERE b.review_state = 'pending' AND b.mode = 'ci' AND b.branch <> '' AND position(':' in b.branch) = 0 \
           AND p.forge = {forge} AND coalesce(p.forge_installation = {installation}, true) AND p.deleted_at IS NULL \
           AND (c.checked_at IS NULL OR c.checked_at < now() - interval '1 day') \
         GROUP BY b.project_id, b.branch, c.checked_at \
         ORDER BY c.checked_at NULLS FIRST, b.project_id, b.branch LIMIT 500"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok((r.try_get("project_id")?, r.try_get("branch")?))).collect()
}

/// Records that `branch` was asked about now, so it waits a day before the next ask.
///
/// # Errors
/// On a database error.
pub(crate) async fn branch_checked(project_id: i64, branch: &str) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO branch_checks (project_id, branch, checked_at) VALUES ({project_id}, {branch}, now()) \
         ON CONFLICT (project_id, branch) DO UPDATE SET checked_at = now()"
    )
    .statement()
    .await
    .map(|_| ())
}

/// What's wrong with the bot's token, for the heartbeat: it expires within [`BOT_TOKEN_WARN_DAYS`], or GitLab says
/// it's revoked, expired or unknown. `None` when it's fine.
///
/// # Errors
/// On a database error.
pub async fn bot_token_problem(base: &str, token: &str) -> laravel::Result<Option<String>> {
    let expires = match gitlab::token_expires_at(base.trim_end_matches('/'), token).await {
        Ok(Some(expires)) => expires,
        Ok(None) => return Ok(None),
        // GitLab failing for a moment says nothing about the token: the next run asks again
        Err(e) if super::retries::transient(&e) => return Ok(None),
        Err(e) => return Ok(Some(format!("the GitLab bot's token: {e}"))),
    };
    let days: Option<i32> = db::query!("SELECT {expires}::date - current_date").scalar().await?;
    Ok(days.filter(|d| i64::from(*d) < BOT_TOKEN_WARN_DAYS).map(|d| {
        format!(
            "the GitLab bot's token expires on {expires} (in {d} days): make a new one (docs/deploy.md, \"Rotating the \
             GitLab bot's token\")"
        )
    }))
}

/// The hourly run.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncGitlab;

#[job]
impl SyncGitlab {
    async fn handle(self, gitlab: laravel::config::Section<Gitlab>) -> laravel::Result<()> {
        let heartbeat = crate::heartbeat::Heartbeat::GitlabSync;
        let Some(token) = gitlab.bot_token.as_deref().filter(|t| !t.is_empty()) else {
            let health =
                Err("GitLab's bot isn't configured (VISUALCI_GITLAB_BOT_TOKEN), so nobody's access is rechecked");
            crate::heartbeat::push(heartbeat, health.map_err(str::to_string)).await;
            return Ok(());
        };
        let result = super::calls::in_job("SyncGitlab", sync(&gitlab.url, token)).await;
        let expiring = bot_token_problem(&gitlab.url, token).await.unwrap_or_else(|e| Some(e.to_string()));
        if let Ok(s) = &result {
            let (people, changed, unlinked, merged, closed) =
                (s.people, s.changed, s.unlinked, s.merged, s.branches_closed);
            tracing::info!(people, changed, unlinked, merged, branches_closed = closed, "gitlab sync");
        }
        // GitLab failing for a moment (a 5xx, no answer) is left to the next run, and two in a row alert
        // (VISUALCI-PROD-SERVER-10: one 502 on GET /user paged). Anything else alerts at once, and so does a token
        // about to expire, even when the run went well: that's the month to replace it in
        let passing = result.as_ref().is_err_and(super::retries::transient) && expiring.is_none();
        let health = match (&result, expiring) {
            (Ok(_), None) => Ok(()),
            (Ok(_), Some(problem)) => Err(problem),
            (Err(e), None) => Err(e.to_string()),
            (Err(e), Some(problem)) => Err(format!("{e}; {problem}")),
        };
        crate::heartbeat::push_after(heartbeat, health, if passing { 2 } else { 1 }).await;
        match result {
            // A warning, not an error, so Sentry doesn't hear of it: Gatus does once it goes on
            Err(e) if passing => {
                tracing::warn!(error = %e, "gitlab sync: GitLab failed for a moment");
                Ok(())
            }
            result => result.map(|_| ()),
        }
    }
}

/// The hourly run for the GitLabs organizations added, and the warnings before a project's token expires. Its
/// heartbeat fails on VisualCI's own errors (the database, the email queue), never because an organization's GitLab
/// didn't answer.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncGitlabInstances;

#[job]
impl SyncGitlabInstances {
    async fn handle(self) -> laravel::Result<()> {
        let warned = super::gitlab_access::warn_expiring().await;
        let synced = super::calls::in_job("SyncGitlabInstances", sync_instances()).await;
        if let Ok(s) = &synced {
            tracing::info!(
                people = s.people,
                changed = s.changed,
                unlinked = s.unlinked,
                merged = s.merged,
                branches_closed = s.branches_closed,
                "gitlab instances sync"
            );
        }
        let health = match (&warned, &synced) {
            (Ok(_), Ok(_)) => Ok(()),
            (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::GitlabInstancesSync, health).await;
        warned.and(synced).map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(SyncGitlab).hourly().without_overlapping().blocking();
    schedule.job(SyncGitlabInstances).hourly_at(30).without_overlapping().blocking();
}
