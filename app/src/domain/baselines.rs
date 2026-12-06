//! Per-snapshot baselines.
//!
//! A build compares each snapshot with its own baseline, worked out in two layers:
//!
//! 1. **The anchor**: the nearest ancestor commit's approved CI build of the same suite, else the newest approved one
//!    on the build's base branch (a pull request's target, [`base_branch`]), else on the default branch. Only an
//!    approved build (or one approved on its own: the default branch's first, or one with no changes) is ever an
//!    anchor: a pending build, the pull request's own earlier run included, never is, since what it was compared with
//!    came from its own anchor and would hide the pull request's changes (sc-9247). Every build holds every snapshot
//!    (its own rows and the groups it reads from earlier builds, `effective_snapshots`), so the anchor knows each
//!    one's approved state at that commit.
//! 2. **Approvals since**: every approved change is a row in `baselines` (the snapshot, or its removal) with the
//!    build, commit, branch, environment and mode it came from. Rows newer than the anchor are laid on top: CI
//!    approvals on the build's ancestry, and any approval on the build's own branch. A local approval counts on its
//!    own branch only, never through ancestry.
//! 3. **Merges**: a pull request's approvals reach its base branch only when it merges ([`record_merge`] copies them
//!    to the merge commit), and count through that commit's place in a build's history. Nothing is taken from an
//!    unrelated branch, and only the default branch's first build is approved without review. A pull request's base
//!    branch takes the default branch's place for it: its CI approvals are the pull request's starting point, and the
//!    default branch's then count only through the build's history (or when the anchor came from it).
//!
//! Documents and text are the same everywhere and keep one shared set (environment `""`). Screenshots keep a set per
//! environment: CI's comes from the anchor and CI approvals; a laptop's from its own approvals on the branch (or CI
//! approvals on the default branch), falling back to the closest environment's.

use std::collections::{HashMap, HashSet};

use laravel::db;

use super::environments::{SHARED, search_order};
use super::snapshots::is_config_item;
use crate::models::{Baseline, Build, Project, Snapshot};

/// A snapshot's baseline: the snapshot to compare with, and the approval row it came from (`None` when it came from the
/// anchor build).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub row: Option<Baseline>,
    pub snapshot: Snapshot,
}

/// The commit and its ancestors, nearest first.
#[must_use]
pub fn ancestry(build: &Build) -> Vec<String> {
    let mut commits = vec![build.commit_sha.clone()];
    commits.extend(build.parent_commits.iter().cloned());
    commits
}

/// The branch a build's changes are measured against: its pull request's base branch when CI named one, else the
/// project's default branch. A base branch counts only on a pull request's build that isn't on the default branch: a
/// push build naming one would otherwise take an unmerged branch's approvals.
#[must_use]
pub fn base_branch<'a>(build: &'a Build, project: &'a Project) -> &'a str {
    build
        .base_branch
        .as_deref()
        .filter(|b| {
            !b.is_empty() && *b != build.branch && build.pr_number.is_some() && build.branch != project.default_branch
        })
        .unwrap_or(&project.default_branch)
}

/// The branches whose CI approvals count for a build wherever on the branch they were made: its base branch, and the
/// branch its anchor came from (the default branch, when the base branch had no approved build). The default branch's
/// other approvals count only through the build's history: a pull request into a release branch never takes the
/// default branch's newer approvals.
fn trusted_branches(build: &Build, project: &Project, anchor: Option<&Build>) -> Vec<String> {
    let mut out = vec![base_branch(build, project).to_string()];
    if let Some(a) = anchor
        && a.branch == project.default_branch
        && !out.contains(&a.branch)
    {
        out.push(a.branch.clone());
    }
    out
}

/// The nearest ancestor commit's approved CI build of this suite. Never the build itself, nor an empty build that
/// follows another (`domain::reruns`: it holds no snapshots, and the build it follows is on the same commit).
async fn nearest_approved(build: &Build) -> laravel::Result<Option<Build>> {
    let commits = ancestry(build);
    let (project_id, name, id) = (build.project_id, build.name.as_str(), build.id);
    let candidates: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' \
           AND state = 'completed' AND id <> {id} AND commit_sha IN ({...commits}) AND covered_by_build_id IS NULL \
           AND review_state IN ('approved', 'auto_approved') ORDER BY id DESC"
    )
    .select_as()
    .await?;
    Ok(commits.iter().find_map(|c| candidates.iter().find(|b| &b.commit_sha == c)).cloned())
}

/// The anchor build: the nearest ancestor commit's approved CI build of this suite, else the newest approved CI build
/// on the build's base branch ([`base_branch`]), else on the default branch. Never a pending, rejected or failed
/// build: what one of those was compared with isn't anything anyone approved for this build. Never an empty build
/// that follows another either: it shows that build's review state but holds no snapshots.
///
/// # Errors
/// On a database error.
pub async fn anchor(build: &Build, project: &Project) -> laravel::Result<Option<Build>> {
    if let Some(best) = nearest_approved(build).await? {
        return Ok(Some(best));
    }
    let (project_id, name, id) = (build.project_id, build.name.as_str(), build.id);
    let base = base_branch(build, project);
    let order = if base == project.default_branch { vec![base] } else { vec![base, project.default_branch.as_str()] };
    for branch in order {
        let newest: Option<Build> = db::query!(
            "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' \
               AND state = 'completed' AND branch = {branch} AND covered_by_build_id IS NULL \
               AND review_state IN ('approved', 'auto_approved') AND id < {id} ORDER BY id DESC LIMIT 1"
        )
        .select_one_as()
        .await?;
        if newest.is_some() {
            return Ok(newest);
        }
    }
    Ok(None)
}

