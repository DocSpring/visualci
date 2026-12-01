//! Per-snapshot baselines.
//!
//! Every approved change is a row: the snapshot (or its removal), with the build, commit, branch and environment it
//! came from and who approved it. A build finds each snapshot's baseline separately, so approving three of four
//! changes keeps those three approved in the next build.
//!
//! Lookup, for each snapshot name and platform: the snapshot's own environment first, then the environments it falls
//! back to; in each, the nearest ancestor commit's row, else the branch's latest, else the default branch's latest.
//! Documents and text are the same everywhere and keep one shared set (environment `""`); screenshots, made on the
//! client, keep a set per environment.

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

/// A resolved baseline: the row, and the snapshot it points to (`None` when the snapshot's removal was approved).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub row: Model,
    pub snapshot: Option<snapshots::Model>,
}

/// Find the baseline of every snapshot the build could compare against, keyed by (name, platform). Snapshots whose
/// removal was approved are left out.
///
/// # Errors
/// On a database error.
pub async fn resolve(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    project: &projects::Model,
) -> ModelResult<HashMap<(String, String), Resolved>> {
    let mut commits = vec![build.commit_sha.clone()];
    commits.extend(build.parent_commits.iter().cloned());
    let by_commit = Entity::find()
        .filter(baselines::Column::ProjectId.eq(build.project_id))
        .filter(baselines::Column::BuildName.eq(&build.name))
        .filter(baselines::Column::BuildId.ne(build.id))
        .filter(baselines::Column::CommitSha.is_in(commits.clone()))
        .all(db)
        .await?;
    // The latest row per snapshot, environment and branch, on this branch and the default branch.
    let branches = vec![build.branch.clone(), project.default_branch.clone()];
    let by_branch = Entity::find()
        .from_raw_sql(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT DISTINCT ON (name, platform, environment, branch) * FROM baselines \
         WHERE project_id = $1 AND build_name = $2 AND build_id <> $3 AND branch = ANY($4) \
         ORDER BY name, platform, environment, branch, id DESC",
            [build.project_id.into(), build.name.clone().into(), build.id.into(), branches.into()],
        ))
        .all(db)
        .await?;

    let rank: HashMap<&str, usize> = commits.iter().enumerate().map(|(i, c)| (c.as_str(), i)).rev().collect();
    let mut names: HashMap<(String, String), Vec<&Model>> = HashMap::new();
    for row in by_commit.iter().chain(&by_branch) {
        names.entry((row.name.clone(), row.platform.clone())).or_default().push(row);
    }

    let mut chosen: HashMap<(String, String), Model> = HashMap::new();
    for (key, rows) in names {
        // Documents and text have rows in the shared set; screenshots in their environments.
        let order = if rows.iter().any(|r| r.environment == SHARED) {
            search_order(SHARED)
        } else {
            search_order(&build.environment)
        };
        let pick = order.iter().find_map(|env| {
            let in_env: Vec<&&Model> = rows.iter().filter(|r| &r.environment == env).collect();
            let nearest = in_env
                .iter()
                .filter_map(|r| rank.get(r.commit_sha.as_str()).map(|i| (*i, r)))
                .min_by_key(|(i, r)| (*i, std::cmp::Reverse(r.id)))
                .map(|(_, r)| (**r).clone());
            let latest_on =
                |branch: &str| in_env.iter().filter(|r| r.branch == branch).max_by_key(|r| r.id).map(|r| (**r).clone());
            nearest.or_else(|| latest_on(&build.branch)).or_else(|| latest_on(&project.default_branch))
        });
        if let Some(row) = pick {
            chosen.insert(key, row);
        }
    }

    let ids: Vec<i64> = chosen.values().filter_map(|r| r.snapshot_id).collect();
    let mut snapshots: HashMap<i64, snapshots::Model> = HashMap::new();
    for chunk in ids.chunks(1000) {
        for s in
            snapshots::Entity::find().filter(snapshots::snapshots::Column::Id.is_in(chunk.to_vec())).all(db).await?
        {
            snapshots.insert(s.id, s);
        }
    }
    Ok(chosen
        .into_iter()
        .filter_map(|(key, row)| {
            let snapshot = row.snapshot_id.and_then(|id| snapshots.remove(&id));
            // A removal ends the lookup: the snapshot isn't expected any more.
            snapshot.is_some().then_some((key, Resolved { row, snapshot }))
        })
        .collect())
}

/// Record approved snapshots as baselines: changed and added ones as themselves, removed ones as their removal.
/// Unchanged snapshots already match a baseline and aren't recorded again.
///
/// # Errors
/// On a database error.
pub async fn record(
    db: &impl ConnectionTrait,
    build: &builds::Model,
    approved: &[&snapshots::Model],
    approved_by: Option<i64>,
    approval: &str,
) -> ModelResult<()> {
    let rows: Vec<ActiveModel> = approved
        .iter()
        .filter(|s| matches!(s.state.as_str(), "changed" | "added" | "removed") && !s.is_config_item())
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
            approval: Set(approval.to_string()),
            ..Default::default()
        })
        .collect();
    for chunk in rows.chunks(1000) {
        Entity::insert_many(chunk.to_vec()).exec_without_returning(db).await?;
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
