//! Per-snapshot baselines.
//!
//! A build compares each snapshot with its own baseline, worked out in two layers:
//!
//! 1. **The anchor**: the nearest ancestor commit's completed CI build of the same suite (else the default branch's
//!    latest approved one). Every build records every snapshot, so the anchor knows each one's approved state at that
//!    commit: an approved change is its new version, an unapproved change is the version it was compared with, an
//!    unchanged snapshot is itself.
//! 2. **Approvals since**: every approved change is a row here (the snapshot, or its removal) with the build, commit,
//!    branch, environment and mode it came from. Rows newer than the anchor are laid on top: CI approvals on the
//!    build's ancestry, and any approval on the build's own branch. So approving three of four changes keeps those
//!    three in the next build, and a local approval counts on its own branch only, never through ancestry.
//!
//! Documents and text are the same everywhere and keep one shared set (environment `""`). Screenshots keep a set per
//! environment: CI's comes from the anchor and CI approvals; a laptop's (`local-mac`, `local-linux`) from its own
//! approvals on the branch (or CI approvals on the default branch), falling back to the closest environment's.

use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

pub use super::_entities::baselines::{self, ActiveModel, Entity, Model};
use super::{builds, projects, snapshots};

/// The environment of the shared set (documents and text).
pub const SHARED: &str = "";

/// The environments the CLI detects.
pub const KNOWN: &[&str] = &["ci", "local-mac", "local-linux"];

/// Whether an environment name is acceptable: lowercase letters, digits and dashes, at most 40.
pub fn valid_environment(env: &str) -> bool {
    !env.is_empty()
        && env.len() <= 40
        && env.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !env.starts_with('-')
}

/// A snapshot's environment: the build's for screenshots, the shared set for documents and text.
pub fn environment_for(kind: &str, build_environment: &str) -> String {
    if kind == "image" { build_environment.to_string() } else { SHARED.to_string() }
}

/// The environments a screenshot's baseline is looked for in, in order: its own, then the closest others.
pub fn search_order(environment: &str) -> Vec<String> {
    let rest: &[&str] = match environment {
        SHARED => return vec![SHARED.to_string()],
        "local-linux" => &["ci", "local-mac"],
        "local-mac" => &["ci", "local-linux"],
        "ci" => &["local-linux", "local-mac"],
        _ => &["ci", "local-linux", "local-mac"],
    };
    std::iter::once(environment).chain(rest.iter().copied()).map(str::to_string).collect()
}

/// A snapshot's baseline: the snapshot to compare with, and the approval row it came from (`None` when it came from
/// the anchor build).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub row: Option<Model>,
    pub snapshot: snapshots::Model,
}

/// The anchor build: the nearest ancestor commit's completed CI build of this suite, else the default branch's
/// latest approved CI build.
///
/// # Errors
/// On a database error.
pub async fn anchor(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    project: &projects::Model,
) -> ModelResult<Option<builds::Model>> {
    use builds::builds::Column as B;
    let completed = || {
        builds::Entity::find()
            .filter(B::ProjectId.eq(build.project_id))
            .filter(B::Name.eq(&build.name))
            .filter(B::Mode.eq("ci"))
            .filter(B::State.eq("completed"))
            .filter(B::Id.ne(build.id))
    };
    let commits = ancestry(build);
    let candidates = completed().filter(B::CommitSha.is_in(commits.clone())).order_by_desc(B::Id).all(db).await?;
    if let Some(best) = commits.iter().find_map(|c| candidates.iter().find(|b| &b.commit_sha == c)) {
        return Ok(Some(best.clone()));
    }
    Ok(completed()
        .filter(B::Branch.eq(&project.default_branch))
        .filter(B::ReviewState.is_in(["approved", "auto_approved"]))
        .filter(B::Id.lt(build.id))
        .order_by_desc(B::Id)
        .one(db)
        .await?)
}

fn ancestry(build: &builds::Model) -> Vec<String> {
    let mut commits = vec![build.commit_sha.clone()];
    commits.extend(build.parent_commits.iter().cloned());
    commits
}