/// The nearest ancestor commit's CI build on `branch` that's still waiting for review, older than the build (for
/// [`super::inherited`]: a pull request built on top of an unreviewed base-branch build).
///
/// # Errors
/// On a database error.
pub async fn nearest_pending_on(build: &Build, branch: &str) -> laravel::Result<Option<Build>> {
    let commits = ancestry(build);
    let (project_id, name, id) = (build.project_id, build.name.as_str(), build.id);
    let candidates: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' \
           AND state = 'completed' AND id < {id} AND branch = {branch} AND commit_sha IN ({...commits}) \
           AND covered_by_build_id IS NULL AND review_state = 'pending' ORDER BY id DESC"
    )
    .select_as()
    .await?;
    Ok(commits.iter().find_map(|c| candidates.iter().find(|b| &b.commit_sha == c)).cloned())
}

/// Whether the suite has any CI build on `branch`.
///
/// # Errors
/// On a database error.
pub async fn branch_has_builds(build: &Build, branch: &str) -> laravel::Result<bool> {
    let (project_id, name) = (build.project_id, build.name.as_str());
    let found: Option<i32> = db::query!(
        "SELECT 1 FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' AND branch = {branch} \
         LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(found.is_some())
}

/// What a build says about one snapshot's approved state.
enum Said {
    /// This version is the approved one.
    Is(Box<Snapshot>),
    /// Its removal was approved: it isn't expected any more.
    Removed,
    /// Nothing approved here: look in the build's own base.
    LookFurther,
}

/// What one build says about each of its snapshots, its own and those it reads from earlier builds.
async fn effective_one(build: &Build) -> laravel::Result<Vec<((String, String), Said)>> {
    let list: Vec<Snapshot> =
        super::snapshots::of_build(build.id).await?.into_iter().filter(|s| !is_config_item(s)).collect();
    let all_approved = matches!(build.review_state.as_str(), "approved" | "auto_approved");
    let approved = |s: &Snapshot| all_approved || s.review.as_deref() == Some("approved");
    // Unapproved changes (and failures) stand for the version they were compared with.
    let stands_for_base =
        |s: &Snapshot| (matches!(s.state.as_str(), "changed" | "removed") && !approved(s)) || s.state == "failed";
    let base_ids: Vec<i64> = list.iter().filter(|s| stands_for_base(s)).filter_map(|s| s.base_snapshot_id).collect();
    let bases = load(&base_ids).await?;
    Ok(list
        .into_iter()
        .map(|s| {
            let key = (s.name.clone(), s.platform.clone());
            let said = if stands_for_base(&s) {
                s.base_snapshot_id
                    .and_then(|id| bases.get(&id).cloned())
                    .map_or(Said::LookFurther, |b| Said::Is(Box::new(b)))
            } else if s.state == "removed" && approved(&s) {
                Said::Removed
            } else if s.state == "added" && !approved(&s) {
                Said::LookFurther
            } else {
                Said::Is(Box::new(s))
            };
            (key, said)
        })
        .collect())
}

/// Snapshots by id (real rows: a base or baseline id is always one).
async fn load(ids: &[i64]) -> laravel::Result<HashMap<i64, Snapshot>> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(10_000) {
        for s in Snapshot::query().filter(Snapshot::id.is_in(chunk.to_vec())).get().await? {
            out.insert(s.id, s);
        }
    }
    Ok(out)
}

/// Each snapshot's approved state in the anchor build, keyed by (name, platform). An unapproved addition in a pending
/// build says nothing, so those snapshots are looked up in the anchor's own base build, and so on back: a chain of
/// unreviewed builds never hides an older approval.
async fn effective(
    anchor: &Build,
    for_build: &Build,
    project: &Project,
) -> laravel::Result<HashMap<(String, String), Snapshot>> {
    // Only builds on the resolving build's history count: its ancestors, its branch, its base branch (and the default
    // branch when the anchor came from it).
    let ancestors: HashSet<String> = ancestry(for_build).into_iter().collect();
    let trusted = trusted_branches(for_build, project, Some(anchor));
    let counts =
        |b: &Build| ancestors.contains(&b.commit_sha) || b.branch == for_build.branch || trusted.contains(&b.branch);
    let mut out = HashMap::new();
    let mut pending: Option<HashSet<(String, String)>> = None;
    let mut seen = HashSet::new();
    let mut build = anchor.clone();
    for _ in 0..50 {
        if !seen.insert(build.id) {
            break;
        }
        let mut still = HashSet::new();
        for (key, said) in effective_one(&build).await? {
            if pending.as_ref().is_some_and(|p| !p.contains(&key)) {
                continue;
            }
            match said {
                Said::Is(s) => {
                    out.insert(key, *s);
                }
                Said::Removed => {}
                Said::LookFurther => {
                    still.insert(key);
                }
            }
        }
        // Snapshots this build didn't have at all stay unresolved too.
        if let Some(p) = &pending {
            for key in p {
                if !out.contains_key(key) && !still.contains(key) {
                    still.insert(key.clone());
                }
            }
        }
        if still.is_empty() {
            break;
        }
        let Some(base_id) = build.base_build_id else { break };
        let Some(base) = Build::find(base_id).await? else { break };
        if !counts(&base) {
            break;
        }
        build = base;
        pending = Some(still);
    }
    Ok(out)
}

