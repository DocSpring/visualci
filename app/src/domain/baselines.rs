//! Per-snapshot baselines.
//!
//! A build compares each snapshot with its own baseline, worked out in two layers:
//!
//! 1. **The anchor**: the nearest ancestor commit's completed CI build of the same suite (else the default branch's
//!    latest approved one). Every build holds every snapshot (its own rows and the groups it reads from earlier builds,
//!    `effective_snapshots`), so the anchor knows each one's approved state at that commit: an approved change is its
//!    new version, an unapproved change is the version it was compared with, an unchanged snapshot is itself.
//! 2. **Approvals since**: every approved change is a row in `baselines` (the snapshot, or its removal) with the
//!    build, commit, branch, environment and mode it came from. Rows newer than the anchor are laid on top: CI
//!    approvals on the build's ancestry, and any approval on the build's own branch. A local approval counts on its
//!    own branch only, never through ancestry.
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

/// The anchor build: the nearest ancestor commit's completed CI build of this suite, else the default branch's latest
/// approved CI build.
///
/// # Errors
/// On a database error.
pub async fn anchor(build: &Build, project: &Project) -> laravel::Result<Option<Build>> {
    let commits = ancestry(build);
    let (project_id, name, id) = (build.project_id, build.name.as_str(), build.id);
    let candidates: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' \
           AND state = 'completed' AND id <> {id} AND commit_sha IN ({...commits}) ORDER BY id DESC"
    )
    .select_as()
    .await?;
    if let Some(best) = commits.iter().find_map(|c| candidates.iter().find(|b| &b.commit_sha == c)) {
        return Ok(Some(best.clone()));
    }
    let default_branch = project.default_branch.as_str();
    let fallback: Option<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND mode = 'ci' \
           AND state = 'completed' AND id <> {id} AND branch = {default_branch} \
           AND review_state IN ('approved', 'auto_approved') AND id < {id} ORDER BY id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    Ok(fallback)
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
    // Only builds on the resolving build's history count: its ancestors, its branch, the default branch.
    let ancestors: HashSet<String> = ancestry(for_build).into_iter().collect();
    let counts = |b: &Build| {
        ancestors.contains(&b.commit_sha) || b.branch == for_build.branch || b.branch == project.default_branch
    };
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
    let anchor = anchor(build, project).await?;
    let from_anchor = match &anchor {
        Some(a) => effective(a, build, project).await?,
        None => HashMap::new(),
    };
    let after = anchor.as_ref().map_or(0, |a| a.id);

    // Approvals newer than the anchor: CI ones on the ancestry, and any on this branch. A merged pull request's
    // approvals count only through their merge commit's place in this build's history. For local environments also
    // older ones, since the anchor (a CI build) doesn't carry their screenshots. Local approvals apply only to their
    // own branch; on the default branch only CI approvals count for other branches.
    let history = ancestry(build);
    let (project_id, build_name, id, branch, default_branch) =
        (build.project_id, build.name.as_str(), build.id, build.branch.as_str(), project.default_branch.as_str());
    let rows: Vec<Baseline> = db::query!(
        "SELECT * FROM baselines WHERE project_id = {project_id} AND build_name = {build_name} AND build_id <> {id} \
           AND ( \
             (build_id > {after} AND approval <> 'merged' \
               AND ((mode = 'ci' AND commit_sha IN ({...history})) OR branch = {branch})) \
             OR (approval = 'merged' AND commit_sha IN ({...history})) \
             OR (environment NOT IN ('', 'ci') AND (branch = {branch} OR (branch = {default_branch} AND mode = 'ci'))) \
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
    let rank = |r: &Baseline| (r.build_id > after || r.branch == build.branch || merged_and_new(r), r.id);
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

    // Last: a snapshot this build sent that has no baseline on its history takes the suite's latest current CI
    // approval of it from any branch. That's a squash-merged pull request's approval: its commits aren't ancestors of
    // the default branch's, but what it approved is what the default branch now has.
    let sent: Vec<(String, String, String)> = Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id) & Snapshot::carried_forward.eq(false))
        .get()
        .await?
        .into_iter()
        .filter(|s| !is_config_item(s))
        .map(|s| (s.name, s.platform, s.environment))
        .collect();
    let missing: Vec<&(String, String, String)> =
        sent.iter().filter(|(n, p, _)| !chosen.contains_key(&(n.clone(), p.clone()))).collect();
    if !missing.is_empty() {
        let mut names: Vec<String> = missing.iter().map(|(n, _, _)| n.clone()).collect();
        names.sort();
        names.dedup();
        let mut rows: Vec<Baseline> = Vec::new();
        for chunk in names.chunks(10_000) {
            let chunk = chunk.to_vec();
            let found: Vec<Baseline> = db::query!(
                "SELECT DISTINCT ON (name, platform, environment) * FROM baselines bl \
                 WHERE project_id = {project_id} AND build_name = {build_name} AND build_id <> {id} AND mode = 'ci' \
                   AND name IN ({...chunk}) \
                   AND NOT EXISTS (SELECT 1 FROM baselines b2 WHERE b2.project_id = bl.project_id \
                     AND b2.build_name = bl.build_name AND b2.name = bl.name AND b2.platform = bl.platform \
                     AND b2.environment = bl.environment AND b2.branch = bl.branch AND b2.id > bl.id) \
                 ORDER BY name, platform, environment, id DESC"
            )
            .select_as()
            .await?;
            rows.extend(found);
        }
        for (name, platform, environment) in missing {
            let order = search_order(environment);
            let row = order.iter().find_map(|env| {
                rows.iter().find(|r| &r.name == name && &r.platform == platform && &r.environment == env)
            });
            if let Some(r) = row.filter(|r| r.snapshot_id.is_some()) {
                chosen.insert((name.clone(), platform.clone()), (Some(r.clone()), r.snapshot_id));
            }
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
/// base branch's next build compares with what the pull request approved, even after a squash merge. Safe to call twice
/// for the same merge. Returns how many it recorded.
///
/// # Errors
/// On a database error.
pub async fn record_merge(
    project_id: i64,
    head_branch: &str,
    base_branch: &str,
    merge_commit: &str,
) -> laravel::Result<u64> {
    let done = db::query!(
        "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
           snapshot_id, approved_by, review_id, approval, mode, created_at) \
         SELECT project_id, build_name, name, platform, environment, {base_branch}, {merge_commit}, build_id, snapshot_id, \
           approved_by, review_id, 'merged', 'ci', now() \
         FROM (SELECT DISTINCT ON (build_name, name, platform, environment) * FROM baselines \
               WHERE project_id = {project_id} AND branch = {head_branch} AND mode = 'ci' \
               ORDER BY build_name, name, platform, environment, id DESC) latest \
         WHERE NOT EXISTS (SELECT 1 FROM baselines m WHERE m.project_id = {project_id} AND m.approval = 'merged' \
                           AND m.commit_sha = {merge_commit})"
    )
    .insert()
    .await?;
    Ok(done.rows_affected())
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
/// fingerprint), approved in a review on another branch. A hint for the reviewer: it approves nothing.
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
/// matching approval on another branch, by snapshot id. Changes are always the build's own rows.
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
           AND bl.approval = 'review' AND bl.branch <> b.branch AND bl.snapshot_id IS NOT NULL \
         JOIN snapshots s2 ON s2.id = bl.snapshot_id AND s2.source_fingerprint = s.source_fingerprint \
         JOIN builds b2 ON b2.id = bl.build_id \
         LEFT JOIN users u ON u.id = bl.approved_by \
         LEFT JOIN reviews r ON r.id = bl.review_id \
         WHERE s.build_id = {build_id} AND (s.state IN ('changed', 'added') \
           OR EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.snapshot_id = s.id AND p.state = 'variant')) \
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
