//! Reruns of only the failed jobs (sc-9044). CircleCI's "rerun from failed" starts a new workflow, and GitHub Actions'
//! "re-run failed jobs" a new run attempt, in which only the failed jobs run again. A CI that keys its builds on the
//! workflow or the attempt creates a new build for every suite, and a suite whose jobs passed the first time sends it
//! nothing. Such a build mustn't fail with "No snapshots were sent": an earlier build of its suite already compared this
//! commit. It follows that build instead (`covered_by_build_id`): it concludes with its conclusion and review state, its
//! check shows that build's result, and a later review of that build reaches it.
//!
//! A build follows only when it's a CI build that was sent no snapshots (`--allow-empty` or not), and an earlier CI build
//! of the same project, suite (`name`), environment, commit and branch has been finalized and wasn't itself empty. While
//! that build is still processing, the empty one waits, processing, and concludes when it does.
//!
//! When no earlier build was finalized, the first workflow may have stopped before finalizing it: its suite's jobs sent
//! their snapshots, then another job failed, and the job that finalizes never ran. The rerun carries the suite's jobs
//! over without running them, so its build is empty, and the earlier build is still `receiving`, or already failed:
//! timed out, closed by its CI job, or closed when its GitHub Actions run failed. The empty build then finalizes that
//! build (reopening a failed one) and follows it, on being finalized itself ([`unfinished`], [`adopt`]): only one of
//! the same project, suite, environment, commit and branch that was sent snapshots and, while receiving, has had
//! nothing arrive for [`ADOPT_AFTER_MINUTES`], so a workflow still uploading is never cut short.
//!
//! A build that was sent exactly what such an earlier build was sent follows it too (case studies, 9b): a workflow run
//! for both `push` and `pull_request` sends the same snapshots of the same commit twice, and comparing them again would
//! only charge for the same result. Exactly: the same snapshots (name, platform, environment, kind, contents, settings
//! and errors), the same visualci.yml, the same base branch and the same subset and shards, one build with a pull
//! request and the other without, within the hour, with no settings change or other approval in between
//! ([`twin`]). Anything else, and it's compared as usual.
//!
//! A CI build that skipped work on purpose mustn't pass on a baseline that leaves out its branch's unreviewed changes
//! (sc-9763). A CI that skips a suite's jobs when their inputs match a run that passed finishes that suite's subset
//! build empty on purpose (`--allow-empty`, or an `empty_reason`), and such a build would carry the approved baseline
//! forward and pass. When no build of its commit covers it (above), it follows the branch's newest earlier build of
//! the suite and environment, whatever its commit, if that build's result isn't settled-good ([`behind`]): still
//! processing, waiting for review, rejected or failed; a superseded build stands for the review that superseded it
//! ([`superseder`]). It waits, is rejected or fails with it, and turns green when that build is approved. One whose
//! visualci.yml differs from that build's (a pull request that changed only the file) is compared instead, carrying
//! that build's versions under its own file (below), with its own visualci.yml item when it hides more (sc-10932). A
//! subset build that sent some groups and skipped others carries, for each skipped snapshot the branch's previous build
//! changed or added without an approval, that build's version instead of the baseline ([`unreviewed_carry`]): it's
//! compared with the baseline and waits for a review here, and a rejected one stays rejected. While that build is
//! still processing, the subset build waits for it ([`waits_for_previous`]), and past [`WAIT_FOR_PREVIOUS_MINUTES`] it
//! carries what's known and waits for a review rather than passing.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::update;

use super::build_settings::comparing_config;
use super::builds::EMPTY_BUILD;
use super::groups::Carry;
use super::processing;
use super::snapshots::is_config_item;
use crate::models::{Build, Snapshot};

/// The warning on a build that was sent no snapshots and follows an earlier one.
#[must_use]
pub fn covered_warning(number: i32) -> String {
    format!(
        "No snapshots were sent in this run; build #{number} already covers this commit (a rerun of failed jobs?), so \
         this build shows its result."
    )
}

/// The warning on a build that was finished empty on purpose and follows the branch's earlier build of its suite,
/// whose changes aren't approved.
#[must_use]
pub fn behind_warning(number: i32) -> String {
    format!(
        "No snapshots were sent in this run on purpose (its inputs unchanged?), but build #{number} (this branch's \
         last build of the suite, or the build whose review superseded it) isn't approved (waiting for review, \
         rejected or failed), so this build shows its result rather than passing on the old baseline. Review build \
         #{number}, or send this suite's snapshots again."
    )
}

/// The warning on a subset build that carries the branch's previous build's unapproved changes for the snapshots it
/// didn't send.
#[must_use]
pub fn unreviewed_carry_warning(count: usize, number: i32) -> String {
    let (snapshots, were) = if count == 1 { ("snapshot", "was") } else { ("snapshots", "were") };
    format!(
        "{count} {snapshots} this run didn't send {were} changed, added or removed in build #{number}, this branch's \
         last build of the suite, and not approved, so this build carries that change and compares it with the \
         baseline: review it here (a rejected change stays rejected)."
    )
}

/// How long nothing must have arrived for an unfinished earlier build before an empty rerun finalizes it.
pub const ADOPT_AFTER_MINUTES: i32 = 5;

/// How [`adopted_warning`] starts: processing keeps it.
pub const ADOPTED_PREFIX: &str = "Finalized by build #";

/// The warning on an unfinished build that an empty rerun finalized.
#[must_use]
pub fn adopted_warning(number: i32) -> String {
    format!(
        "{ADOPTED_PREFIX}{number}: this run's jobs sent their snapshots but the job that finalizes never ran (a \
         failed job before it?), and build #{number}, a rerun of the failed jobs, sent this suite nothing."
    )
}