/// The baseline of every snapshot the build could compare against, keyed by (name, platform), and the anchor build.
/// Snapshots whose removal was approved are left out.
///
/// # Errors
/// On a database error.
pub async fn resolve(
    build: &Build,
    project: &Project,
) -> laravel::Result<(HashMap<(String, String), Resolved>, Option<Build>)> {
    resolve_inner(build, project, false).await
}

/// [`resolve`] as at the build's commit, for a gallery version (`domain::gallery_versions`): only what was approved at
/// that commit or its ancestors counts. No anchor beyond its history, and no approval just for being on the same
/// branch (a later commit's).
///
/// # Errors
/// On a database error.
pub async fn resolve_at_commit(
    build: &Build,
    project: &Project,
) -> laravel::Result<(HashMap<(String, String), Resolved>, Option<Build>)> {
    resolve_inner(build, project, true).await
}

async fn resolve_inner(
    build: &Build,
    project: &Project,
    at_commit: bool,
) -> laravel::Result<(HashMap<(String, String), Resolved>, Option<Build>)> {
    let anchor = if at_commit { nearest_approved(build).await? } else { anchor(build, project).await? };
    let from_anchor = match &anchor {
        Some(a) => effective(a, build, project).await?,
        None => HashMap::new(),
    };
    let after = anchor.as_ref().map_or(0, |a| a.id);
    let history = ancestry(build);
    // Commits nearer than the anchor's in this build's history (all of it when the anchor isn't on it): an approval made
    // there is newer than the anchor whatever its id. A pull request build approved in part before the default branch
    // built its parent commit keeps those approvals when the next build anchors on that later build.
    let anchor_at = anchor.as_ref().and_then(|a| history.iter().position(|c| c == &a.commit_sha));
    let nearer: Vec<String> = history[..anchor_at.unwrap_or(history.len())].to_vec();
    let nearer_or_none = if nearer.is_empty() { vec![String::new()] } else { nearer.clone() };
    let nearer_set: HashSet<&String> = nearer.iter().collect();

    // Approvals newer than the anchor (by id, or by commit nearer in the history): CI ones on the ancestry, and any on
    // this branch. A merged pull request's
    // approvals count only through their merge commit's place in this build's history. For local environments also
    // older ones, since the anchor (a CI build) doesn't carry their screenshots. Local approvals apply only to their
    // own branch; on the base branch (and the default branch when the anchor came from it) only CI approvals count for
    // other branches.
    let trusted = trusted_branches(build, project, anchor.as_ref());
    let (project_id, build_name, id) = (build.project_id, build.name.as_str(), build.id);
    // As at a commit, no row counts for its branch alone.
    let branch = build.branch.as_str();
    let rows: Vec<Baseline> = db::query!(
        "SELECT * FROM baselines WHERE project_id = {project_id} AND build_name = {build_name} AND build_id <> {id} \
           AND ( \
             (approval <> 'merged' AND (build_id > {after} OR commit_sha IN ({...nearer_or_none})) \
               AND ((mode = 'ci' AND commit_sha IN ({...history})) OR (branch = {branch} AND NOT {at_commit}))) \
             OR (approval = 'merged' AND commit_sha IN ({...history})) \
             OR (environment NOT IN ('', 'ci') AND ((branch = {branch} AND NOT {at_commit}) OR (branch IN ({...trusted}) AND mode = 'ci')) \
               AND (NOT {at_commit} OR commit_sha IN ({...history}))) \
           ) ORDER BY id"
    )
    .select_as()
    .await?;

    // A merged pull request's approvals count until the anchor is at or past the merge: then the anchor carries them,
    // and a later approval must win.
    let anchor_history: HashSet<String> = anchor.as_ref().map(ancestry).unwrap_or_default().into_iter().collect();
    let merged_and_new = |r: &Baseline| r.approval == "merged" && !anchor_history.contains(&r.commit_sha);
    let rows: Vec<Baseline> = rows.into_iter().filter(|r| r.approval != "merged" || merged_and_new(r)).collect();

    // The latest row per (name, platform, environment); rows newer than the anchor or on this branch win over older
    // default-branch ones.
    let mut latest: HashMap<(String, String, String), Baseline> = HashMap::new();
    let newer = |r: &Baseline| r.build_id > after || nearer_set.contains(&r.commit_sha);
    let rank = |r: &Baseline| (newer(r) || (!at_commit && r.branch == build.branch) || merged_and_new(r), r.id);
    // Between two merged pull requests' approvals, the nearer merge in this build's history wins (it was merged later
    // on this line), whatever order the webhooks arrived in.
    let nearness = |r: &Baseline| history.iter().position(|c| c == &r.commit_sha).unwrap_or(usize::MAX);
    let better = |new: &Baseline, old: &Baseline| {
        if new.approval == "merged" && old.approval == "merged" && nearness(new) != nearness(old) {
            nearness(new) < nearness(old)
        } else {
            rank(old) < rank(new)
        }
    };
    for row in rows {
        let key = (row.name.clone(), row.platform.clone(), row.environment.clone());
        if latest.get(&key).is_none_or(|existing| better(&row, existing)) {
            latest.insert(key, row);
        }
    }

    let mut names: Vec<(String, String)> = from_anchor.keys().cloned().collect();
    names.extend(latest.keys().map(|(n, p, _)| (n.clone(), p.clone())));
    names.sort();
    names.dedup();

    let mut chosen: HashMap<(String, String), (Option<Baseline>, Option<i64>)> = HashMap::new();
    for key in names {
        let anchor_snapshot = from_anchor.get(&key);
        let shared = anchor_snapshot.map_or_else(
            || latest.keys().any(|(n, p, e)| (n, p) == (&key.0, &key.1) && e == SHARED),
            |s| s.environment == SHARED,
        );
        let order = if shared { search_order(SHARED) } else { search_order(&build.environment) };
        let pick = order.iter().find_map(|env| {
            let row = latest.get(&(key.0.clone(), key.1.clone(), env.clone()));
            if env == SHARED || env == "ci" {
                // CI's set and the shared set: a newer approval, else the anchor's snapshot.
                match row {
                    Some(r) => Some((Some(r.clone()), r.snapshot_id)),
                    None => anchor_snapshot.filter(|s| &s.environment == env).map(|s| (None, Some(s.id))),
                }
            } else {
                row.map(|r| (Some(r.clone()), r.snapshot_id))
            }
        });
        if let Some(p) = pick {
            chosen.insert(key, p);
        }
    }

    let ids: Vec<i64> = chosen.values().filter_map(|(_, id)| *id).collect();
    let mut snapshots = load(&ids).await?;
    let resolved = chosen
        .into_iter()
        .filter_map(|(key, (row, id))| {
            // A removal ends the lookup: the snapshot isn't expected any more.
            let snapshot = id.and_then(|id| snapshots.remove(&id))?;
            Some((key, Resolved { row, snapshot }))
        })
        .collect();
    Ok((resolved, anchor))
}

