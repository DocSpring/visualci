//! "This PR vs base": everything a pull request (or branch) changes, across all of its builds, against its base
//! branch. A per-build diff loses things: a snapshot removed and approved in build 2 looks unchanged by build 5,
//! because build 5 compares with build 2's approvals. Here the base is the base branch as at the newest build's commit,
//! nothing of the pull request's own approvals in it ([`baselines::resolve_base_side`]), and the head is the newest
//! build, so in-PR approvals don't hide anything, the base branch's changes it merged in or rebased onto aren't
//! counted as its own (sc-10572), and the answer stays the same after the merge.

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
    /// The base branch's build the changeset compares with (as at the newest build's commit), if it had one.
    pub base_build: Option<i32>,
    /// The PR's first build of the suite, and its newest that finished comparing (the newest of all when none has).
    pub first_build: i32,
    pub head_build: i32,
    /// Whether any of the PR's builds of the suite has finished comparing: until one has, there are no entries, and
    /// none of the base's snapshots counts as removed.
    pub finished: bool,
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
/// the threshold, which a build doesn't count as a change). Only a comparison that found every page unchanged counts:
/// a page accepted as a variant or ignored, by a reviewer or by an ignore rule, is a change the pull request makes, and
/// so is a chain that reaches a version some build found changed, approved or not. Like the builds themselves, a chain
/// of steps each within the threshold counts as the same, however far its ends drift apart. A page matched as a
/// variant counts as the same when its image is one of the base's own versions of that page ([`base_versions`]):
/// main's flaky page coming out as it did in an earlier build there (6 Dec 2026, a fork's pull request said 4 changed
/// for its build's 2). Another page's image doesn't: pages swapped are a change. The base's own chain counts too
/// ([`base_chains`]): a head chain that meets it anywhere is the same, since the base's build found itself the same as
/// each version on it (main's newest build rendering a page a pixel off, while the head's chain runs back through an
/// older main build, sc-10572).
async fn same_as_base(
    base: &HashMap<(String, String), Snapshot>,
    head: &HashMap<(String, String), Snapshot>,
) -> laravel::Result<HashSet<(String, String)>> {
    let mut same = HashSet::new();
    // Each head that differs from the base, and the row to look at next: the head itself, then its baselines.
    let mut next: Vec<((String, String), i64)> = head
        .iter()
        .filter(|(k, h)| {
            h.state == "unchanged" && base.get(*k).is_some_and(|b| b.source_fingerprint != h.source_fingerprint)
        })
        .map(|(k, h)| (k.clone(), h.id))
        .collect();
    let chains = base_chains(base, next.iter().map(|(k, _)| k)).await?;
    let mut versions = HashMap::new();
    for hop in 0..=MAX_HOPS {
        if next.is_empty() {
            break;
        }
        let rows = steps(&next.iter().map(|(_, id)| *id).collect::<Vec<_>>()).await?;
        // The base's versions, read only for the chains that reach a page matched as a variant
        let unread: Vec<&(String, String)> = next
            .iter()
            .filter(|(k, id)| rows.get(id).is_some_and(|s| !s.variants.is_empty()) && !versions.contains_key(k))
            .map(|(k, _)| k)
            .collect();
        versions.extend(base_versions(base, unread.into_iter()).await?);
        let mut further = Vec::new();
        for (key, id) in next {
            let (Some(b), Some(step)) = (base.get(&key), rows.get(&id)) else { continue };
            let known: Option<&HashSet<(i32, String)>> = versions.get(&key);
            let unchanged = step.unchanged && step.variants.iter().all(|page| known.is_some_and(|k| k.contains(page)));
            let met =
                chains.get(&key).is_some_and(|(ids, prints)| ids.contains(&id) || prints.contains(&step.fingerprint));
            if met || hop > 0 && (id == b.id || step.fingerprint == b.source_fingerprint) {
                same.insert(key);
            } else if unchanged && let Some(up) = &step.up {
                further.push((key, *up));
            }
        }
        next = further;
    }
    Ok(same)
}