/// The warning on a build that was sent the same snapshots as an earlier one and follows it.
#[must_use]
pub fn twin_warning(number: i32) -> String {
    format!(
        "This run sent the same snapshots of this commit as build #{number} (a workflow that runs on both push and \
         pull_request?), so this build shows its result instead of comparing them again."
    )
}

/// Whether the build said nothing about what it holds: it was sent no snapshots ([`sent`]) and matched no groups. A
/// build whose manifest, or some of its groups, matched its baseline sent no files for them because they're the
/// baseline's (`groups::carry`): it holds them, and [`follow`] compares it as usual rather than following an earlier
/// build of its commit (vivliostyle build #3, 6 Dec 2026: a second run of a commit, its 628 snapshots byte for byte the
/// same, showed none). An unfinished build of its commit is still adopted ([`adopt`]): a rerun of failed jobs in a
/// build several jobs share sends only the failed jobs' groups.
async fn said_nothing(build: &Build) -> laravel::Result<bool> {
    Ok(sent(build.id).await? == 0 && matches!(super::groups::carry(build).await?, Carry::Nothing))
}

/// How many snapshots the build was sent itself (not carried forward, not counted as removed, not the visualci.yml
/// item).
async fn sent(build_id: i64) -> laravel::Result<i64> {
    let id = build_id;
    Ok(db::query!(
        "SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND state <> 'removed' \
           AND platform <> 'visualci'"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// The earlier build this empty CI build would follow: the newest earlier CI build of the same project, suite,
/// environment, commit, branch and visualci.yml (sc-11034) that was finalized (processing or completed), wasn't empty
/// itself, and follows no build itself. The same commit on another branch, or with other settings, isn't this build's.
///
/// # Errors
/// On a database error.
pub async fn covering(build: &Build) -> laravel::Result<Option<Build>> {
    if build.mode != "ci" {
        return Ok(None);
    }
    let (id, project_id, name, environment, sha, branch) = (
        build.id,
        build.project_id,
        build.name.as_str(),
        build.environment.as_str(),
        build.commit_sha.as_str(),
        build.branch.as_str(),
    );
    let found: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND commit_sha = {sha} AND branch = {branch} AND mode = 'ci' AND id < {id} \
           AND covered_by_build_id IS NULL AND state IN ('processing', 'completed') \
           AND error IS DISTINCT FROM {EMPTY_BUILD} \
           AND config IS NOT DISTINCT FROM (SELECT config FROM builds WHERE id = {id}) \
         ORDER BY id DESC LIMIT 1"
    )
    .select_as()
    .await?;
    Ok(found.into_iter().next())
}

/// The unfinished build an empty CI build would finalize and follow, when no finalized build covers it: the newest
/// earlier CI build of the same project, suite, environment, commit, branch and visualci.yml that follows no build, was
/// sent a snapshot, and either is still receiving, with nothing arriving for [`ADOPT_AFTER_MINUTES`] (no snapshot or
/// bundle upload, and no bundle still being sent or unpacked), or failed only because it was never finalized: timed out
/// ([`processing::TIMED_OUT`]), closed by its CI job ([`processing::ABORTED`]) or closed when its GitHub Actions run
/// failed ([`processing::run_ended_error`]).
///
/// # Errors
/// On a database error.
pub async fn unfinished(build: &Build) -> laravel::Result<Option<Build>> {
    if build.mode != "ci" {
        return Ok(None);
    }
    let (id, project_id, name, environment, sha, branch) = (
        build.id,
        build.project_id,
        build.name.as_str(),
        build.environment.as_str(),
        build.commit_sha.as_str(),
        build.branch.as_str(),
    );
    let (minutes, timed_out, aborted, run_ended) =
        (ADOPT_AFTER_MINUTES, processing::TIMED_OUT, processing::ABORTED, run_ended_pattern());
    let found: Vec<Build> = db::query!(
        "SELECT b.* FROM builds b WHERE b.project_id = {project_id} AND b.name = {name} \
           AND b.environment = {environment} AND b.commit_sha = {sha} AND b.branch = {branch} AND b.mode = 'ci' \
           AND b.id < {id} AND b.covered_by_build_id IS NULL \
           AND b.config IS NOT DISTINCT FROM (SELECT config FROM builds WHERE id = {id}) \
           AND EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id AND NOT s.carried_forward \
             AND s.state <> 'removed' AND s.platform <> 'visualci') \
           AND ((b.state = 'receiving' \
               AND NOT EXISTS (SELECT 1 FROM bundle_uploads u WHERE u.build_id = b.id \
                 AND u.state IN ('pending', 'uploaded', 'unpacking')) \
               AND GREATEST(b.updated_at, \
                 COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
                 COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
                 < now() - make_interval(mins => {minutes})) \
             OR (b.state = 'failed' AND b.finalized_at IS NULL \
               AND (b.error_code IN ({timed_out}, {aborted}) OR b.error LIKE {run_ended}))) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .select_as()
    .await?;
    Ok(found.into_iter().next())
}

/// A `LIKE` pattern for every [`processing::run_ended_error`].
fn run_ended_pattern() -> String {
    let error = processing::run_ended_error("failed", "%");
    let start = error.split(" failed, ").next().unwrap_or_default();
    format!("{start} %")
}

/// The branch's newest earlier CI build of the build's project, suite and environment that was finalized (processing,
/// completed or failed), whatever its commit; the build it follows, when it follows one.
async fn previous_on_branch(build: &Build, states: &[&str]) -> laravel::Result<Option<Build>> {
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let states: Vec<String> = states.iter().map(ToString::to_string).collect();
    let found: Option<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND branch = {branch} AND mode = 'ci' AND id < {id} AND state IN ({...states}) \
         ORDER BY id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    match found {
        Some(Build { covered_by_build_id: Some(root), .. }) => Build::find(root).await,
        other => Ok(other),
    }
}

/// The branch's previous build of the build's suite: its newest earlier CI build of the same project, suite,
/// environment and branch, whatever its commit, that was finalized (processing, completed or failed) or, still
/// receiving or failed before it was finalized, was sent snapshots (one sent nothing has nothing to review); the build
/// it follows, when it follows one.
async fn branch_previous(build: &Build) -> laravel::Result<Option<Build>> {
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let found: Option<Build> = db::query!(
        "SELECT b.* FROM builds b WHERE b.project_id = {project_id} AND b.name = {name} \
           AND b.environment = {environment} AND b.branch = {branch} AND b.mode = 'ci' AND b.id < {id} \
           AND (b.state IN ('processing', 'completed') OR (b.state = 'failed' AND b.finalized_at IS NOT NULL) \
             OR (b.state IN ('receiving', 'failed') \
               AND EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id AND NOT s.carried_forward \
                 AND s.state <> 'removed' AND s.platform <> 'visualci'))) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    match found {
        Some(Build { covered_by_build_id: Some(root), .. }) => Build::find(root).await,
        other => Ok(other),
    }
}

/// The earlier build a CI build finished empty on purpose follows, when no build of its commit covers it: a subset
/// build with `allow_empty` (or an `empty_reason`) that was sent no snapshots and matched no groups (a matched group's
/// contents are its baseline's, so carrying the baseline is right). It follows the branch's newest earlier finalized
/// build of the suite and environment ([`branch_previous`], whatever its commit, the default branch's included),
/// unless that build's result is settled-good: completed and unchanged, approved or auto-approved, or closed (its pull
/// request was closed). A superseded build stands for the build whose review superseded it ([`superseder`]): only a
/// superseding approval is settled-good; a rejection, or a superseding build still waiting, is followed. Anything else
/// (still processing, waiting for review, rejected or failed, or left unfinished with snapshots in it: it waits while
/// [`adopt_on_branch`] finalizes it) and carrying the approved baseline forward would pass a change nobody approved.
///
/// # Errors
/// On a database error.
pub async fn behind(build: &Build) -> laravel::Result<Option<Build>> {
    if build.mode != "ci" || !build.subset || !build.allow_empty || build.covered_by_build_id.is_some() {
        return Ok(None);
    }
    if !matches!(super::groups::carry(build).await?, Carry::Nothing) || sent(build.id).await? > 0 {
        return Ok(None);
    }
    let Some(earlier) = Box::pin(branch_previous(build)).await? else { return Ok(None) };
    let earlier = Box::pin(superseder(earlier)).await?;
    let unsettled = match earlier.state.as_str() {
        "completed" => {
            earlier.conclusion.as_deref() == Some("failed")
                || matches!(earlier.review_state.as_str(), "pending" | "rejected")
        }
        _ => true,
    };
    if !unsettled {
        return Ok(None);
    }
    // At a merge commit (#279) the merged pull requests' builds say what changed: processing takes their snapshots
    // (waiting for a head build still running), and `unreviewed_carry` brings in this branch's own unapproved ones.
    // Only a failed earlier build still shows here: nothing else would.
    let failed = earlier.state == "failed" || earlier.conclusion.as_deref() == Some("failed");
    // Its visualci.yml changed (a pull request that changed only the file, so CI skipped the suite's jobs): that
    // build's result is the old file's. It's compared instead, carrying that build's unreviewed versions
    // ([`unreviewed_carry`]) under its own settings, with its own visualci.yml item when they hide more (sc-10932).
    if !failed && comparing_config(build) != comparing_config(&earlier) {
        return Ok(None);
    }
    let (project_id, branch, commit) = (build.project_id, build.branch.as_str(), build.commit_sha.as_str());
    let merged: Option<i32> = db::query!(
        "SELECT 1 FROM merges WHERE project_id = {project_id} AND base_branch = {branch} AND merge_commit = {commit} \
         LIMIT 1"
    )
    .scalar()
    .await?;
    Ok((failed || merged.is_none()).then_some(earlier))
}

/// The build whose review stands for this one: a superseded build's superseding build (or the build that one follows),
/// as far as the chain goes; any other build itself.
async fn superseder(mut build: Build) -> laravel::Result<Build> {
    // A chain is short: each link is a later build's review. The bound only guards against a cycle in bad data.
    for _ in 0..16 {
        if build.review_state != "superseded" {
            break;
        }
        let Some(by) = build.superseded_by_build_id else { break };
        let Some(next) = Build::find(by).await? else { break };
        build = match next.covered_by_build_id {
            Some(root) => match Build::find(root).await? {
                Some(root) => root,
                None => next,
            },
            None => next,
        };
    }
    Ok(build)
}

/// How long a CI subset build waits for the branch's previous build of its suite to finish processing, so it knows
/// which of that build's changes are unreviewed ([`waits_for_previous`]). After that, it carries what's known and waits
/// for a review ([`UnreviewedCarry::unfinished`]).
pub const WAIT_FOR_PREVIOUS_MINUTES: i32 = 30;

/// The warning on a subset build that stopped waiting for the branch's previous build of its suite.
#[must_use]
pub fn unfinished_previous_warning(number: i32) -> String {
    format!(
        "Build #{number}, this branch's last build of the suite, was still being compared (or was never finalized) \
         after {WAIT_FOR_PREVIOUS_MINUTES} minutes, so VisualCI couldn't tell whether the snapshots this run didn't \
         send have unreviewed changes there: this build waits for a review instead of passing on the old baseline."
    )
}

/// Whether a CI subset build should wait, processing, for the branch's previous build of its suite (or the build that
/// one follows), which hasn't concluded ([`unfinished_previous`]): its rows say which skipped snapshots carry an
/// unreviewed change. Only for
/// [`WAIT_FOR_PREVIOUS_MINUTES`] after the build was finalized. The previous build's conclusion wakes it
/// ([`wake_waiting`]); the sweep restarts it too.
///
/// # Errors
/// On a database error.
pub async fn waits_for_previous(build: &Build) -> laravel::Result<bool> {
    let Some(previous) = unfinished_previous(build).await? else { return Ok(false) };
    let (id, minutes) = (build.id, WAIT_FOR_PREVIOUS_MINUTES);
    let recent: Option<bool> = db::query!(
        "SELECT COALESCE(finalized_at, created_at) > now() - make_interval(mins => {minutes}) FROM builds \
         WHERE id = {id}"
    )
    .scalar()
    .await?;
    if recent == Some(true) {
        tracing::info!(build_id = id, previous = previous.id, "waiting for the branch's previous build of the suite");
    }
    Ok(recent == Some(true))
}

/// The branch's previous build of a CI subset build's suite ([`branch_previous`]), when it hasn't concluded: still
/// processing, still receiving, or failed before it was finalized with snapshots in it (until [`adopt_on_branch`]
/// finalizes it).
async fn unfinished_previous(build: &Build) -> laravel::Result<Option<Build>> {
    if build.mode != "ci" || !build.subset {
        return Ok(None);
    }
    let Some(previous) = branch_previous(build).await? else { return Ok(None) };
    let unfinished = match previous.state.as_str() {
        "processing" | "receiving" => true,
        "failed" => previous.finalized_at.is_none(),
        _ => false,
    };
    Ok(unfinished.then_some(previous))
}

/// A build concluded: the later CI subset builds of its suite, environment and branch that are still processing
/// (waiting for it, [`waits_for_previous`]) are processed again.
///
/// # Errors
/// On a database or queue error.
pub async fn wake_waiting(build_id: i64) -> laravel::Result<usize> {
    let Some(build) = Build::find(build_id).await? else { return Ok(0) };
    if build.mode != "ci" || build.state != "completed" {
        return Ok(0);
    }
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let waiting: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND branch = {branch} AND mode = 'ci' AND subset AND state = 'processing' AND id > {id} ORDER BY id"
    )
    .select_as()
    .await?;
    let mut woken = 0;
    for waiting in waiting {
        // The build that finalized this one ([`start`]) processes itself next: running it from within this build's
        // conclusion (a synchronous queue) would nest one run in the other. A build a run holds now is queued anyway:
        // that run leaves a note to run it again (`processing::exclusive`), so the wake isn't lost.
        if laravel::cache::get::<bool>(&adopting_key(waiting)).await?.is_some() {
            continue;
        }
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id: waiting }.dispatch().into_future()).await?;
        woken += 1;
    }
    Ok(woken)
}