/// Whether a build's working tree had uncommitted changes (local builds only).
fn dirty(build: &Build) -> bool {
    build.mode == "local" && build.environment_info.get("dirty").and_then(serde_json::Value::as_bool) == Some(true)
}

struct NewRow {
    project_id: i64,
    build_name: String,
    name: String,
    platform: String,
    environment: String,
    branch: String,
    commit_sha: String,
    build_id: i64,
    snapshot_id: Option<i64>,
    approved_by: Option<i64>,
    review_id: Option<i64>,
    approval: String,
    mode: String,
}

/// Record approved snapshots as baselines: changed and added ones as themselves, removed ones as their removal.
/// Unchanged snapshots already match a baseline and aren't recorded again. Returns how many were left out: a local
/// build with uncommitted changes can only approve its own environment's screenshots, never the shared set or CI's.
///
/// # Errors
/// On a database error.
pub async fn record(
    build: &Build,
    approved: &[&Snapshot],
    approved_by: Option<i64>,
    review_id: Option<i64>,
    approval: &str,
) -> laravel::Result<usize> {
    let changes: Vec<&Snapshot> = approved
        .iter()
        .copied()
        .filter(|s| matches!(s.state.as_str(), "changed" | "added" | "removed") && !is_config_item(s))
        .collect();
    let allowed = |s: &Snapshot| !dirty(build) || (s.environment != SHARED && s.environment != "ci");
    let rows: Vec<NewRow> = changes
        .iter()
        .filter(|s| allowed(s))
        .map(|s| NewRow {
            project_id: build.project_id,
            build_name: build.name.clone(),
            name: s.name.clone(),
            platform: s.platform.clone(),
            environment: s.environment.clone(),
            branch: build.branch.clone(),
            commit_sha: build.commit_sha.clone(),
            build_id: build.id,
            snapshot_id: (s.state != "removed").then_some(s.id),
            approved_by,
            review_id,
            approval: approval.to_string(),
            mode: build.mode.clone(),
        })
        .collect();
    let skipped = changes.len() - rows.len();
    // 13 parameters a row, well under PostgreSQL's 65,535.
    for chunk in rows.chunks(4000) {
        db::query!(
            "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
               snapshot_id, approved_by, review_id, approval, mode) \
             VALUES {...chunk(project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
               snapshot_id, approved_by, review_id, approval, mode)}"
        )
        .insert()
        .await?;
    }
    Ok(skipped)
}

/// A pull request was merged: its branch's current CI approvals become the base branch's at the merge commit, so the
/// base branch's next build compares with what the pull request approved, even after a squash merge. The merge itself is
/// recorded too (`merges`, with the pull request's head commit): a build at the merge commit that runs none of the pull
/// request's jobs again takes what it changed without a review from its builds ([`merged_prs`]). Safe to call twice for
/// the same merge, and for several pull requests merged at one commit. Returns how many approvals it recorded.
///
/// # Errors
/// On a database error.
pub async fn record_merge(
    project_id: i64,
    head_branch: &str,
    base_branch: &str,
    merge_commit: &str,
    head_sha: Option<&str>,
) -> laravel::Result<u64> {
    // On the app's clock, as builds' created_at is: the merge is ordered against the head branch's builds by time.
    let now = laravel::now().timestamp();
    db::query!(
        "INSERT INTO merges (project_id, head_branch, base_branch, merge_commit, head_sha, created_at) \
         VALUES ({project_id}, {head_branch}, {base_branch}, {merge_commit}, {head_sha}, {now}) \
         ON CONFLICT (project_id, merge_commit, head_branch) \
           DO UPDATE SET head_sha = COALESCE(merges.head_sha, EXCLUDED.head_sha)"
    )
    .insert()
    .await?;
    copy_merged_approvals(project_id, head_branch, base_branch, merge_commit).await
}

