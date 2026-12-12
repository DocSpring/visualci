//! Unstable snapshots (sc-10697): content that differed between runs of the same tests at the same commit, so a change
//! may not be the code's. Two ways to know it, each a value of `snapshots.unstable`:
//! - [`RUNS`]: the CLI ran the tests more than once (`visualci test --runs N`) and the snapshot came out differently
//!   between runs; it says so when it registers the snapshot.
//! - [`CAPTURE`]: the test client took screenshots until two in a row matched, and none did.
//! - [`RERUN`]: another build of the same commit, name and environment had other content for it ([`mark_reruns`]),
//!   marked in both builds.
//!
//! A rerun's two captures are also read for what likely made them differ (`unstable_cause`, sc-12728), from their
//! pixels ([`visualci_core::unstable_cause`]): only a guess, so it's worded as likely, and null when unclear.
//!
//! Neither changes a conclusion or a review: it's for whoever reviews. A snapshot unchanged from its baseline counts as
//! the baseline's content (within the project's threshold); two changed versions count as the same only when their
//! content is identical.

use std::collections::{HashMap, HashSet};

use laravel::db;

use crate::models::Build;
use crate::storage::BlobStore;

/// The CLI's runs differed.
pub const RUNS: &str = "runs";
/// Another build of the same commit differed.
pub const RERUN: &str = "rerun";
/// The client's captures never settled: no two screenshots in a row matched (its meta's
/// `unsettled_after_captures`, sc-12728).
pub const CAPTURE: &str = "capture";

/// How many of the newest other builds of the same commit a build is compared with.
const OTHER_BUILDS: i64 = 5;

/// Above this many snapshots a build isn't compared with its reruns: the rows read grow with snapshots times builds.
const MAX_SNAPSHOTS: usize = 5_000;

/// At most this many of a build's unstable snapshots are read for a cause: each downloads and decodes two images.
const MAX_CLASSIFIED: usize = 20;

/// How many of a build's own snapshots settled only after more captures than two (`meta.settled_after_captures`):
/// the client sent the steady capture, so none is a change, but each one slowed the run.
///
/// # Errors
/// On a database error.
pub async fn settled_late(build_id: i64) -> laravel::Result<i64> {
    db::query!(
        "SELECT COUNT(*) FROM snapshots WHERE build_id = {build_id} AND NOT carried_forward \
         AND jsonb_exists(meta, 'settled_after_captures')"
    )
    .scalar::<Option<i64>>()
    .await
    .map(|n| n.flatten().unwrap_or(0))
}

/// Mark as unstable ([`RERUN`]) the snapshots whose content differs between this build and another build of the same
/// commit, name, environment and mode, in both builds. Only completed builds are compared, and only the snapshots each
/// one sent (never one carried forward from an earlier build). A snapshot already unstable keeps its value. Run once a
/// build has concluded, outside its transaction; a failure is logged, never the build's.
pub async fn mark_reruns(build: &Build, store: &BlobStore) {
    if let Err(e) = try_mark_reruns(build, store).await {
        tracing::warn!(build = build.id, error = %e, "marking unstable snapshots failed");
    }
}

