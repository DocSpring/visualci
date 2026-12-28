//! A build's check on its forge (sc-8900, the forge side), ported from today's `workers::forge_check`: a GitHub check
//! run or a GitLab commit status per suite. It stays in progress while changes wait for review (a required check
//! blocks the merge) and completes when the build is approved, rejected or unchanged.
//!
//! `BuildChanged` queues [`ReportCheck`]. Dispatches for the same build within a few seconds are one post (the jobs
//! are debounced), so a build whose snapshots are reviewed one by one doesn't post once for each.

use laravel::queue::{Attempt, Queueable, job};

use super::report::{self, Check, RateLimited};
use crate::domain::boxed;
use crate::domain::build_settings::{self, BuildSettings};
use crate::domain::builds::stats;
use crate::domain::processing::TIMED_OUT;
use crate::models::{Build, Organization, Project};

/// The check's name for a suite: "VisualCI" for the default build name, "VisualCI: pdf" for `--name pdf`. A
/// repository with several suites gets one check each, which branch protection can require by name.
#[must_use]
pub fn check_name(build_name: &str) -> String {
    if build_name == "default" { "VisualCI".to_string() } else { format!("VisualCI: {build_name}") }
}

/// How to review a build whose check is waiting: over MCP for an agent, on the build's page for a person.
#[must_use]
pub fn review_hint(org: &str, project: &str, number: i32) -> String {
    format!(
        "**To review:** an agent with VisualCI's MCP server calls `get_build` (project `{org}/{project}`, build {number}), \
         opens each change with `get_snapshot`, and approves the changes that were meant with `review`; for a change \
         that wasn't, it fixes the code and pushes again. A person reviews on the build's page. This check turns green \
         once the changes are approved."
    )
}

/// The check's status, conclusion and title for a build. `superseded_by` is the number of the build whose review
/// covered this one's changes. A deleted project's check is completed as neutral, "Project deleted", whatever it was
/// (a strict project's failure too): nobody can review it any more, and a pull request that requires the check could
/// never merge otherwise. Only the checks `domain::project_deletion` posts again change.
#[must_use]
pub fn check_state(build: &Build, project: &Project, superseded_by: Option<i32>) -> (String, Option<String>, String) {
    let state = live_check_state(build, project, superseded_by);
    if project.deleted_at.is_some() {
        return ("completed".to_string(), Some("neutral".to_string()), "Project deleted".to_string());
    }
    state
}

fn live_check_state(build: &Build, project: &Project, superseded_by: Option<i32>) -> (String, Option<String>, String) {
    let stats = stats(build);
    // "1 change", "2 changes" (sc-11291: the check said "1 changes waiting for review")
    let changes = count(stats.changes(), "change", "changes");
    let done = |c: &str, t: String| ("completed".to_string(), Some(c.to_string()), t);
    match (build.state.as_str(), build.conclusion.as_deref(), build.review_state.as_str()) {
        // Nothing arrived for the project's receive timeout: GitHub's own `timed_out`, titled "Timed out: no uploads
        // for 60 minutes" (its error's first clause)
        ("failed", _, _) if build.error_code.as_deref() == Some(TIMED_OUT) => {
            let why = build.error.as_deref().and_then(|e| e.split(", so ").next()).unwrap_or("Timed out");
            done("timed_out", why.chars().take(120).collect())
        }
        // A build that failed as a whole (abandoned, out of credits, nothing sent) says why in its first sentence
        ("failed", _, _) | (_, Some("failed"), _) if stats.failed == 0 && build.error.is_some() => {
            let why = build.error.as_deref().and_then(|e| e.split(", so ").next()).unwrap_or("Build failed");
            done("failure", why.chars().take(120).collect())
        }
        ("failed", _, _) | (_, Some("failed"), _) => {
            let n = stats.failed.max(1);
            done("failure", format!("{} failed", count(n, "snapshot", "snapshots")))
        }
        // A fork pull request's build: someone with review rights approves it, even with nothing changed
        ("completed", _, "pending") if build.from_fork => {
            ("in_progress".to_string(), None, format!("From a fork: waiting for review ({changes})"))
        }
        ("completed", Some("unchanged"), _) => {
            done("success", format!("{} unchanged", count(stats.total, "snapshot", "snapshots")))
        }
        // The suite's first build, with nothing to compare against: what it sent is the baseline
        ("completed", _, "auto_approved") if build.base_build_id.is_none() && stats.changes() == stats.added => done(
            "success",
            format!("First build: {}, nothing to compare", count(stats.added, "new snapshot", "new snapshots")),
        ),
        ("completed", _, "approved" | "auto_approved") => done("success", format!("{changes} approved")),
        ("completed", _, "rejected") => done("failure", format!("{changes} rejected")),
        // A later build's review covered this one's changes
        ("completed", _, "superseded") => {
            done("neutral", superseded_by.map_or_else(|| "Superseded".to_string(), |n| format!("Superseded by #{n}")))
        }
        // Its pull request was closed without merging, or its branch deleted
        ("completed", _, "closed") => done("neutral", "Closed without review".to_string()),
        ("completed", _, _) if build.mode == "local" => done("neutral", format!("{changes} (local run)")),
        ("completed", _, _) if BuildSettings::shown(project, build).ci_mode() == "strict" => {
            done("failure", format!("{changes} to review"))
        }
        ("completed", _, _) => ("in_progress".to_string(), None, format!("{changes} waiting for review")),
        _ => ("in_progress".to_string(), None, "Processing".to_string()),
    }
}