/// What a build says about one snapshot's approved state.
enum Said {
    /// This version is the approved one.
    Is(Box<snapshots::Model>),
    /// Its removal was approved: it isn't expected any more.
    Removed,
    /// Nothing approved here: it was added and not approved. Its approved state is whatever this build was compared
    /// against, so look in the build's own base.
    LookFurther,
}

/// Each snapshot's approved state in the anchor build, keyed by (name, platform). An unapproved addition in a pending
/// build says nothing, so those snapshots are looked up in the anchor's own base build, and so on back: a chain of
/// unreviewed builds never hides an older approval. Left out when its removal was approved, or when nothing back
/// there ever approved it.
async fn effective(
    db: &impl ConnectionTrait,
    anchor: &builds::Model,
    for_build: &builds::Model,
    project: &projects::Model,
) -> ModelResult<HashMap<(String, String), snapshots::Model>> {
    // Only builds on the resolving build's history count: its ancestors, its branch, the default branch. A base an
    // older version recorded on another branch (a test build) isn't followed.
    let ancestors: std::collections::HashSet<String> = ancestry(for_build).into_iter().collect();
    let counts = |b: &builds::Model| {
        ancestors.contains(&b.commit_sha) || b.branch == for_build.branch || b.branch == project.default_branch
    };
    let mut out = HashMap::new();
    let mut pending: Option<std::collections::HashSet<(String, String)>> = None;
    let mut seen = std::collections::HashSet::new();
    let mut build = anchor.clone();
    for _ in 0..50 {
        if !seen.insert(build.id) {
            break;
        }
        let mut still = std::collections::HashSet::new();
        for (key, said) in effective_one(db, &build).await? {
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
        let Ok(base) = builds::Model::find_by_id(db, base_id).await else { break };
        if !counts(&base) {
            break;
        }
        build = base;
        pending = Some(still);
    }
    Ok(out)
}

/// What one build says about each of its snapshots.
async fn effective_one(db: &impl ConnectionTrait, build: &builds::Model) -> ModelResult<Vec<((String, String), Said)>> {
    use snapshots::snapshots::Column as S;
    let all_approved = matches!(build.review_state.as_str(), "approved" | "auto_approved");
    let list = snapshots::Entity::find()
        .filter(S::BuildId.eq(build.id))
        .filter(S::Platform.ne(snapshots::CONFIG_PLATFORM))
        .all(db)
        .await?;
    let approved = |s: &snapshots::Model| all_approved || s.review.as_deref() == Some("approved");
    // Unapproved changes (and failures) stand for the version they were compared with.
    let stands_for_base = |s: &snapshots::Model| {
        (matches!(s.state.as_str(), "changed" | "removed") && !approved(s)) || s.state == "failed"
    };
    let base_ids: Vec<i64> = list.iter().filter(|s| stands_for_base(s)).filter_map(|s| s.base_snapshot_id).collect();
    let bases = load(db, &base_ids).await?;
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

async fn load(db: &impl ConnectionTrait, ids: &[i64]) -> ModelResult<HashMap<i64, snapshots::Model>> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(1000) {
        let found =
            snapshots::Entity::find().filter(snapshots::snapshots::Column::Id.is_in(chunk.to_vec())).all(db).await?;
        out.extend(found.into_iter().map(|s| (s.id, s)));
    }
    Ok(out)
}

/// Find the baseline of every snapshot the build could compare against, keyed by (name, platform), and the anchor
/// build. Snapshots whose removal was approved are left out.
///
/// # Errors
/// On a database error.
pub async fn resolve(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    project: &projects::Model,
) -> ModelResult<(HashMap<(String, String), Resolved>, Option<builds::Model>)> {
    let anchor = anchor(db, build, project).await?;
    let from_anchor = match &anchor {
        Some(a) => effective(db, a, build, project).await?,
        None => HashMap::new(),
    };
    let after = anchor.as_ref().map_or(0, |a| a.id);

    // Approvals newer than the anchor: CI ones on the ancestry, and any on this branch. A merged pull request's
    // approvals (`record_merge`) count only through their merge commit's place in this build's history: on the base
    // branch they'd otherwise reach builds of commits from before the merge, which then show the merge's new snapshots
    // as removed (sc-8806: main's #122, built late, showed PR 25's slider screenshots removed). For local environments also
    // older ones, since the anchor (a CI build) doesn't carry their screenshots. Local approvals apply only to their
    // own branch; on the default branch only CI approvals count for other branches.
    let rows = Entity::find()
        .from_raw_sql(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT * FROM baselines WHERE project_id = $1 AND build_name = $2 AND build_id <> $3 AND ( \
               (build_id > $4 AND approval <> 'merged' AND ((mode = 'ci' AND commit_sha = ANY($5)) OR branch = $6)) \
               OR (approval = 'merged' AND commit_sha = ANY($5)) \
               OR (environment NOT IN ('', 'ci') AND (branch = $6 OR (branch = $7 AND mode = 'ci'))) \
             ) ORDER BY id",
            [
                build.project_id.into(),
                build.name.clone().into(),
                build.id.into(),
                after.into(),
                ancestry(build).into(),
                build.branch.clone().into(),
                project.default_branch.clone().into(),
            ],
        ))
        .all(db)
        .await?;

    // A merged pull request's approvals (`record_merge`) count until the anchor is at or past the merge: then the
    // anchor carries them, and a later approval must win.
    let anchor_history: std::collections::HashSet<String> =
        anchor.as_ref().map(ancestry).unwrap_or_default().into_iter().collect();
    let merged_and_new = |r: &Model| r.approval == "merged" && !anchor_history.contains(&r.commit_sha);
    let rows: Vec<Model> = rows.into_iter().filter(|r| r.approval != "merged" || merged_and_new(r)).collect();

    // The latest row per (name, platform, environment); rows newer than the anchor or on this branch win over older
    // default-branch ones.
    let mut latest: HashMap<(String, String, String), Model> = HashMap::new();
    let rank = |r: &Model| (r.build_id > after || r.branch == build.branch || merged_and_new(r), r.id);
    // Between two merged pull requests' approvals, the nearer merge in this build's history wins (it was merged
    // later on this line), whatever order the webhooks arrived in.
    let history = ancestry(build);
    let nearness = |r: &Model| history.iter().position(|c| c == &r.commit_sha).unwrap_or(usize::MAX);
    let better = |new: &Model, old: &Model| {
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

    let mut chosen: HashMap<(String, String), (Option<Model>, Option<i64>)> = HashMap::new();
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
    // approval of it from any branch. That's a squash-merged pull request's approval: its commits aren't ancestors
    // of the default branch's, but what it approved is what the default branch now has.
    let sent: Vec<(String, String, String)> = snapshots::Entity::find()
        .filter(snapshots::snapshots::Column::BuildId.eq(build.id))
        .filter(snapshots::snapshots::Column::CarriedForward.eq(false))
        .all(db)
        .await?
        .into_iter()
        .filter(|s| !s.is_config_item())
        .map(|s| (s.name, s.platform, s.environment))
        .collect();
    let missing: Vec<&(String, String, String)> =
        sent.iter().filter(|(n, p, _)| !chosen.contains_key(&(n.clone(), p.clone()))).collect();
    if !missing.is_empty() {
        let names: Vec<String> = missing.iter().map(|(n, _, _)| n.clone()).collect();
        let rows = Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT DISTINCT ON (name, platform, environment) * FROM baselines bl \
                 WHERE project_id = $1 AND build_name = $2 AND build_id <> $3 AND mode = 'ci' AND name = ANY($4) \
                   AND NOT EXISTS (SELECT 1 FROM baselines b2 WHERE b2.project_id = bl.project_id \
                     AND b2.build_name = bl.build_name AND b2.name = bl.name AND b2.platform = bl.platform \
                     AND b2.environment = bl.environment AND b2.branch = bl.branch AND b2.id > bl.id) \
                 ORDER BY name, platform, environment, id DESC",
                [build.project_id.into(), build.name.clone().into(), build.id.into(), names.into()],
            ))
            .all(db)
            .await?;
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
    let mut snapshots = load(db, &ids).await?;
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

/// For baseline rows that came from local approvals: "approved locally by nathan on macbook (local-mac)", by row id.
///
/// # Errors
/// On a database error.
pub async fn local_notes(db: &impl ConnectionTrait, ids: &[i64]) -> ModelResult<HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT bl.id, b.environment, b.environment_info->>'user' AS who, b.environment_info->>'machine' AS machine \
             FROM baselines bl JOIN builds b ON b.id = bl.build_id WHERE bl.id = ANY($1) AND bl.mode = 'local'",
            [ids.to_vec().into()],
        ))
        .await?;
    let mut out = HashMap::new();
    for r in rows {
        let id: i64 = r.try_get("", "id")?;
        let env: String = r.try_get("", "environment")?;
        let who: Option<String> = r.try_get("", "who").ok().flatten();
        let machine: Option<String> = r.try_get("", "machine").ok().flatten();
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

/// Whether a build's working tree had uncommitted changes (local builds only).
fn dirty(build: &builds::Model) -> bool {
    build.mode == "local" && build.environment_info.get("dirty").and_then(serde_json::Value::as_bool) == Some(true)
}

/// Record approved snapshots as baselines: changed and added ones as themselves, removed ones as their removal.
/// Unchanged snapshots already match a baseline and aren't recorded again. Returns how many were left out: a local
/// build with uncommitted changes can only approve its own environment's screenshots, never the shared set or CI's.
///
/// # Errors
/// On a database error.
pub async fn record(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    approved: &[&snapshots::Model],
    approved_by: Option<i64>,
    review_id: Option<i64>,
    approval: &str,
) -> ModelResult<usize> {
    let changes: Vec<&snapshots::Model> = approved
        .iter()
        .copied()
        .filter(|s| matches!(s.state.as_str(), "changed" | "added" | "removed") && !s.is_config_item())
        .collect();
    let allowed = |s: &snapshots::Model| !dirty(build) || (s.environment != SHARED && s.environment != "ci");
    let rows: Vec<ActiveModel> = changes
        .iter()
        .filter(|s| allowed(s))
        .map(|s| ActiveModel {
            project_id: Set(build.project_id),
            build_name: Set(build.name.clone()),
            name: Set(s.name.clone()),
            platform: Set(s.platform.clone()),
            environment: Set(s.environment.clone()),
            branch: Set(build.branch.clone()),
            commit_sha: Set(build.commit_sha.clone()),
            build_id: Set(build.id),
            snapshot_id: Set((s.state != "removed").then_some(s.id)),
            approved_by: Set(approved_by),
            review_id: Set(review_id),
            approval: Set(approval.to_string()),
            mode: Set(build.mode.clone()),
            ..Default::default()
        })
        .collect();
    let skipped = changes.len() - rows.len();
    for chunk in rows.chunks(1000) {
        Entity::insert_many(chunk.to_vec()).exec_without_returning(db).await?;
    }
    Ok(skipped)
}

/// A pull request was merged: its branch's current CI approvals become the base branch's at the merge commit, so the
/// base branch's next build compares with what the pull request approved, even when the merge was a squash and the
/// pull request's commits aren't its ancestors. Safe to call twice for the same merge. Returns how many it recorded.
///
/// # Errors
/// On a database error.
pub async fn record_merge(
    db: &impl ConnectionTrait,
    project_id: i64,
    head_branch: &str,
    base_branch: &str,
    merge_commit: &str,
) -> ModelResult<u64> {
    let done = db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
               snapshot_id, approved_by, review_id, approval, mode, created_at) \
             SELECT project_id, build_name, name, platform, environment, $3, $4, build_id, snapshot_id, approved_by, review_id, \
               'merged', 'ci', now() \
             FROM (SELECT DISTINCT ON (build_name, name, platform, environment) * FROM baselines \
                   WHERE project_id = $1 AND branch = $2 AND mode = 'ci' \
                   ORDER BY build_name, name, platform, environment, id DESC) latest \
             WHERE NOT EXISTS (SELECT 1 FROM baselines m WHERE m.project_id = $1 AND m.approval = 'merged' \
                               AND m.commit_sha = $4)",
            [project_id.into(), head_branch.into(), base_branch.into(), merge_commit.into()],
        ))
        .await?;
    Ok(done.rows_affected())
}

