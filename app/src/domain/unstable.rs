//! Unstable snapshots (sc-10697): content that differed between runs of the same tests at the same commit, so a change
//! may not be the code's. Two ways to know it, each a value of `snapshots.unstable`:
//! - [`RUNS`]: the CLI ran the tests more than once (`visualci test --runs N`) and the snapshot came out differently
//!   between runs; it says so when it registers the snapshot.
//! - [`RERUN`]: another build of the same commit, name and environment had other content for it ([`mark_reruns`]),
//!   marked in both builds.
//!
//! Neither changes a conclusion or a review: it's for whoever reviews. Content counts as the same by the project's
//! own threshold, as the flaky hint reads it ([`super::flaky::versions_in`]).

use std::collections::{HashMap, HashSet};

use laravel::db;

use crate::models::Build;

/// The CLI's runs differed.
pub const RUNS: &str = "runs";
/// Another build of the same commit differed.
pub const RERUN: &str = "rerun";

/// How many of the newest other builds of the same commit a build is compared with.
const OTHER_BUILDS: i64 = 5;

/// Above this many snapshots a build isn't compared with its reruns: the rows read grow with snapshots times builds.
const MAX_SNAPSHOTS: usize = 5_000;

/// Mark as unstable ([`RERUN`]) the snapshots whose content differs between this build and another build of the same
/// commit, name and environment, in both builds. A snapshot already unstable keeps its value. Run as a build finishes
/// comparing; a failure is logged, never the build's.
pub async fn mark_reruns(build: &Build) {
    if let Err(e) = try_mark_reruns(build).await {
        tracing::warn!(build = build.id, error = %e, "marking unstable snapshots failed");
    }
}

/// [`mark_reruns`], returning how many rows it marked.
///
/// # Errors
/// On a database error.
pub async fn try_mark_reruns(build: &Build) -> laravel::Result<u64> {
    let (project_id, name, commit, environment, id) =
        (build.project_id, build.name.as_str(), build.commit_sha.as_str(), build.environment.as_str(), build.id);
    if commit.is_empty() {
        return Ok(0);
    }
    let others: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND commit_sha = {commit} \
         AND environment = {environment} AND id <> {id} ORDER BY id DESC LIMIT {OTHER_BUILDS}"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get("id").ok())
    .collect();
    if others.is_empty() {
        return Ok(0);
    }
    let keys: HashSet<(String, String)> = db::query!(
        "SELECT name, platform FROM snapshots WHERE build_id = {id} AND state NOT IN ('removed', 'failed', 'pending')"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| Some((r.try_get("name").ok()?, r.try_get("platform").ok()?)))
    .collect();
    if keys.is_empty() || keys.len() > MAX_SNAPSHOTS {
        return Ok(0);
    }
    let mut builds = others.clone();
    builds.push(id);
    let history = super::flaky::versions_in(&builds, &keys).await?;
    let mut marks: HashMap<i64, Vec<String>> = HashMap::new();
    for ((name, platform), seen) in differing(&history, id) {
        for build_id in seen {
            marks.entry(build_id).or_default().push(key(&name, &platform));
        }
    }
    let mut marked = 0;
    for (build_id, keys) in marks {
        marked += db::query!(
            "UPDATE snapshots SET unstable = {RERUN}, updated_at = now() \
             WHERE build_id = {build_id} AND unstable IS NULL AND name || chr(31) || platform IN ({...keys})"
        )
        .update()
        .await?;
    }
    Ok(marked)
}

/// One string per name and platform, for matching the pair in SQL (unit separator between them: a name holds none).
fn key(name: &str, platform: &str) -> String {
    format!("{name}\u{1f}{platform}")
}

/// The snapshots whose version in build `id` differs from their version in another of the builds read, each with the
/// builds to mark: `id` and every other build where it differed.
#[must_use]
pub fn differing(
    history: &HashMap<(String, String), Vec<super::flaky::Seen>>,
    id: i64,
) -> Vec<((String, String), Vec<i64>)> {
    let mut out = Vec::new();
    for (key, seen) in history {
        let Some(mine) = seen.iter().find(|s| s.build == id).map(|s| &s.version) else { continue };
        let others: Vec<i64> = seen.iter().filter(|s| s.build != id && s.version != *mine).map(|s| s.build).collect();
        if !others.is_empty() {
            let mut builds = others;
            builds.push(id);
            out.push((key.clone(), builds));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::flaky::Seen;

    fn seen(build: i64, version: &str) -> Seen {
        Seen { build, version: version.into(), base_build: None }
    }

    #[test]
    fn only_content_that_differs_from_a_rerun_is_marked_in_both_builds() {
        let history = HashMap::from([
            (("same".to_string(), String::new()), vec![seen(1, "A"), seen(2, "A")]),
            (("differs".to_string(), String::new()), vec![seen(1, "A"), seen(2, "B"), seen(3, "B")]),
            (("only-here".to_string(), String::new()), vec![seen(3, "C")]),
        ]);
        let mut found = differing(&history, 3);
        for (_, builds) in &mut found {
            builds.sort_unstable();
        }
        assert_eq!(found, vec![(("differs".to_string(), String::new()), vec![1, 3])]);
    }
}