/// What a CI subset build carries instead of the baseline for the snapshots it didn't send (sc-9763).
pub struct UnreviewedCarry {
    /// The branch's previous build those versions are from.
    pub number: i32,
    /// By (name, platform): the previous build's row, to carry and compare with the baseline (a `removed` one is
    /// removed here too).
    pub rows: HashMap<(String, String), Snapshot>,
    /// The branch's newer previous build, still processing after [`WAIT_FOR_PREVIOUS_MINUTES`]: what it changed isn't
    /// known, so the build waits for a review ([`unfinished_previous_warning`]), never approved on its own.
    pub unfinished: Option<i32>,
    /// Its visualci.yml differs from the previous build's: `rows` are every snapshot of that build, unchanged ones too.
    pub config_changed: bool,
}

impl UnreviewedCarry {
    /// The build's warning: with a changed visualci.yml, one short line (sc-10932).
    #[must_use]
    pub fn warning(&self) -> String {
        if self.config_changed {
            return format!("Tests skipped: build #{}'s snapshots compared under this visualci.yml.", self.number);
        }
        unreviewed_carry_warning(self.rows.len(), self.number)
    }
}

/// For a CI subset build, the snapshots it didn't send (nor carries as a matched group, whose contents are its
/// baseline's) that the branch's previous build of the suite and environment (its newest earlier completed build, or
/// the build that one follows) changed, added or removed without an approval, rejected ones included: that build's
/// rows, to carry (or remove) instead of carrying the baseline. A previous build superseded by an approval has none.
/// With a visualci.yml that differs from that build's (sc-10932), every snapshot of it not approved is carried,
/// unchanged ones too, even from an auto-approved build: a stricter file brings back what the old one tolerated.
/// When the newest previous build hasn't concluded (the build stopped waiting for it, [`waits_for_previous`]), the rows
/// are the newest completed one's, and `unfinished` names it. `None` when there are none and nothing is unfinished.
///
/// # Errors
/// On a database error.
pub async fn unreviewed_carry(
    build: &Build,
    seen: &HashSet<(String, String)>,
    carry: &Carry,
) -> laravel::Result<Option<UnreviewedCarry>> {
    if build.mode != "ci" || !build.subset {
        return Ok(None);
    }
    let unfinished = unfinished_previous(build).await?.map(|p| p.number);
    let none = |number, config_changed| {
        Ok(unfinished.map(|_| UnreviewedCarry { number, rows: HashMap::new(), unfinished, config_changed }))
    };
    let Some(previous) = previous_on_branch(build, &["completed"]).await? else { return none(0, false) };
    let config_changed = comparing_config(build) != comparing_config(&previous);
    // Approved as it was (the default branch's first build, or nothing to review): its snapshots carry no review of
    // their own, and none of them is unreviewed.
    if previous.review_state == "auto_approved" && !config_changed {
        return none(previous.number, false);
    }
    // Superseded by an approval: a later review covered its changes, and the baseline stands.
    let settled = superseder(previous.clone()).await?;
    if settled.id != previous.id && matches!(settled.review_state.as_str(), "approved" | "auto_approved") {
        return none(previous.number, config_changed);
    }
    let rows: HashMap<(String, String), Snapshot> = super::snapshots::of_build(previous.id)
        .await?
        .into_iter()
        .filter(|s| matches!(s.state.as_str(), "changed" | "added" | "removed" | "unchanged") && !is_config_item(s))
        .filter(|s| config_changed || s.state != "unchanged")
        .filter(|s| s.review.as_deref() != Some("approved"))
        .filter(|s| !carry.covers(&s.name))
        .map(|s| ((s.name.clone(), s.platform.clone()), s))
        .filter(|(key, _)| !seen.contains(key))
        .collect();
    let carried = !rows.is_empty() || unfinished.is_some();
    Ok(carried.then_some(UnreviewedCarry { number: previous.number, rows, unfinished, config_changed }))
}

