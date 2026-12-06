//! "This PR vs base": everything a pull request (or branch) changes, across all of its builds, against the baseline
//! it forked from. A per-build diff loses things: a snapshot removed and approved in build 2 looks unchanged by build 5,
//! because build 5 compares with build 2's approvals. Here the base is fixed (what the PR's first build of each suite
//! compared with) and the head is the newest build, so in-PR approvals don't hide anything, and the answer stays the
//! same after the merge.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;

use super::baselines;
use super::snapshots::CONFIG_PLATFORM;
use crate::models::{Build, Project, Snapshot};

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

/// How many baselines back [`same_as_base`] looks.
const MAX_HOPS: usize = 50;

/// The heads whose files differ from the base's but that compare the same as it: the newest build found each the same
/// as its baseline, and that baseline the same as its own, and so on back to the base's version (a pixel or two within
/// the threshold, which a build doesn't count as a change). A chain that reaches a version some build found changed is
/// a change the pull request makes, approved or not.
async fn same_as_base(
    base: &HashMap<(String, String), Snapshot>,
    head: &HashMap<(String, String), Snapshot>,
) -> laravel::Result<HashSet<(String, String)>> {
    let same_state = |s: &Snapshot| matches!(s.state.as_str(), "unchanged" | "ignored");
    let mut same = HashSet::new();
    // Each such head's key and the baseline it was compared with.
    let mut next: Vec<((String, String), i64)> = head
        .iter()
        .filter(|(k, h)| same_state(h) && base.get(*k).is_some_and(|b| b.source_fingerprint != h.source_fingerprint))
        .filter_map(|(k, h)| h.base_snapshot_id.map(|id| (k.clone(), id)))
        .collect();
    for _ in 0..MAX_HOPS {
        if next.is_empty() {
            break;
        }
        let mut found: HashMap<i64, Snapshot> = HashMap::new();
        let ids: Vec<i64> = next.iter().map(|(_, id)| *id).collect();
        for chunk in ids.chunks(10_000) {
            for s in Snapshot::query().filter(Snapshot::id.is_in(chunk.to_vec())).get().await? {
                found.insert(s.id, s);
            }
        }
        let mut further = Vec::new();
        for (key, id) in next {
            let (Some(b), Some(s)) = (base.get(&key), found.get(&id)) else { continue };
            if s.id == b.id || s.source_fingerprint == b.source_fingerprint {
                same.insert(key);
            } else if same_state(s)
                && let Some(up) = s.base_snapshot_id
            {
                further.push((key, up));
            }
        }
        next = further;
    }
    Ok(same)
}

/// The changeset of a pull request or branch, one entry per suite (build name), suites by name. Empty when it has
/// no CI builds.
///
/// # Errors
/// On a database error.
pub async fn changeset(project: &Project, target: &Target) -> laravel::Result<Vec<Suite>> {
    let project_id = project.id;
    let all: Vec<Build> =
        match target {
            Target::Pr(n) => db::query!(
                "SELECT * FROM builds WHERE project_id = {project_id} AND mode = 'ci' AND pr_number = {n} ORDER BY id"
            )
            .select_as()
            .await?,
            Target::Branch(b) => {
                db::query!(
                    "SELECT * FROM builds WHERE project_id = {project_id} AND mode = 'ci' AND branch = {b} ORDER BY id"
                )
                .select_as()
                .await?
            }
        };
    let mut by_suite: BTreeMap<String, Vec<Build>> = BTreeMap::new();
    for b in all {
        by_suite.entry(b.name.clone()).or_default().push(b);
    }
    let mut out = Vec::new();
    for (name, list) in by_suite {
        let (Some(first), Some(head)) = (list.first(), list.last()) else { continue };
        // The base: what the first build compared each snapshot with, at the fork point.
        let (base, anchor) = baselines::resolve(first, project).await?;
        let base: HashMap<(String, String), Snapshot> = base
            .into_iter()
            .filter(|(_, r)| r.snapshot.platform != CONFIG_PLATFORM)
            .map(|(k, r)| (k, r.snapshot))
            .collect();
        let all_head = super::snapshots::of_build(head.id).await?;
        let head_snaps: HashMap<(String, String), Snapshot> = all_head
            .iter()
            .filter(|&s| s.platform != CONFIG_PLATFORM && s.state != "removed")
            .cloned()
            .map(|s| ((s.name.clone(), s.platform.clone()), s))
            .collect();
        // Review state: the newest build's verdict, or "approved" when an earlier build of the PR approved it (the
        // newest then shows it unchanged against that approval).
        let review_of = |s: Option<&Snapshot>, head_removed: Option<&Snapshot>| -> &'static str {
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
        let head_removed: HashMap<(String, String), Snapshot> = all_head
            .into_iter()
            .filter(|s| s.state == "removed")
            .map(|s| ((s.name.clone(), s.platform.clone()), s))
            .collect();
        let same_as_base = same_as_base(&base, &head_snaps).await?;
        let mut keys: Vec<(String, String)> = base.keys().chain(head_snaps.keys()).cloned().collect();
        keys.sort();
        keys.dedup();
        let mut entries = Vec::new();
        for key in keys {
            let change = match (base.get(&key), head_snaps.get(&key)) {
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                (Some(b), Some(h)) if b.source_fingerprint != h.source_fingerprint && !same_as_base.contains(&key) => {
                    "changed"
                }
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