/// Each base's own chain: its id and fingerprint, then its baseline's, and on for as long as each compared every page
/// unchanged (a page matched as a variant ends it).
async fn base_chains<'a>(
    base: &HashMap<(String, String), Snapshot>,
    keys: impl Iterator<Item = &'a (String, String)>,
) -> laravel::Result<HashMap<(String, String), (HashSet<i64>, HashSet<String>)>> {
    let mut chains = HashMap::new();
    let mut next = Vec::new();
    for key in keys {
        let Some(b) = base.get(key) else { continue };
        chains.insert(key.clone(), (HashSet::from([b.id]), HashSet::from([b.source_fingerprint.clone()])));
        next.push((key.clone(), b.id));
    }
    for _ in 0..=MAX_HOPS {
        if next.is_empty() {
            break;
        }
        let rows = steps(&next.iter().map(|(_, id)| *id).collect::<Vec<_>>()).await?;
        let mut further = Vec::new();
        for (key, id) in next {
            let (Some(step), Some((ids, prints))) = (rows.get(&id), chains.get_mut(&key)) else { continue };
            prints.insert(step.fingerprint.clone());
            if step.unchanged
                && step.variants.is_empty()
                && let Some(up) = step.up
                && ids.insert(up)
            {
                further.push((key, up));
            }
        }
        next = further;
    }
    Ok(chains)
}

/// A snapshot as a step of a chain: its fingerprint, its baseline, whether it compared the same as that baseline but
/// for pages matched as variants, and those pages (their position in the file and image).
struct Step {
    fingerprint: String,
    up: Option<i64>,
    unchanged: bool,
    variants: Vec<(i32, String)>,
}

async fn steps(ids: &[i64]) -> laravel::Result<HashMap<i64, Step>> {
    let mut rows = HashMap::new();
    for chunk in ids.chunks(10_000) {
        let found = db::query!(
            "SELECT s.id, s.source_fingerprint, s.base_snapshot_id, s.state = 'unchanged' AND NOT EXISTS \
               (SELECT 1 FROM snapshot_pages p WHERE p.snapshot_id = s.id \
                 AND p.state NOT IN ('unchanged', 'within_threshold', 'masked', 'within_tolerance', 'variant', 'not_compared')) AS same, \
               (SELECT COALESCE(jsonb_agg(jsonb_build_array(COALESCE(p.head_index, -1), COALESCE(p.head_image, ''))), \
                 '[]'::jsonb) FROM snapshot_pages p \
                 WHERE p.snapshot_id = s.id AND p.state = 'variant') AS variants \
             FROM snapshots s WHERE s.id IN ({...chunk})"
        )
        .select()
        .await?;
        for r in found {
            let step = Step {
                fingerprint: r.try_get("source_fingerprint")?,
                up: r.try_get("base_snapshot_id")?,
                unchanged: r.try_get("same")?,
                variants: serde_json::from_value(r.try_get("variants")?)?,
            };
            rows.insert(r.try_get("id")?, step);
        }
    }
    Ok(rows)
}

/// For each of `keys`, the pages (position and image) the base counts as its own version: its own, and back through
/// each baseline it found the same as (within the threshold, nothing accepted as a variant), at most [`MAX_HOPS`] back.
async fn base_versions<'a>(
    base: &HashMap<(String, String), Snapshot>,
    keys: impl Iterator<Item = &'a (String, String)>,
) -> laravel::Result<HashMap<(String, String), HashSet<(i32, String)>>> {
    let mut versions: HashMap<(String, String), HashSet<(i32, String)>> = HashMap::new();
    let mut next: Vec<((String, String), i64)> = keys.filter_map(|k| base.get(k).map(|b| (k.clone(), b.id))).collect();
    for _ in 0..=MAX_HOPS {
        if next.is_empty() {
            break;
        }
        let ids: Vec<i64> = next.iter().map(|(_, id)| *id).collect();
        let rows = steps(&ids).await?;
        let mut images: HashMap<i64, Vec<(i32, String)>> = HashMap::new();
        for chunk in ids.chunks(10_000) {
            let found = db::query!(
                "SELECT snapshot_id, head_index, head_image FROM snapshot_pages \
                 WHERE snapshot_id IN ({...chunk}) AND head_image IS NOT NULL AND head_index IS NOT NULL"
            )
            .select()
            .await?;
            for r in found {
                let page = (r.try_get("head_index")?, r.try_get("head_image")?);
                images.entry(r.try_get("snapshot_id")?).or_default().push(page);
            }
        }
        let mut further = Vec::new();
        for (key, id) in next {
            versions.entry(key.clone()).or_default().extend(images.remove(&id).unwrap_or_default());
            if let Some(step) = rows.get(&id)
                && step.unchanged
                && step.variants.is_empty()
                && let Some(up) = step.up
            {
                further.push((key, up));
            }
        }
        next = further;
    }
    Ok(versions)
}