/// The newest of a merged pull request's builds whose approvals count for its merge: its build at its head commit
/// (else the newest made before the merge was first recorded). Approvals of later builds (the branch name reused) don't.
async fn merge_upto(project_id: i64, head_branch: &str, merge_commit: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COALESCE( \
           (SELECT MAX(b.id) FROM builds b JOIN merges m ON m.project_id = b.project_id \
              AND m.head_branch = b.branch AND m.merge_commit = {merge_commit} AND b.commit_sha = m.head_sha \
            WHERE b.project_id = {project_id} AND b.branch = {head_branch}), \
           (SELECT MAX(b.id) FROM builds b JOIN merges m ON m.project_id = b.project_id \
              AND m.head_branch = b.branch AND m.merge_commit = {merge_commit} \
            WHERE b.project_id = {project_id} AND b.branch = {head_branch} AND b.created_at <= m.created_at), 0)"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// Copy a merged pull request's CI approvals (of its builds up to [`merge_upto`]) to its base branch at the merge
/// commit. Per snapshot, the approval of the newest build that approved it, and only when no newer build up to the
/// head changed it again or has other content for it: approving an old build late (working through a queue of
/// superseded builds) never copies its stale version over the head's, nor over a newer change still waiting for
/// review, and an approval a rebase left behind (the branch's later builds match the default branch's newer version,
/// so they read unchanged) never takes the default branch back to it (DocSpring/visualci main build #1935). That's
/// decided by the newest later build that knew the snapshot's content, as in [`merged_snapshots`] (never one that
/// carried it forward because CI skipped its jobs): the approval stands when that build holds the approved version, or
/// read unchanged against it (a row it reads from an earlier build: that build's own), so noise under the threshold
/// doesn't count; or it holds the approved version itself and read unchanged against the same base the approval was
/// made over (it matched the approval, not its base: the reviewer saw this very change). PR #353's approvals weren't
/// copied for that, and main's builds #2105 and #2108 waited for their review again (6 Dec 2026). Over another base
/// (main changed that snapshot since, and the pull request kept its own version), nobody compared the two: the change
/// waits for review on the base branch. An
/// `inherited` approval (the default branch's own change, approved there: `inherited::settle_on_approval`) is never
/// copied back to it. Each approval once: a second delivery copies nothing again, another pull request merged at the
/// same commit still copies its own, and an approval made after the merge (`reach_merges`) is copied then. An
/// approval whose approver may no longer approve here (`approvers::still_approves`) isn't copied: the change waits
/// for review on the base branch. Returns how many.
async fn copy_merged_approvals(
    project_id: i64,
    head_branch: &str,
    base_branch: &str,
    merge_commit: &str,
) -> laravel::Result<u64> {
    let upto = merge_upto(project_id, head_branch, merge_commit).await?;
    let lapsed = lapsed_approvals(project_id, head_branch).await?;
    let done = db::query!(
        "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
           snapshot_id, approved_by, review_id, approval, mode, created_at) \
         SELECT project_id, build_name, name, platform, environment, {base_branch}, {merge_commit}, build_id, snapshot_id, \
           approved_by, review_id, 'merged', 'ci', now() \
         FROM (SELECT DISTINCT ON (bl.build_name, bl.name, bl.platform, bl.environment) bl.* FROM baselines bl \
               LEFT JOIN snapshots aps ON aps.id = bl.snapshot_id \
               LEFT JOIN snapshots apb ON apb.id = aps.base_snapshot_id \
               WHERE bl.project_id = {project_id} AND bl.branch = {head_branch} AND bl.mode = 'ci' \
                 AND bl.build_id <= {upto} AND bl.approval <> 'inherited' \
                 AND NOT EXISTS (SELECT 1 FROM builds nb JOIN snapshots ns ON ns.build_id = nb.id \
                   WHERE nb.project_id = {project_id} AND nb.branch = {head_branch} AND nb.mode = 'ci' \
                     AND nb.name = bl.build_name AND nb.id > bl.build_id AND nb.id <= {upto} \
                     AND nb.state = 'completed' AND nb.covered_by_build_id IS NULL \
                     AND ns.name = bl.name AND ns.platform = bl.platform AND ns.environment = bl.environment \
                     AND NOT ns.carried_forward AND ns.state IN ('changed', 'added', 'removed')) \
                 AND (aps.id IS NULL OR aps.source_fingerprint = '' OR COALESCE(( \
                   SELECT CASE WHEN NOT ns.sourced AND ns.state IN ('unchanged', 'ignored') \
                     THEN nbase.source_fingerprint IS NOT DISTINCT FROM aps.source_fingerprint \
                       OR (ns.source_fingerprint = aps.source_fingerprint AND nbase.id IS NOT NULL \
                         AND nbase.source_fingerprint IS NOT DISTINCT FROM apb.source_fingerprint) \
                     ELSE ns.source_fingerprint = aps.source_fingerprint END \
                   FROM builds nb JOIN effective_snapshots ns ON ns.build_id = nb.id \
                   LEFT JOIN snapshots nbase ON nbase.id = ns.base_snapshot_id \
                   WHERE nb.project_id = {project_id} AND nb.branch = {head_branch} AND nb.mode = 'ci' \
                     AND nb.name = bl.build_name AND nb.id > bl.build_id AND nb.id <= {upto} \
                     AND nb.state = 'completed' AND nb.covered_by_build_id IS NULL \
                     AND ns.name = bl.name AND ns.platform = bl.platform AND ns.environment = bl.environment \
                     AND ns.source_fingerprint <> '' AND ns.state NOT IN ('removed', 'failed') \
                     AND CASE WHEN ns.sourced THEN NOT EXISTS (SELECT 1 FROM build_groups g \
                         WHERE g.build_id = nb.id AND g.key = ns.group_key AND g.skipped) \
                       ELSE NOT ns.carried_forward OR NOT nb.subset OR nb.manifest_same_as_build_id IS NOT NULL \
                         OR EXISTS (SELECT 1 FROM build_groups g WHERE g.build_id = nb.id \
                           AND g.key = ns.group_key AND g.matched) END \
                   ORDER BY nb.id DESC LIMIT 1), true)) \
               ORDER BY bl.build_name, bl.name, bl.platform, bl.environment, bl.build_id DESC, bl.id DESC) latest \
         WHERE NOT {lapsed}::jsonb @> jsonb_build_array(jsonb_build_array(latest.approved_by, latest.review_id)) \
           AND NOT EXISTS (SELECT 1 FROM baselines m WHERE m.project_id = {project_id} AND m.approval = 'merged' \
                           AND m.commit_sha = {merge_commit} AND m.build_name = latest.build_name \
                           AND m.name = latest.name AND m.platform = latest.platform \
                           AND m.environment = latest.environment AND m.build_id = latest.build_id \
                           AND m.snapshot_id IS NOT DISTINCT FROM latest.snapshot_id)"
    )
    .insert()
    .await?;
    Ok(done.rows_affected())
}