/// [`mark_reruns`], returning how many rows it marked.
///
/// # Errors
/// On a database error.
pub async fn try_mark_reruns(build: &Build, store: &BlobStore) -> laravel::Result<u64> {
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
    let found = differing(&history, id);
    for ((name, platform), seen) in &found {
        for &build_id in seen {
            marks.entry(build_id).or_default().push(key(name, platform));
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
    for ((name, platform), builds) in found.iter().take(MAX_CLASSIFIED) {
        if let Some(&other) = builds.iter().find(|&&b| b != id) {
            classify(store, (id, other), name, platform, builds).await?;
        }
    }
    Ok(marked)
}

/// What the build's unstable changes likely have in common, as one line for the check: the count and the advice, when
/// every change with a cause has the same one. `rejected_as_flaky`: only the changes rejected as flaky.
///
/// # Errors
/// On a database error.
pub async fn advice(build_id: i64, rejected_as_flaky: bool) -> laravel::Result<Option<String>> {
    let rows = db::query!(
        "SELECT unstable_cause, COUNT(*) AS n FROM snapshots WHERE build_id = {build_id} \
         AND unstable_cause IS NOT NULL AND state IN ('changed', 'added', 'removed') \
         AND (NOT {rejected_as_flaky} OR (review = 'rejected' AND rejected_reason = 'flaky')) GROUP BY unstable_cause"
    )
    .select()
    .await?;
    let [row] = rows.as_slice() else { return Ok(None) };
    let cause: String = row.try_get("unstable_cause")?;
    let n: i64 = row.try_get("n")?;
    let Some(cause) = visualci_core::unstable_cause::Cause::parse(&cause) else { return Ok(None) };
    let what = if n == 1 { "1 unstable change".to_string() } else { format!("{n} unstable changes") };
    Ok(Some(format!("{what}. {}", cause.advice())))
}

/// The check's lines for changes with no likely cause (sc-12728): what to do about the unstable ones, and how to find
/// out about the ones that may be flaky (the `flaky?` hint). Run when [`advice`] has nothing to say.
///
/// # Errors
/// On a database error.
pub async fn recapture(build: &Build) -> laravel::Result<Option<String>> {
    let id = build.id;
    let unstable = db::query!(
        "SELECT name, platform FROM snapshots WHERE build_id = {id} AND unstable IS NOT NULL \
         AND state IN ('changed', 'added', 'removed')"
    )
    .select()
    .await?
    .iter()
    .map(|r| Ok((r.try_get("name")?, r.try_get("platform")?)))
    .collect::<laravel::Result<HashSet<(String, String)>>>()?;
    let maybe = super::flaky::flaky_in(build).await?.difference(&unstable).count();
    Ok(recapture_lines(unstable.len(), maybe))
}

/// [`recapture`]'s text for `unstable` changes found to differ and `maybe` more that may be flaky.
fn recapture_lines(unstable: usize, maybe: usize) -> Option<String> {
    let mut lines = Vec::new();
    if unstable > 0 {
        lines.push(if unstable == 1 {
            "1 unstable change: it came out differently in two captures of the same commit. Make the test steady \
             before approving it."
                .to_string()
        } else {
            format!(
                "{unstable} unstable changes: they came out differently in two captures of the same commit. Make the \
                 tests steady before approving them."
            )
        });
    }
    if maybe > 0 {
        let what =
            if maybe == 1 { "1 change may be flaky".to_string() } else { format!("{maybe} changes may be flaky") };
        lines.push(format!(
            "{what}. Re-run this job on the same commit to find out: VisualCI marks each snapshot that comes out \
             differently as unstable."
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n\n"))
}

/// Read the two captures of `name` on `platform` in builds `pair` for a likely cause, and store it on the rows of
/// `builds` that are unstable and have none yet. Only images are read; a capture that's missing from the store is
/// left without a cause.
async fn classify(
    store: &BlobStore,
    (id, other): (i64, i64),
    name: &str,
    platform: &str,
    builds: &[i64],
) -> laravel::Result<()> {
    let blobs: Vec<String> = db::query!(
        "SELECT source_blob FROM snapshots WHERE build_id IN ({id}, {other}) AND name = {name} \
         AND platform = {platform} AND kind = 'image' AND source_blob IS NOT NULL ORDER BY build_id"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get("source_blob").ok())
    .collect();
    let [a, b] = blobs.as_slice() else { return Ok(()) };
    let (Ok(a), Ok(b)) = (store.get(a).await, store.get(b).await) else { return Ok(()) };
    let cause = laravel::task::spawn_blocking(move || visualci_core::unstable_cause::cause_of_files(&a, &b))
        .await
        .map_err(|e| laravel::Error::msg(format!("reading why {name} differed: {e}")))?;
    let Some(cause) = cause.map(visualci_core::unstable_cause::Cause::as_str) else { return Ok(()) };
    db::query!(
        "UPDATE snapshots SET unstable_cause = {cause}, updated_at = now() WHERE build_id IN ({...builds}) \
         AND name = {name} AND platform = {platform} AND unstable IS NOT NULL AND unstable_cause IS NULL"
    )
    .update()
    .await?;
    Ok(())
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

    #[test]
    fn the_check_says_what_to_do_about_unstable_changes_and_how_to_check_flaky_ones() {
        assert_eq!(recapture_lines(0, 0), None);
        assert_eq!(
            recapture_lines(1, 0).as_deref(),
            Some(
                "1 unstable change: it came out differently in two captures of the same commit. Make the test steady \
                 before approving it."
            )
        );
        assert_eq!(
            recapture_lines(0, 2).as_deref(),
            Some(
                "2 changes may be flaky. Re-run this job on the same commit to find out: VisualCI marks each snapshot \
                 that comes out differently as unstable."
            )
        );
        let both = recapture_lines(3, 1).unwrap_or_default();
        assert!(both.starts_with("3 unstable changes: they came out"), "{both}");
        assert!(both.contains("Make the tests steady before approving them.\n\n1 change may be flaky."), "{both}");
    }
}