/// "1 snapshot", "3 snapshots".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The whole check for a CI build: its state, the counts, who reviewed it, what changed, and how to review it. A build
/// that follows an earlier one (it was sent no snapshots in a rerun of only the failed jobs: `domain::reruns`) shows
/// that build's check, so the suite's newest check on the commit is that build's result, not "No snapshots were sent".
///
/// # Errors
/// On a database error.
pub async fn check_for(build: &Build, project: &Project, org: &Organization) -> laravel::Result<Check> {
    let earlier = match build.covered_by_build_id {
        Some(id) => Build::find(id).await?,
        None => None,
    };
    let empty = match earlier {
        Some(_) => None,
        None => completed_before_it(build).await?,
    };
    if let Some(done) = &empty {
        // sc-12195: a build that never received a snapshot (another branch's run at the same commit, superseded and
        // timed out) shows the completed build's check, never a failure over it
        let mut check = boxed(|| own_check(done, project, org)).await?;
        check.title = format!("{} (build #{})", check.title, done.number).chars().take(120).collect();
        check.summary = format!(
            "Build #{} received no snapshots, and build #{} already completed this suite for this commit, so this \
             check shows its result.\n\n{}",
            build.number, done.number, check.summary
        );
        check.name = check_name(&build.name);
        check.head_sha.clone_from(&build.commit_sha);
        return Ok(check);
    }
    let shown = earlier.as_ref().unwrap_or(build);
    let mut check = boxed(|| own_check(shown, project, org)).await?;
    if let Some(earlier) = &earlier {
        check.title = format!("{} (build #{})", check.title, earlier.number).chars().take(120).collect();
        let why = if earlier.commit_sha == build.commit_sha {
            format!(
                "No snapshots were sent in build #{} (a rerun of failed jobs?). Build #{} already covers this commit, \
                 so this check shows its result.",
                build.number, earlier.number
            )
        } else {
            // A rejected build has been reviewed: its own summary says how to clear the rejection
            let next = if earlier.review_state == "rejected" {
                "was rejected, so this check shows its result.".to_string()
            } else {
                format!(
                    "isn't approved, so this check shows its result. Review build #{} (or send this suite's snapshots \
                     again).",
                    earlier.number
                )
            };
            format!(
                "No snapshots were sent in build #{} on purpose (its inputs unchanged?), and build #{}, this branch's \
                 last build of the suite, {next}",
                build.number, earlier.number
            )
        };
        check.summary = format!("{why}\n\n{}", check.summary);
    }
    check.name = check_name(&build.name);
    check.head_sha.clone_from(&build.commit_sha);
    Ok(check)
}

/// The newest completed CI build of the same suite at the same commit, for a build still waiting for snapshots or failed
/// before it received any: its check stands for this one's.
async fn completed_before_it(build: &Build) -> laravel::Result<Option<Build>> {
    if !matches!(build.state.as_str(), "receiving" | "failed") {
        return Ok(None);
    }
    let (id, project_id, commit, name) = (build.id, build.project_id, build.commit_sha.clone(), build.name.clone());
    let received: i64 =
        laravel::db::query!("SELECT COUNT(*) FROM snapshots WHERE build_id = {id}").scalar().await?.unwrap_or(0);
    if received > 0 {
        return Ok(None);
    }
    let done: Option<i64> = laravel::db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND commit_sha = {commit} AND name = {name} \
           AND mode = 'ci' AND id <> {id} AND state = 'completed' AND covered_by_build_id IS NULL \
         ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    match done {
        Some(done) => Build::find(done).await,
        None => Ok(None),
    }
}