/// Withdraw the baselines a build's approval of these snapshots made: they were rejected after all.
///
/// # Errors
/// On a database error.
pub async fn withdraw(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    rejected: &[&snapshots::Model],
) -> ModelResult<()> {
    for s in rejected {
        Entity::delete_many()
            .filter(baselines::Column::BuildId.eq(build.id))
            .filter(baselines::Column::Name.eq(&s.name))
            .filter(baselines::Column::Platform.eq(&s.platform))
            .exec(db)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshots_fall_back_to_the_closest_environment() {
        assert_eq!(search_order("local-linux"), ["local-linux", "ci", "local-mac"]);
        assert_eq!(search_order("ci"), ["ci", "local-linux", "local-mac"]);
        assert_eq!(search_order(SHARED), [SHARED]);
        assert_eq!(environment_for("image", "local-mac"), "local-mac");
        assert_eq!(environment_for("document", "local-mac"), SHARED);
        assert!(valid_environment("local-windows"));
        assert!(!valid_environment("Local Mac"));
        assert!(!valid_environment(""));
    }
}

/// Where a snapshot's new version was already approved: the same name and platform, the same content (its
/// fingerprint), approved in a review on another branch. For a changed or added snapshot it's a hint for the reviewer
/// (it approves nothing); for one that passed because a page matched an approval elsewhere (a `variant` page, as after
/// a squash-merged pull request), it says where that approval was.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ApprovedElsewhere {
    pub branch: String,
    pub pr_number: Option<i32>,
    /// The build it was approved in, and the snapshot there.
    pub build: i32,
    pub snapshot_id: Uuid,
    /// Who approved it, as [`super::reviews::by`] says it: "Claude Code for Ada Lovelace".
    pub approved_by: Option<String>,
    pub approved_at: String,
}

