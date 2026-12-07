//! Unstable snapshots (sc-10697): content that differed between runs of the same tests at the same commit, so a change
//! may not be the code's. Two ways to know it, each a value of `snapshots.unstable`:
//! - [`RUNS`]: the CLI ran the tests more than once (`visualci test --runs N`) and the snapshot came out differently
//!   between runs; it says so when it registers the snapshot.
//! - [`RERUN`]: another build of the same commit, name and environment had other content for it ([`mark_reruns`]),
//!   marked in both builds.
//!
//! Neither changes a conclusion or a review: it's for whoever reviews. A snapshot unchanged from its baseline counts as
//! the baseline's content (within the project's threshold); two changed versions count as the same only when their
//! content is identical.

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
/// commit, name, environment and mode, in both builds. Only completed builds are compared, and only the snapshots each
/// one sent (never one carried forward from an earlier build). A snapshot already unstable keeps its value. Run once a
/// build has concluded, outside its transaction; a failure is logged, never the build's.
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
    let (project_id, name, commit, environment, mode, id) = (
        build.project_id,
        build.name.as_str(),
        build.commit_sha.as_str(),
        build.environment.as_str(),
        build.mode.as_str(),
        build.id,
    );
    if commit.is_empty() {
        return Ok(0);
    }
    let others: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND commit_sha = {commit} \
         AND environment = {environment} AND mode = {mode} AND state = 'completed' AND id <> {id} \
         AND EXISTS (SELECT 1 FROM builds me WHERE me.id = {id} AND me.state = 'completed') \
         ORDER BY id DESC LIMIT {OTHER_BUILDS}"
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
        "SELECT name, platform FROM effective_snapshots WHERE build_id = {id} AND NOT carried_forward \
         AND state NOT IN ('removed', 'failed', 'pending')"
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
    let history = sent_versions(&builds, &keys).await?;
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

/// The version of each snapshot in `keys` that each of `builds` sent, as [`super::flaky::versions_in`] reads it (an
/// unchanged snapshot is its baseline's content), leaving out rows carried forward and those still pending.
async fn sent_versions(
    builds: &[i64],
    keys: &HashSet<(String, String)>,
) -> laravel::Result<HashMap<(String, String), Vec<super::flaky::Seen>>> {
    let mut names: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let rows = db::query!(
        "SELECT s.build_id, s.name, s.platform, \
           CASE WHEN s.state IN ('unchanged', 'ignored') AND b.source_fingerprint <> '' THEN b.source_fingerprint \
                ELSE s.source_fingerprint END AS version \
         FROM effective_snapshots s LEFT JOIN snapshots b ON b.id = s.base_snapshot_id \
         WHERE s.build_id IN ({...builds}) AND s.name IN ({...names}) AND s.source_fingerprint <> '' \
         AND NOT s.carried_forward AND s.state NOT IN ('removed', 'failed', 'pending')"
    )
    .select()
    .await?;
    let mut out: HashMap<(String, String), Vec<super::flaky::Seen>> = HashMap::new();
    for r in rows {
        let key: (String, String) = (r.try_get("name")?, r.try_get("platform")?);
        if keys.contains(&key) {
            let (build, version) = (r.try_get("build_id")?, r.try_get("version")?);
            out.entry(key).or_default().push(super::flaky::Seen { build, version, base_build: None });
        }
    }
    Ok(out)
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