async fn own_check(build: &Build, project: &Project, org: &Organization) -> laravel::Result<Check> {
    let superseded_by = match build.superseded_by_build_id {
        Some(id) => Build::find(id).await?.map(|b| b.number),
        None => None,
    };
    let (status, conclusion, mut title) = check_state(build, project, superseded_by);
    let stats = stats(build);
    let url = crate::http::api::builds::BuildResponse::new(build, project, org).url;
    let mut summary = format!(
        "{} unchanged, {} changed, {} added, {} removed, {} ignored, {} failed.\n\n[Review build #{}]({url})",
        stats.unchanged, stats.changed, stats.added, stats.removed, stats.ignored, stats.failed, build.number
    );
    // A pull request's build waiting for its base branch's build of the suite (`processing::merges`), so it isn't
    // compared with an older base and shown the base branch's newer changes as its own
    if let Some(base) = crate::domain::processing::waiting_base(build).await? {
        title = format!("Waiting for {}'s build #{}", base.branch, base.number).chars().take(120).collect();
        summary = format!(
            "{}'s build #{} of this suite, at a commit this branch is based on, is still running. This build is compared \
             once it finishes (or after an hour at most), so {}'s newer changes aren't shown as this pull request's.\n\n{summary}",
            base.branch, base.number, base.branch
        );
    }
    // Rejected: how to clear it, since builds that skip the suite carry the rejection (sc-10003)
    if let Some(hint) = crate::domain::rejections::of_build(build).await? {
        if hint.flaky {
            title = format!("{} rejected as flaky: re-capture", count(stats.changes(), "change", "changes"));
        }
        summary.push_str(&format!("\n\n{}", hint.full()));
    } else if let Some(likely) = crate::domain::unstable::advice(build.id, false).await? {
        // Unstable changes whose captures suggest a likely cause: what to fix in the test (sc-12728)
        summary.push_str(&format!("\n\n{likely}"));
    } else if let Some(recapture) = crate::domain::unstable::recapture(build).await? {
        // Changes that differed between captures, or may: what to do, or how to find out (sc-12728)
        summary.push_str(&format!("\n\n{recapture}"));
    }
    // Who reviewed it: an agent for its person reads as the agent, never as the person's own review
    if let Some(r) = crate::domain::reviews::shown(build.id, 1).await?.into_iter().next() {
        let mut line = r.line();
        if let Some(c) = line.get_mut(..1) {
            c.make_ascii_uppercase();
        }
        summary.push_str(&format!("\n\n{line}."));
        if let Some(note) = &r.note {
            summary.push_str(&format!(" {note}"));
        }
    }
    // Changes approved by carrying an approval from an earlier build of the branch (after a rebase)
    if let Some(carried) = crate::domain::carried_approvals::summary(build.id).await? {
        summary.push_str(&format!("\n\n{carried}"));
    }
    // A merge queue build's changes whose pull requests approved another version, and why
    if build.review_state == "pending"
        && let Some(missed) = crate::domain::not_carried::summary(build).await?
    {
        summary.push_str(&format!("\n\n{missed}"));
    }
    // A pull request build's changes its base branch already has: a rebase drops them
    if let Some(on_main) = crate::domain::on_main::summary(build).await? {
        summary.push_str(&format!("\n\n{on_main}"));
    }
    // A merge queue build's changes settled as the sum of its pull requests' approved changes
    if let Some(composed) = crate::domain::composition::summary(build.id).await? {
        summary.push_str(&format!("\n\n{composed}"));
    }
    // Pictures of approved snapshots that settled with them
    if let Some(derived) = crate::domain::derived::summary(build.id).await? {
        summary.push_str(&format!("\n\n{derived}"));
    }
    // What changed, from the comparison
    if let Some(line) = crate::domain::summary::summary_line(build).await? {
        summary = format!("{line}\n\n{summary}");
    }
    // Why it failed as a whole, in full (the title has its first clause), and what to point out about its settings
    if build.state == "failed"
        && let Some(error) = &build.error
    {
        summary.push_str(&format!("\n\n**Error:** {error}"));
    }
    // A timed-out build's CI job, to see where it stopped (only a web address: the CLI sends what CI says)
    if build.error_code.as_deref() == Some(TIMED_OUT)
        && let Some(job) = build
            .environment_info
            .get("job_url")
            .and_then(|u| u.as_str())
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
    {
        summary.push_str(&format!("\n\n[The CI job that sent it]({job})"));
    }
    for warning in build_settings::warnings_of(project, build) {
        summary.push_str(&format!("\n\n**Warning:** {warning}"));
    }
    if project.deleted_at.is_some() {
        summary = format!("The project was deleted on VisualCI, so nobody can review this build.\n\n{summary}");
    }
    if status == "in_progress" && build.state == "completed" {
        summary = format!("{summary}\n\n{}", review_hint(&org.slug, &project.slug, build.number));
    }
    Ok(Check {
        name: check_name(&build.name),
        head_sha: build.commit_sha.clone(),
        status,
        conclusion,
        details_url: url,
        title,
        summary,
    })
}

