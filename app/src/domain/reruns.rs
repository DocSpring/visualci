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

use laravel::db;
use laravel::model::update;

use super::builds::EMPTY_BUILD;
use crate::models::Build;

/// The warning on a build that follows an earlier one.
#[must_use]
pub fn covered_warning(number: i32) -> String {
    format!(
        "No snapshots were sent in this run; build #{number} already covers this commit (a rerun of failed jobs?), so \
         this build shows its result."
    )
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
/// environment, commit and branch that was finalized (processing or completed), wasn't empty itself, and follows no
/// build itself. The branch counts: the same commit on another branch compares with other baselines and has its own
/// review rules, so its result isn't this build's.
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
         ORDER BY id DESC LIMIT 1"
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
    let earlier = match build.covered_by_build_id {
        Some(id) => Build::find(id).await?,
        None if sent(build.id).await? == 0 => covering(build).await?,
        None => None,
    };
    let Some(earlier) = earlier else { return Ok(None) };
    if !matches!(earlier.state.as_str(), "completed" | "failed") {
        if build.covered_by_build_id.is_none() {
            let mut build = build.clone();
            let warnings = with_warning(&build, earlier.number);
            update!(build { covered_by_build_id: Some(earlier.id), warnings }).await?;
        }
        return Ok(Some(false));
    }
    mirror(build.id, &earlier).await?;
    Ok(Some(true))
}

fn with_warning(build: &Build, number: i32) -> serde_json::Value {
    let mut warnings: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    let warning = covered_warning(number);
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
    serde_json::json!(warnings)
}

/// Give the build the earlier build's result: completed, with its conclusion, review state and superseding build (a
/// failed earlier build fails it). Under the build's advisory lock; only a build still processing, or one that already
/// follows `earlier`. Returns whether anything changed.
///
/// # Errors
/// On a database error.
pub async fn mirror(build_id: i64, earlier: &Build) -> laravel::Result<bool> {
    Box::pin(db::transaction(async |_| {
        super::processing::lock(build_id).await?;
        let mut build = Build::find_or_fail(build_id).await?;
        let follows = build.state == "processing" || build.covered_by_build_id == Some(earlier.id);
        if !follows || build.mode != "ci" {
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
        let warnings = with_warning(&build, earlier.number);
        let unchanged = build.state == "completed"
            && build.conclusion == conclusion
            && build.review_state == review_state
            && build.error == error
            && build.superseded_by_build_id == superseded_by_build_id
            && build.covered_by_build_id == covered_by_build_id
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
    let mut changed = 0;
    for follower in followers {
        if mirror(follower, &earlier).await? {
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
        "This build was sent no snapshots: it shows the result of build #{number}, which covers the same commit. Review \
         build #{number} instead."
    )
}