/// For a build's changed and added snapshots, and those that passed by matching an approval elsewhere, the newest
/// matching approval on another branch, by snapshot id.
///
/// # Errors
/// On a database error.
pub async fn approved_elsewhere(
    db: &impl ConnectionTrait,
    build_id: i64,
) -> ModelResult<HashMap<i64, ApprovedElsewhere>> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, bl.branch, b2.pr_number, b2.number, s2.pid AS other, \
               u.name AS approver, r.source, r.client_name, r.agent, r.token_name, bl.created_at \
             FROM snapshots s \
             JOIN builds b ON b.id = s.build_id \
             JOIN baselines bl ON bl.project_id = b.project_id AND bl.name = s.name AND bl.platform = s.platform \
               AND bl.approval = 'review' AND bl.branch <> b.branch AND bl.snapshot_id IS NOT NULL \
             JOIN snapshots s2 ON s2.id = bl.snapshot_id AND s2.source_fingerprint = s.source_fingerprint \
             JOIN builds b2 ON b2.id = bl.build_id \
             LEFT JOIN users u ON u.id = bl.approved_by \
             LEFT JOIN reviews r ON r.id = bl.review_id \
             WHERE s.build_id = $1 AND (s.state IN ('changed', 'added') \
               OR EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.snapshot_id = s.id AND p.state = 'variant')) \
             ORDER BY s.id, bl.created_at DESC",
            [build_id.into()],
        ))
        .await?;
    let mut out = HashMap::new();
    for r in rows {
        let at: DateTimeWithTimeZone = r.try_get("", "created_at")?;
        out.insert(
            r.try_get::<i64>("", "snapshot_id")?,
            ApprovedElsewhere {
                branch: r.try_get("", "branch")?,
                pr_number: r.try_get("", "pr_number")?,
                build: r.try_get("", "number")?,
                snapshot_id: r.try_get("", "other")?,
                approved_by: {
                    let person: Option<String> = r.try_get("", "approver")?;
                    match r.try_get::<Option<String>>("", "source")? {
                        Some(source) => Some(super::reviews::by(
                            &source,
                            r.try_get::<Option<String>>("", "client_name")?.as_deref(),
                            r.try_get::<Option<String>>("", "agent")?.as_deref(),
                            r.try_get::<Option<String>>("", "token_name")?.as_deref(),
                            person.as_deref(),
                        )),
                        None => person,
                    }
                },
                approved_at: at.to_rfc3339(),
            },
        );
    }
    Ok(out)
}