/// How long one post of a build's check may hold the build: GitHub's slowest answer (30 s, `outbound`'s deadline) and
/// then some. A post that dies early releases it at once.
const HOLD_SECONDS: i64 = 120;

/// Post a CI build's check to its project's forge, and remember the check's ID for the next update.
#[derive(Queueable)]
pub struct ReportCheck {
    pub build_id: i64,
}

#[job(
    name = "forge.check",
    // A window, not a count of runs, as forge.pr_comment's: waiting for another post of the build or for the forge's
    // rate limit releases the job, and errors still end it after five
    retry_for = 2.hours(),
    max_errors = 5,
    backoff = [10.seconds(), 1.minutes(), 5.minutes()],
    debounce_for = 3.seconds(),
    max_wait = 30.seconds()
)]
impl ReportCheck {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        use laravel::time::ToSpan;
        let build_id = self.build_id;
        // One post at a time per build, from the build as it is once the lock is held: a slow post can't land after a
        // newer one and leave the forge showing an older state. The lock is a row in the cache store, taken and
        // released in statements of their own (as builds.process's), so the post to the forge runs outside any
        // transaction and holds no database connection or lock while it waits for GitHub.
        let posted = laravel::cache::lock(&format!("forge.check:{build_id}"), HOLD_SECONDS.seconds())?
            .block(10.seconds())
            .get(|| boxed(|| super::calls::in_job("forge.check", post(build_id))))
            .await;
        match posted {
            // Another post of this build is still going: try again once it's done
            Err(e) if e.is::<laravel::cache::LockTimeout>() => {
                attempt.release(10.seconds());
                Ok(())
            }
            Err(e) if e.downcast_ref::<RateLimited>().is_some() => {
                let wait = e.downcast_ref::<RateLimited>().map(|r| r.retry_in).unwrap_or_default();
                tracing::warn!(build_id, error = %e, "the forge's rate limit: posting the check later");
                attempt.release(wait);
                Ok(())
            }
            other => other,
        }
    }

    fn debounce_id(&self) -> i64 {
        self.build_id
    }
}

/// The check run IDs the project's other builds of the commit have saved: theirs, never this build's to take over.
async fn saved_on_commit(build: &Build) -> laravel::Result<Vec<String>> {
    let (project_id, commit, id) = (build.project_id, build.commit_sha.clone(), build.id);
    let rows = laravel::db::query!(
        "SELECT forge_check_id FROM builds WHERE project_id = {project_id} AND commit_sha = {commit} AND id <> {id} \
           AND forge_check_id IS NOT NULL"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get::<String>("forge_check_id")).collect()
}

/// Post the build's check as it is now: read it, post it (no transaction open), then record the check's ID. Run
/// under the build's lock ([`ReportCheck`]).
async fn post(build_id: i64) -> laravel::Result<()> {
    let Some(build) = Build::find(build_id).await? else { return Ok(()) };
    if build.mode != "ci" {
        return Ok(());
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let Some((target, repository)) = report::target(&project).await? else { return Ok(()) };
    let org = Organization::find_or_fail(project.organization_id).await?;
    let check = check_for(&build, &project, &org).await?;
    let taken = match build.forge_check_id {
        Some(_) => Vec::new(),
        None => saved_on_commit(&build).await?,
    };
    let id = report::report_check(&target, &repository, build.forge_check_id.as_deref(), &taken, &check).await?;
    if build.forge_check_id.as_deref() != Some(id.as_str()) {
        laravel::db::query!("UPDATE builds SET forge_check_id = {id} WHERE id = {build_id}").update().await?;
    }
    Ok(())
}