/// The approvals on a branch (approver and review, as a JSON array of pairs) whose approver may no longer approve.
async fn lapsed_approvals(project_id: i64, branch: &str) -> laravel::Result<serde_json::Value> {
    let project = crate::models::Project::find_or_fail(project_id).await?;
    let pairs = db::query!(
        "SELECT DISTINCT approved_by, review_id FROM baselines \
         WHERE project_id = {project_id} AND branch = {branch} AND mode = 'ci'"
    )
    .select()
    .await?;
    let mut lapsed = Vec::new();
    for r in pairs {
        let (by, review): (Option<i64>, Option<i64>) = (r.try_get("approved_by")?, r.try_get("review_id")?);
        if !super::approvers::still_approves(&project, by, review).await? {
            lapsed.push(serde_json::json!([by, review]));
        }
    }
    Ok(serde_json::Value::Array(lapsed))
}

/// A CI build was approved after its pull request merged (its build at the head commit finished after the merge, say):
/// its approvals reach the base branch at each merge it's part of (at or before the merge's head commit), as if they
/// had been there when it merged. The base branch's later builds compare with them, and a build at the merge commit
/// still waiting finds them. Returns how many it copied.
///
/// # Errors
/// On a database error.
pub async fn reach_merges(build: &Build) -> laravel::Result<u64> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let (project_id, branch) = (build.project_id, build.branch.as_str());
    let merges = db::query!(
        "SELECT base_branch, merge_commit FROM merges WHERE project_id = {project_id} AND head_branch = {branch}"
    )
    .select()
    .await?;
    let mut copied = 0;
    for m in &merges {
        let (base_branch, merge_commit): (String, String) = (m.try_get("base_branch")?, m.try_get("merge_commit")?);
        if build.id <= merge_upto(project_id, branch, &merge_commit).await? {
            copied += copy_merged_approvals(project_id, branch, &base_branch, &merge_commit).await?;
        }
    }
    Ok(copied)
}

/// Withdraw the baselines a build's approval of these snapshots made: they were rejected after all.
///
/// # Errors
/// On a database error.
pub async fn withdraw(build: &Build, rejected: &[&Snapshot]) -> laravel::Result<()> {
    let id = build.id;
    for s in rejected {
        let (name, platform) = (s.name.as_str(), s.platform.as_str());
        db::query!("DELETE FROM baselines WHERE build_id = {id} AND name = {name} AND platform = {platform}")
            .delete()
            .await?;
    }
    Ok(())
}

