//! "This PR vs base": everything a pull request (or branch) changes, across all of its builds, against the baseline
//! it forked from. A per-build diff loses things: a snapshot removed and approved in build 2 looks unchanged by build 5,
//! because build 5 compares with build 2's approvals. Here the base is fixed (what the PR's first build of each suite
//! compared with) and the head is the newest build, so in-PR approvals don't hide anything, and the answer stays the
//! same after the merge.

use std::collections::{BTreeMap, HashMap};

use loco_rs::prelude::*;

use super::{
    _entities::{builds as build_entity, projects},
    baselines, builds, snapshots,
};

/// One snapshot the pull request adds, changes or removes.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub platform: String,
    /// `added`, `changed` or `removed`.
    pub change: &'static str,
    /// Where review stands for it in the newest build: `approved` (there or in an earlier build of the PR), `pending`,
    /// `rejected`, or `failed`.
    pub review: &'static str,
}

/// One suite's changeset.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Suite {
    pub name: String,
    /// The default branch's build the PR forked from, if it had one.
    pub base_build: Option<i32>,
    /// The PR's first and newest builds of the suite.
    pub first_build: i32,
    pub head_build: i32,
    pub builds: usize,
    pub entries: Vec<Entry>,
}

impl Suite {
    #[must_use]
    pub fn count(&self, change: &str) -> usize {
        self.entries.iter().filter(|e| e.change == change).count()
    }
}

/// What a pull request is: its number, or a branch.
#[derive(Debug, Clone)]
pub enum Target {
    Pr(i32),
    Branch(String),
}

/// The changeset of a pull request or branch, one entry per suite (build name), suites by name. Empty when it has
/// no CI builds.
///
/// # Errors
/// On a database error.
pub async fn changeset(db: &DatabaseConnection, project: &projects::Model, target: &Target) -> ModelResult<Vec<Suite>> {
    use build_entity::Column as B;
    let mut q = build_entity::Entity::find().filter(B::ProjectId.eq(project.id)).filter(B::Mode.eq("ci"));
    q = match target {
        Target::Pr(n) => q.filter(B::PrNumber.eq(*n)),
        Target::Branch(b) => q.filter(B::Branch.eq(b.as_str())),
    };
    let all = q.order_by_asc(B::Id).all(db).await?;
    let mut by_suite: BTreeMap<String, Vec<builds::Model>> = BTreeMap::new();
    for b in all {
        by_suite.entry(b.name.clone()).or_default().push(b);
    }
    let mut out = Vec::new();
    for (name, list) in by_suite {
        let (Some(first), Some(head)) = (list.first(), list.last()) else { continue };
        // The base: what the first build compared each snapshot with, at the fork point.
        let (base, anchor) = baselines::resolve(db, first, project).await?;
        let base: HashMap<(String, String), snapshots::Model> = base
            .into_iter()
            .filter(|(_, r)| r.snapshot.platform != snapshots::CONFIG_PLATFORM)
            .map(|(k, r)| (k, r.snapshot))
            .collect();
        let head_snaps: HashMap<(String, String), snapshots::Model> = snapshots::Model::for_build(db, head.id)
            .await?
            .into_iter()
            .filter(|s| s.platform != snapshots::CONFIG_PLATFORM && s.state != "removed")
            .map(|s| ((s.name.clone(), s.platform.clone()), s))
            .collect();
        // Review state: the newest build's verdict, or "approved" when an earlier build of the PR approved it (the
        // newest then shows it unchanged against that approval).
        let review_of = |s: Option<&snapshots::Model>, head_removed: Option<&snapshots::Model>| -> &'static str {
            let s = s.or(head_removed);
            match s {
                Some(s) if s.state == "failed" => "failed",
                Some(s) if s.review.as_deref() == Some("rejected") || head.review_state == "rejected" => "rejected",
                Some(s) if s.state == "unchanged" => "approved",
                Some(s)
                    if s.review.as_deref() == Some("approved")
                        || matches!(head.review_state.as_str(), "approved" | "auto_approved") =>
                {
                    "approved"
                }
                Some(_) => "pending",
                // Gone from the newest build without being reported removed there: removed and approved earlier.
                None => "approved",
            }
        };
        let head_removed: HashMap<(String, String), snapshots::Model> = snapshots::Model::for_build(db, head.id)
            .await?
            .into_iter()
            .filter(|s| s.state == "removed")
            .map(|s| ((s.name.clone(), s.platform.clone()), s))
            .collect();
        let mut keys: Vec<(String, String)> = base.keys().chain(head_snaps.keys()).cloned().collect();
        keys.sort();
        keys.dedup();
        let mut entries = Vec::new();
        for key in keys {
            let change = match (base.get(&key), head_snaps.get(&key)) {
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                (Some(b), Some(h)) if b.source_fingerprint != h.source_fingerprint => "changed",
                _ => continue,
            };
            entries.push(Entry {
                name: key.0.clone(),
                platform: key.1.clone(),
                change,
                review: review_of(head_snaps.get(&key), head_removed.get(&key)),
            });
        }
        out.push(Suite {
            name,
            base_build: anchor.map(|a| a.number),
            first_build: first.number,
            head_build: head.number,
            builds: list.len(),
            entries,
        });
    }
    Ok(out)
}

/// The changeset as JSON, for the web app and MCP.
#[must_use]
pub fn json(suites: &[Suite]) -> serde_json::Value {
    serde_json::json!({
        "suites": suites.iter().map(|s| serde_json::json!({
            "name": s.name, "base_build": s.base_build, "first_build": s.first_build, "head_build": s.head_build,
            "builds": s.builds,
            "counts": { "added": s.count("added"), "changed": s.count("changed"), "removed": s.count("removed") },
            "pending": s.entries.iter().filter(|e| e.review == "pending").count(),
            "entries": s.entries,
        })).collect::<Vec<_>>(),
    })
}