/// The build that holds a pull request build's result: the build itself, or the one it follows
/// (`reruns::follow`: `covered_by_build_id`), such as the push build of the same commit when a workflow runs on both
/// push and pull_request. That build has the snapshots, the changes and the base they were compared with, so the
/// changeset and the pull request's comment use it.
///
/// # Errors
/// On a database error.
pub async fn covering(build: Build) -> laravel::Result<Build> {
    let mut build = build;
    // A few hops at most: a follower of a follower (a superseded build's).
    for _ in 0..4 {
        let Some(id) = build.covered_by_build_id else { break };
        let Some(earlier) = Build::find(id).await? else { break };
        build = earlier;
    }
    Ok(build)
}

impl Suite {
    /// "This PR vs base": "3 changed, 1 removed since #10, across 2 builds · 1 not approved yet". `newest` is the
    /// pull request's newest build of the suite: while it's still receiving or comparing, or after it received
    /// nothing, the line stands as of the last build that finished, never counting what one hasn't received as removed.
    #[must_use]
    pub fn line(&self, newest: i32) -> String {
        let builds = if self.builds == 1 { "1 build".to_string() } else { format!("{} builds", self.builds) };
        if !self.finished {
            return format!("nothing yet, until a build finishes comparing, across {builds}");
        }
        let as_of =
            if self.head_build == newest { String::new() } else { format!(" (as of build #{})", self.head_build) };
        let parts: Vec<String> = ["changed", "added", "removed"]
            .into_iter()
            .map(|k| (self.count(k), k))
            .filter(|(n, _)| *n > 0)
            .map(|(n, k)| format!("{n} {k}"))
            .collect();
        let since = self.base_build.map_or_else(String::new, |n| format!(" since #{n}"));
        let pending = self.entries.iter().filter(|e| e.review == "pending").count();
        if parts.is_empty() {
            return format!("nothing{since}, across {builds}{as_of}");
        }
        let waiting = if pending > 0 { format!(" · {pending} not approved yet") } else { String::new() };
        format!("{}{since}, across {builds}{as_of}{waiting}", parts.join(", "))
    }
}

/// A build that finished without anything to compare: CI finalized it with no snapshots (`builds::EMPTY_BUILD`: its
/// base's snapshots are all recorded removed) or it failed as a whole. Not a build whose test crashed: its failed
/// snapshots are what it received. The same test as the check's "failed as a whole".
#[must_use]
pub fn received_nothing(build: &Build) -> bool {
    build.state == "failed"
        || (build.conclusion.as_deref() == Some("failed")
            && build.error.is_some()
            && super::builds::stats(build).failed == 0)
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
    // A build that follows another (the push build of its commit, say) stands for that one: its base and changes.
    let mut by_suite: BTreeMap<String, Vec<Build>> = BTreeMap::new();
    for b in all {
        let b = covering(b).await?;
        let list = by_suite.entry(b.name.clone()).or_default();
        if !list.iter().any(|seen| seen.id == b.id) {
            list.push(b);
        }
    }
    for list in by_suite.values_mut() {
        list.sort_by_key(|b| b.id);
    }
    let mut out = Vec::new();
    for (name, list) in by_suite {
        // The head is the newest build that finished comparing: one still receiving or comparing has no snapshots yet,
        // and one that received nothing failed as a whole. Either would show every base snapshot as removed (a
        // Fleetlayer job that sent nothing read "16 removed", sc-9177). With none finished, the suite has no entries.
        let (Some(first), Some(newest)) = (list.first(), list.last()) else { continue };
        let Some(head) = list.iter().rev().find(|b| b.state == "completed" && !received_nothing(b)) else {
            out.push(Suite {
                name,
                base_build: None,
                first_build: first.number,
                head_build: newest.number,
                finished: false,
                builds: list.len(),
                entries: Vec::new(),
            });
            continue;
        };
        // The base: the base branch as at the newest build's commit (sc-10572), where the pull request forked, last
        // merged the base branch in or rebased onto it, so the base branch's own changes it took in aren't its own.
        // Without an approved base-branch build in its history, what the first build compared with.
        let (base, anchor) = match baselines::resolve_base_side(head, project).await? {
            Some((base, anchor)) => (base, Some(anchor)),
            None => baselines::resolve(first, project).await?,
        };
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
            finished: true,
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
            "name": s.name, "base_build": s.base_build, "first_build": s.first_build, "head_build": s.head_build, "finished": s.finished,
            "builds": s.builds,
            "counts": { "added": s.count("added"), "changed": s.count("changed"), "removed": s.count("removed") },
            "pending": s.entries.iter().filter(|e| e.review == "pending").count(),
            "entries": s.entries,
        })).collect::<Vec<_>>(),
    })
}