/// For baseline rows that came from local approvals: "approved locally by nathan on macbook (local-mac)", by row id.
///
/// # Errors
/// On a database error.
pub async fn local_notes(ids: &[i64]) -> laravel::Result<HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let ids = ids.to_vec();
    let rows = db::query!(
        "SELECT bl.id, b.environment, b.environment_info->>'user' AS who, b.environment_info->>'machine' AS machine \
         FROM baselines bl JOIN builds b ON b.id = bl.build_id WHERE bl.id IN ({...ids}) AND bl.mode = 'local'"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let id: i64 = r.try_get("id")?;
        let env: String = r.try_get("environment")?;
        let who: Option<String> = r.try_get("who")?;
        let machine: Option<String> = r.try_get("machine")?;
        let mut note = "approved locally".to_string();
        if let Some(w) = who {
            note.push_str(&format!(" by {w}"));
        }
        if let Some(m) = machine {
            note.push_str(&format!(" on {m}"));
        }
        note.push_str(&format!(" ({env})"));
        out.insert(id, note);
    }
    Ok(out)
}

/// Where a snapshot's new version was already approved: the same name and platform, the same content (its
/// fingerprint), approved in a review in another build of the suite, on another branch or on this one (an earlier run
/// before a rebase), and not rejected since in a later build of that branch. A hint for the reviewer: it approves
/// nothing. On its own branch a CI build carries such an approval itself when the reviewer saw exactly that change
/// (`super::carried_approvals`); the hint covers the rest.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ApprovedElsewhere {
    pub branch: String,
    pub pr_number: Option<i32>,
    /// The build it was approved in, and the snapshot there.
    pub build: i32,
    pub snapshot_id: laravel::str::Uuid,
    /// Who approved it ("Claude Code for Ada Lovelace").
    pub approved_by: Option<String>,
    pub approved_at: String,
}

/// For a build's changed and added snapshots, and those that passed by matching an approval elsewhere, the newest
/// matching approval in another build of the suite (any branch, this one included), by snapshot id. Changes are always
/// the build's own rows.
///
/// # Errors
/// On a database error.
pub async fn approved_elsewhere(build_id: i64) -> laravel::Result<HashMap<i64, ApprovedElsewhere>> {
    let rows = db::query!(
        "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, bl.branch, b2.pr_number, b2.number, s2.pid AS other, \
           u.name AS approver, r.source, r.client_name, r.agent, r.token_name, bl.created_at \
         FROM snapshots s \
         JOIN builds b ON b.id = s.build_id \
         JOIN baselines bl ON bl.project_id = b.project_id AND bl.build_name = b.name AND bl.name = s.name \
           AND bl.platform = s.platform \
           AND bl.approval = 'review' AND bl.build_id <> b.id AND bl.snapshot_id IS NOT NULL \
         JOIN snapshots s2 ON s2.id = bl.snapshot_id AND s2.source_fingerprint = s.source_fingerprint \
           AND s.source_fingerprint <> '' \
         JOIN builds b2 ON b2.id = bl.build_id \
         LEFT JOIN users u ON u.id = bl.approved_by \
         LEFT JOIN reviews r ON r.id = bl.review_id \
         WHERE s.build_id = {build_id} AND (s.state IN ('changed', 'added') \
           OR EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.snapshot_id = s.id AND p.state = 'variant')) \
           AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s3 JOIN builds b3 ON b3.id = s3.build_id \
               JOIN reviews r3 ON r3.build_id = b3.id AND r3.action = 'reject' \
                 AND r3.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND b3.branch = bl.branch \
               AND s3.name = s.name AND s3.platform = s.platform \
               AND s3.source_fingerprint = s.source_fingerprint AND s3.review = 'rejected' \
               AND r3.created_at > bl.created_at) \
         ORDER BY s.id, bl.created_at DESC"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let at: laravel::time::Timestamp = r.try_get("created_at")?;
        let person: Option<String> = r.try_get("approver")?;
        let approved_by = match r.try_get::<Option<String>>("source")? {
            Some(source) => Some(super::reviews::by(
                &source,
                r.try_get::<Option<String>>("client_name")?.as_deref(),
                r.try_get::<Option<String>>("agent")?.as_deref(),
                r.try_get::<Option<String>>("token_name")?.as_deref(),
                person.as_deref(),
            )),
            None => person,
        };
        out.insert(
            r.try_get::<i64>("snapshot_id")?,
            ApprovedElsewhere {
                branch: r.try_get("branch")?,
                pr_number: r.try_get("pr_number")?,
                build: r.try_get("number")?,
                snapshot_id: r.try_get("other")?,
                approved_by,
                approved_at: at.to_string(),
            },
        );
    }
    Ok(out)
}

/// A pull request merged into a build's branch at its commit, and its builds of the same suite and environment that
/// stand for what it merged ([`merged_prs`]).
#[derive(Clone, Debug)]
pub struct MergedPr {
    pub head_branch: String,
    /// Its newest finished CI build at or before its head commit: the one the build names.
    pub build: Option<Build>,
    /// Its build at its head commit, when that hadn't finished (it was still receiving or processing).
    pub unfinished: Option<Build>,
    /// Its builds up to this id count: the head commit's, else those made before it merged.
    upto: i64,
    /// And only those after this id: a branch merged into this one before (a long-lived branch) merged what its builds
    /// said until then, so only its builds since count, not all of its history.
    after: i64,
}