/// The carried rows whose previous version was rejected stay rejected while they're still a change.
///
/// # Errors
/// On a database error.
pub async fn keep_rejections(build_id: i64, carried: &UnreviewedCarry) -> laravel::Result<()> {
    for (name, platform) in carried.rows.iter().filter(|(_, s)| s.review.as_deref() == Some("rejected")).map(|(k, _)| k)
    {
        db::query!(
            "UPDATE snapshots SET review = 'rejected', updated_at = now() WHERE build_id = {build_id} \
               AND name = {name} AND platform = {platform} AND (carried_forward OR state = 'removed') \
               AND state IN ('changed', 'added', 'removed')"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// When an empty CI build is finalized and no finalized build covers its commit, but an [`unfinished`] one does: it
/// follows that build, which is finalized with [`adopted_warning`]. Otherwise the branch's unfinished build, if any
/// ([`adopt_on_branch`]). Called on finalizing, before the build is processed: returns the build it finalized, for the
/// caller to [`start`] before it processes this one, so [`follow`] finds it following and the two are processed one
/// after the other.
///
/// # Errors
/// On a database or queue error.
pub async fn adopt(build: &Build) -> laravel::Result<Option<i64>> {
    if build.mode != "ci" || build.state != "processing" || build.covered_by_build_id.is_some() {
        return Ok(None);
    }
    // A build whose whole manifest matched holds every snapshot: it's no rerun of failed jobs, whatever it sent.
    if sent(build.id).await? > 0 || build.manifest_same_as_build_id.is_some() || covering(build).await?.is_some() {
        // Not a rerun of this commit: the branch's unfinished build, if any (sc-9763).
        return Box::pin(adopt_on_branch(build)).await;
    }
    let Some(earlier) = unfinished(build).await? else { return Box::pin(adopt_on_branch(build)).await };
    if !Box::pin(claim(&earlier, &adopted_warning(build.number))).await? {
        // Finalized, expired or adopted meanwhile: processing decides what the empty build does.
        return Ok(None);
    }
    let mut me = build.clone();
    let warnings = with_warning(&me, &earlier, true);
    update!(me { covered_by_build_id: Some(earlier.id), warnings }).await?;
    tracing::info!(
        build_id = earlier.id,
        by = build.id,
        from = earlier.state.as_str(),
        "an empty rerun finalized the unfinished build of its commit"
    );
    Ok(Some(earlier.id))
}

/// Finalize an unfinished build for a later one, with `warning`: one still receiving is finalized, one that failed
/// unfinished is reopened (its error, conclusion and review state are processing's to set again). Only while it's as
/// `earlier` says, follows no build and was never finalized. Returns whether it was.
async fn claim(earlier: &Build, warning: &str) -> laravel::Result<bool> {
    let (id, state) = (earlier.id, earlier.state.as_str());
    let finalized = db::query!(
        "UPDATE builds SET state = 'processing', finalized_at = now(), updated_at = now(), \
           error = NULL, error_code = NULL, conclusion = NULL, review_state = 'none', completed_at = NULL, \
           shards_finalized = COALESCE((SELECT jsonb_agg(n) FROM generate_series(0, shard_total - 1) AS n), '[]'), \
           warnings = warnings || jsonb_build_array({warning}::TEXT) \
         WHERE id = {id} AND state = {state} AND covered_by_build_id IS NULL AND finalized_at IS NULL RETURNING id"
    )
    .select()
    .await?;
    Ok(!finalized.is_empty())
}

/// Process a build [`adopt`] or [`adopt_on_branch`] finalized for build `by`, unless its organization is out of
/// credits. Its conclusion doesn't run `by` from within (a synchronous queue: [`wake_waiting`] skips it meanwhile):
/// the caller processes `by` next.
///
/// # Errors
/// On a database, cache or queue error.
pub async fn start(by: i64, id: i64) -> laravel::Result<()> {
    if Box::pin(ready(by, id)).await? {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
    }
    started(by).await
}

/// [`start`] in two halves, for a caller that queues the build itself (a request handler, so a synchronous queue
/// processes it no deeper than the build it finalized): whether to queue `id` now (out of credits, it's stopped
/// instead), and `by` is marked as finalizing it. Call [`started`] after queueing.
///
/// # Errors
/// On a database, cache or queue error.
pub async fn ready(by: i64, id: i64) -> laravel::Result<bool> {
    use laravel::time::ToSpan;
    laravel::cache::put(&adopting_key(by), true, 10.minutes()).await?;
    // Possibly within a request (finalizing through the API or MCP): never wait on Stripe for an automatic reload
    // (sc-9146).
    let earlier = processing::stop_if_out_of_credits_without_reloading(Build::find_or_fail(id).await?).await?;
    if earlier.state == "processing" {
        return Ok(true);
    }
    Box::pin(crate::events::BuildChanged { build_id: id }.dispatch().into_future()).await?;
    Ok(false)
}

/// The end of [`start`]: `by` is no longer finalizing another build.
///
/// # Errors
/// On a cache error.
pub async fn started(by: i64) -> laravel::Result<()> {
    laravel::cache::forget(&adopting_key(by)).await?;
    Ok(())
}

/// The warning on an unfinished branch build that a later skipped build of the branch finalized ([`adopt_on_branch`]).
#[must_use]
pub fn adopted_on_branch_warning(number: i32) -> String {
    format!(
        "{ADOPTED_PREFIX}{number}: this run's jobs sent their snapshots but the job that finalizes never ran (a \
         failed job before it?), and build #{number}, a later run on this branch that skipped this suite, stands on \
         its review."
    )
}

/// Whether a build was left unfinished with snapshots in it, so a later build may finalize it: it follows no build,
/// was sent at least one snapshot, and either is still receiving with nothing arriving for [`ADOPT_AFTER_MINUTES`] (no
/// snapshot or bundle upload, and no bundle still being sent or unpacked), or failed only because it was never
/// finalized ([`processing::TIMED_OUT`], [`processing::ABORTED`], [`processing::run_ended_error`]). [`unfinished`]'s
/// test, for one build.
async fn adoptable(build_id: i64) -> laravel::Result<bool> {
    let (id, minutes, timed_out, aborted, run_ended) =
        (build_id, ADOPT_AFTER_MINUTES, processing::TIMED_OUT, processing::ABORTED, run_ended_pattern());
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM builds b WHERE b.id = {id} AND b.mode = 'ci' AND b.covered_by_build_id IS NULL \
           AND EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id AND NOT s.carried_forward \
             AND s.state <> 'removed' AND s.platform <> 'visualci') \
           AND ((b.state = 'receiving' \
               AND NOT EXISTS (SELECT 1 FROM bundle_uploads u WHERE u.build_id = b.id \
                 AND u.state IN ('pending', 'uploaded', 'unpacking')) \
               AND GREATEST(b.updated_at, \
                 COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
                 COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
                 < now() - make_interval(mins => {minutes})) \
             OR (b.state = 'failed' AND b.finalized_at IS NULL \
               AND (b.error_code IN ({timed_out}, {aborted}) OR b.error LIKE {run_ended}))))"
    )
    .scalar()
    .await?;
    Ok(found == Some(true))
}

/// Before a CI subset build is processed: when the branch's previous build of its suite ([`branch_previous`]) was
/// left unfinished with snapshots in it ([`adoptable`]: quiet while receiving, or failed because it was never
/// finalized), finalize it and process it, so this build can stand on its result ([`behind`], [`waits_for_previous`])
/// rather than pass on a baseline that leaves its snapshots out. Its snapshots are an earlier commit's, but this build
/// skipped those jobs because their inputs hadn't changed since. A build of its own commit keeps priority: one that
/// already follows another build, or an empty one an earlier build of its commit covers, is left alone. Called on
/// finalizing ([`adopt`]), and before each processing run outside the build's lock (`processing::run`), for a build
/// that waited while that build was still receiving. Returns the build it finalized, for the caller to [`start`].
///
/// # Errors
/// On a database or queue error.
pub async fn adopt_on_branch(build: &Build) -> laravel::Result<Option<i64>> {
    if build.mode != "ci" || !build.subset || build.state != "processing" {
        return Ok(None);
    }
    let Some(previous) = Box::pin(branch_previous(build)).await? else { return Ok(None) };
    if build.covered_by_build_id.is_some_and(|id| id != previous.id) {
        return Ok(None);
    }
    if build.covered_by_build_id.is_none() && sent(build.id).await? == 0 && covering(build).await?.is_some() {
        return Ok(None);
    }
    if !matches!(previous.state.as_str(), "receiving" | "failed") || !adoptable(previous.id).await? {
        return Ok(None);
    }
    if !Box::pin(claim(&previous, &adopted_on_branch_warning(build.number))).await? {
        return Ok(None);
    }
    tracing::info!(
        build_id = previous.id,
        by = build.id,
        from = previous.state.as_str(),
        "a skipped build finalized the unfinished build of its branch"
    );
    Ok(Some(previous.id))
}

/// Set while a build is finalizing the branch's unfinished build ([`adopt_on_branch`]).
fn adopting_key(build_id: i64) -> String {
    format!("builds.adopting-on-branch:{build_id}")
}

/// The earlier build this CI build is the other half of, when a workflow runs on both `push` and `pull_request`: the
/// newest earlier CI build of the same project, suite, environment, commit, branch, visualci.yml, base branch, subset
/// and shards that was finalized, wasn't empty and follows no build itself, whose sent snapshots are this build's,
/// field for field. One of the two has a pull request and the other doesn't, so a re-run of the same workflow is
/// compared afresh. And nothing that decides a comparison has moved since: it was made within the hour, the project's
/// settings haven't changed since, and no other build of the suite has been approved since.
///
/// # Errors
/// On a database error.
pub async fn twin(build: &Build) -> laravel::Result<Option<Build>> {
    if build.mode != "ci" {
        return Ok(None);
    }
    let id = build.id;
    let found: Vec<Build> = db::query!(
        "SELECT b.* FROM builds me JOIN projects p ON p.id = me.project_id JOIN builds b \
           ON b.project_id = me.project_id AND b.name = me.name AND b.environment = me.environment \
          AND b.commit_sha = me.commit_sha AND b.branch = me.branch AND b.mode = 'ci' AND b.id < me.id \
         WHERE me.id = {id} AND b.covered_by_build_id IS NULL AND b.state IN ('processing', 'completed') \
           AND b.error IS DISTINCT FROM {EMPTY_BUILD} AND b.config IS NOT DISTINCT FROM me.config \
           AND COALESCE(b.base_branch, p.default_branch) = COALESCE(me.base_branch, p.default_branch) \
           AND b.subset = me.subset AND b.shard_total = me.shard_total \
           AND (b.pr_number IS NULL) <> (me.pr_number IS NULL) AND b.created_at > me.created_at - interval '1 hour' \
           AND p.updated_at <= b.created_at \
           AND NOT EXISTS (SELECT 1 FROM baselines bl WHERE bl.project_id = me.project_id \
             AND bl.build_name = me.name AND bl.created_at > b.created_at AND bl.build_id <> b.id) \
           AND NOT EXISTS ( \
             (SELECT name, platform, environment, kind, source_fingerprint, source_blob, threshold, \
                ignore_anti_aliasing, meta, format, ignore_rules, error FROM snapshots \
              WHERE build_id = b.id AND NOT carried_forward AND state <> 'removed' AND platform <> 'visualci' \
              EXCEPT ALL \
              SELECT name, platform, environment, kind, source_fingerprint, source_blob, threshold, \
                ignore_anti_aliasing, meta, format, ignore_rules, error FROM snapshots \
              WHERE build_id = me.id AND NOT carried_forward AND state <> 'removed' AND platform <> 'visualci') \
             UNION ALL \
             (SELECT name, platform, environment, kind, source_fingerprint, source_blob, threshold, \
                ignore_anti_aliasing, meta, format, ignore_rules, error FROM snapshots \
              WHERE build_id = me.id AND NOT carried_forward AND state <> 'removed' AND platform <> 'visualci' \
              EXCEPT ALL \
              SELECT name, platform, environment, kind, source_fingerprint, source_blob, threshold, \
                ignore_anti_aliasing, meta, format, ignore_rules, error FROM snapshots \
              WHERE build_id = b.id AND NOT carried_forward AND state <> 'removed' AND platform <> 'visualci')) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .select_as()
    .await?;
    Ok(found.into_iter().next())
}

/// Processing's first step for a CI build: when it was sent no snapshots and an earlier build covers its commit, it
/// follows that build. `None`: it doesn't, so it's processed as usual. `Some(false)`: the earlier build is still
/// processing, and this one waits for it. `Some(true)`: it concluded with the earlier build's result.
///
/// # Errors
/// On a database error.
pub async fn follow(build: &Build) -> laravel::Result<Option<bool>> {
    if build.mode != "ci" {
        return Ok(None);
    }
    let empty = said_nothing(build).await?;
    let earlier = match build.covered_by_build_id {
        Some(id) => Build::find(id).await?,
        // Same commit first ([`covering`]; [`adopt`] set `covered_by_build_id` on finalizing), then the branch.
        None if empty => match covering(build).await? {
            Some(earlier) => Some(earlier),
            None => Box::pin(behind(build)).await?,
        },
        // A twin is matched by the snapshots both were sent: a build that sent none (its manifest or groups matched)
        // has none to match, and is compared as usual.
        None if sent(build.id).await? > 0 => twin(build).await?,
        None => None,
    };
    let Some(earlier) = earlier else { return Ok(None) };
    if !matches!(earlier.state.as_str(), "completed" | "failed") {
        if build.covered_by_build_id.is_none() {
            let mut build = build.clone();
            let warnings = with_warning(&build, &earlier, empty);
            update!(build { covered_by_build_id: Some(earlier.id), warnings }).await?;
        }
        return Ok(Some(false));
    }
    mirror(build.id, &earlier).await?;
    Ok(Some(true))
}

/// The build's warnings with the one that says which build it follows and why: the same snapshots ([`twin_warning`]),
/// none on the same commit ([`covered_warning`]), or none on purpose behind the branch's earlier build
/// ([`behind_warning`]).
fn with_warning(build: &Build, earlier: &Build, empty: bool) -> serde_json::Value {
    let mut warnings: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    let number = earlier.number;
    let warning = if !empty {
        twin_warning(number)
    } else if earlier.commit_sha == build.commit_sha {
        covered_warning(number)
    } else {
        behind_warning(number)
    };
    // One at a time: a build that moves on to a superseding build drops the warning naming the build it followed.
    warnings.retain(|w| followed_in(w).is_none() || *w == warning);
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
    serde_json::json!(warnings)
}

/// Why a build follows build #`number`, from its warning: `twin` ([`twin_warning`]), `covered` ([`covered_warning`]) or
/// `behind` ([`behind_warning`]).
#[must_use]
pub fn follow_kind(warning: &str, number: i32) -> Option<&'static str> {
    [("twin", twin_warning(number)), ("covered", covered_warning(number)), ("behind", behind_warning(number))]
        .into_iter()
        .find_map(|(kind, w)| (w == warning).then_some(kind))
}

/// The build a warning says this build follows: the number in a [`twin_warning`], [`covered_warning`] or
/// [`behind_warning`].
#[must_use]
pub fn followed_in(warning: &str) -> Option<i32> {
    warning.match_indices('#').find_map(|(at, _)| {
        let digits: String = warning[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        let n = digits.parse().ok()?;
        [twin_warning(n), covered_warning(n), behind_warning(n)].iter().any(|w| w == warning).then_some(n)
    })
}

/// Give the build the earlier build's result: completed, with its conclusion, review state and superseding build (a
/// failed earlier build fails it). A superseded earlier build gives the result of the build that superseded it
/// ([`superseder`]), which the build follows from then on. Under the build's advisory lock; only a build still
/// processing, or one that already follows `earlier` (or the build that superseded it). Returns whether anything
/// changed.
///
/// # Errors
/// On a database error.
pub async fn mirror(build_id: i64, earlier: &Build) -> laravel::Result<bool> {
    // A superseded build stands for the review that superseded it: the follower follows that build from now on, so
    // only a superseding approval passes it (a neutral "Superseded" check would pass a gate), under the same settings.
    let followed = earlier.id;
    let resolved = Box::pin(superseder(earlier.clone())).await?;
    let earlier = &resolved;
    Box::pin(db::transaction(async |_| {
        super::processing::lock(build_id).await?;
        let mut build = Build::find_or_fail(build_id).await?;
        let follows = build.state == "processing"
            || build.covered_by_build_id == Some(followed)
            || build.covered_by_build_id == Some(earlier.id);
        if !follows || build.mode != "ci" {
            return Ok(false);
        }
        if earlier.id != followed && comparing_config(earlier) != comparing_config(&build) {
            return Ok(false);
        }
        let failed = earlier.state == "failed" || earlier.conclusion.as_deref() == Some("failed");
        let conclusion = if failed { Some("failed".to_string()) } else { earlier.conclusion.clone() };
        let review_state = if failed { "none".to_string() } else { earlier.review_state.clone() };
        let error = failed.then(|| match &earlier.error {
            Some(e) => format!("Build #{} failed: {e}", earlier.number),
            None => format!("Build #{} failed: see that build", earlier.number),
        });
        let superseded_by_build_id = earlier.superseded_by_build_id;
        let covered_by_build_id = Some(earlier.id);
        // Its counts too, for the lists of builds: its page shows that build's snapshots (`http::ui::builds`).
        let stats = earlier.stats.clone();
        // A twin was sent rows; a follower of its commit or branch wasn't, whether or not its groups matched.
        let warnings = with_warning(&build, earlier, sent(build.id).await? == 0);
        let unchanged = build.state == "completed"
            && build.conclusion == conclusion
            && build.review_state == review_state
            && build.error == error
            && build.superseded_by_build_id == superseded_by_build_id
            && build.covered_by_build_id == covered_by_build_id
            && build.stats == stats
            && build.warnings == warnings;
        if unchanged {
            return Ok(false);
        }
        let completed_at = build.completed_at.or_else(|| Some(laravel::now().timestamp()));
        update!(build {
            state: "completed",
            conclusion,
            review_state,
            error,
            superseded_by_build_id,
            covered_by_build_id,
            stats,
            warnings,
            completed_at
        })
        .await?;
        Ok(true)
    }))
    .await
}

/// A build changed (it concluded, was reviewed, superseded, closed or reopened): the builds that follow it take its
/// result, and their checks, comments and pages follow (`BuildChanged`).
///
/// # Errors
/// On a database or queue error.
pub async fn update_followers(build_id: i64) -> laravel::Result<usize> {
    let id = build_id;
    let followers: Vec<i64> =
        db::query!("SELECT id FROM builds WHERE covered_by_build_id = {id} ORDER BY id").select_as().await?;
    if followers.is_empty() {
        return Ok(0);
    }
    let Some(earlier) = Build::find(id).await? else { return Ok(0) };
    if !matches!(earlier.state.as_str(), "completed" | "failed") {
        return Ok(0);
    }
    // Given up on before it was finalized (no finalizing job ran): its failure isn't a result. The followers still
    // processing run again, and finalize it ([`adopt_on_branch`]) rather than fail with it.
    if earlier.state == "failed" && earlier.finalized_at.is_none() && Box::pin(adoptable(earlier.id)).await? {
        let waiting: Vec<i64> = db::query!(
            "SELECT id FROM builds WHERE covered_by_build_id = {id} AND state = 'processing' AND subset ORDER BY id"
        )
        .select_as()
        .await?;
        if !waiting.is_empty() {
            for follower in &waiting {
                Box::pin(crate::jobs::process_build::ProcessBuild { build_id: *follower }.dispatch().into_future())
                    .await?;
            }
            return Ok(0);
        }
    }
    let mut changed = 0;
    for follower in followers {
        if Box::pin(mirror(follower, &earlier)).await? {
            changed += 1;
            crate::events::BuildChanged { build_id: follower }.dispatch().await?;
        }
    }
    Ok(changed)
}

/// Why a build that follows another can't be reviewed itself.
#[must_use]
pub fn not_reviewable(number: i32) -> String {
    format!(
        "This build shows the result of build #{number} (this run sent no snapshots, or the same ones): it already \
         compared this commit, or it's this branch's last build of the suite and isn't approved yet. Review build \
         #{number} instead."
    )
}