/// The pull requests merged into a CI build's branch at its commit, newest merge first: none for any other build.
///
/// # Errors
/// On a database error.
pub async fn merged_prs(build: &Build) -> laravel::Result<Vec<MergedPr>> {
    if build.mode != "ci" {
        return Ok(Vec::new());
    }
    let (project_id, branch, sha, name, environment) = (
        build.project_id,
        build.branch.as_str(),
        build.commit_sha.as_str(),
        build.name.as_str(),
        build.environment.as_str(),
    );
    let merges = db::query!(
        "SELECT head_branch, head_sha, created_at FROM merges \
         WHERE project_id = {project_id} AND base_branch = {branch} AND merge_commit = {sha} \
         ORDER BY created_at DESC, head_branch"
    )
    .select()
    .await?;
    let mut out = Vec::new();
    for m in &merges {
        let head_branch: String = m.try_get("head_branch")?;
        let head_sha: Option<String> = m.try_get("head_sha")?;
        let merged_at: laravel::time::Timestamp = m.try_get("created_at")?;
        let head = head_branch.as_str();
        // Its build at its head commit, when there is one; else the builds made before the merge was recorded (a
        // later build of the branch is after the merge: a reused branch name, or a long-lived branch merged again).
        let at_head: Option<Build> = match head_sha.as_deref() {
            Some(head_sha) => {
                db::query!(
                    "SELECT * FROM builds WHERE project_id = {project_id} AND branch = {head} AND mode = 'ci' \
                       AND name = {name} AND environment = {environment} AND commit_sha = {head_sha} \
                       AND covered_by_build_id IS NULL ORDER BY id DESC LIMIT 1"
                )
                .select_one_as()
                .await?
            }
            None => None,
        };
        let (upto, unfinished) = match at_head {
            Some(b) if b.state == "completed" => (b.id, None),
            Some(b) => (b.id - 1, matches!(b.state.as_str(), "receiving" | "processing").then_some(b)),
            None => {
                let before: Option<i64> = db::query!(
                    "SELECT COALESCE(MAX(id), 0) FROM builds WHERE project_id = {project_id} AND branch = {head} \
                       AND mode = 'ci' AND name = {name} AND environment = {environment} AND created_at <= {merged_at}"
                )
                .scalar()
                .await?;
                (before.unwrap_or(0), None)
            }
        };
        // Its previous merge into this branch, if any: its builds before that merged then.
        let after: Option<i64> = db::query!(
            "SELECT COALESCE(MAX(b.id), 0) FROM builds b WHERE b.project_id = {project_id} AND b.branch = {head} \
               AND b.mode = 'ci' AND b.name = {name} AND b.environment = {environment} \
               AND b.created_at <= (SELECT MAX(p.created_at) FROM merges p WHERE p.project_id = {project_id} \
                 AND p.head_branch = {head} AND p.base_branch = {branch} AND p.created_at < {merged_at})"
        )
        .scalar()
        .await?;
        let after = after.unwrap_or(0);
        let pr_build: Option<Build> = db::query!(
            "SELECT * FROM builds WHERE project_id = {project_id} AND branch = {head} AND mode = 'ci' \
               AND name = {name} AND environment = {environment} AND state = 'completed' \
               AND covered_by_build_id IS NULL AND id <= {upto} AND id > {after} ORDER BY id DESC LIMIT 1"
        )
        .select_one_as()
        .await?;
        out.push(MergedPr { head_branch, build: pr_build, unfinished, upto, after });
    }
    Ok(out)
}

/// What a merged pull request last said of each snapshot, by name and platform: of its finished CI builds up to its
/// head commit (`pr`), the newest that knew the snapshot's content. That's one that sent it (changed, added, unchanged,
/// removed or failed), or matched its group or whole manifest with its baseline, or read its group from an earlier
/// build after comparing it; never one that carried it forward because CI skipped its jobs, which says nothing of it.
/// A row read from an earlier build comes as that build's view does: unchanged.
///
/// # Errors
/// On a database error.
pub async fn merged_snapshots(build: &Build, pr: &MergedPr) -> laravel::Result<HashMap<(String, String), Snapshot>> {
    let (project_id, head, name, environment, upto, after) =
        (build.project_id, pr.head_branch.as_str(), build.name.as_str(), build.environment.as_str(), pr.upto, pr.after);
    let found: Vec<Snapshot> = db::query!(
        "WITH pr AS (SELECT id, subset, manifest_same_as_build_id FROM builds \
           WHERE project_id = {project_id} AND branch = {head} AND mode = 'ci' AND name = {name} \
             AND environment = {environment} AND state = 'completed' AND covered_by_build_id IS NULL \
             AND id <= {upto} AND id > {after}) \
         SELECT DISTINCT ON (e.name, e.platform) e.* FROM effective_snapshots e JOIN pr ON pr.id = e.build_id \
         WHERE e.platform <> 'visualci' AND CASE \
           WHEN e.sourced THEN NOT EXISTS (SELECT 1 FROM build_groups g \
             WHERE g.build_id = pr.id AND g.key = e.group_key AND g.skipped) \
           ELSE NOT e.carried_forward OR NOT pr.subset OR pr.manifest_same_as_build_id IS NOT NULL \
             OR EXISTS (SELECT 1 FROM build_groups g WHERE g.build_id = pr.id AND g.key = e.group_key AND g.matched) \
           END \
         ORDER BY e.name, e.platform, e.build_id DESC"
    )
    .select_as()
    .await?;
    Ok(found.into_iter().map(|s| ((s.name.clone(), s.platform.clone()), s)).collect())
}
