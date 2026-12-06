//! The flaky hint (sc-8876): which of a build's changes look like they differ between runs rather than in the code,
//! from other runs of the same commit and from the recent builds of its branch and the default branch. A hint for
//! reviewers only: nothing is ignored or approved because of it.

use std::collections::{HashMap, HashSet};

use laravel::db;

use crate::models::Build;

/// How many of a branch's newest builds the flaky hint looks at, on the build's own branch and on the default branch.
pub const FLAKY_WINDOW: i64 = 8;

/// Above this many changes in a build the flaky hint isn't worked out: a change that big is the change itself, not a
/// few flaky screenshots, and reading every one of them across the windows would cost rows by the hundred thousand
/// (and pass PostgreSQL's 65,535 parameters).
pub const FLAKY_MAX_CHANGES: usize = 500;

/// Whether the flaky hint is worked out for a build with this many changed or added snapshots.
#[must_use]
pub const fn hints_flaky(changes: usize) -> bool {
    changes > 0 && changes <= FLAKY_MAX_CHANGES
}

/// How many other builds of the same commit the flaky hint compares with.
const SAME_COMMIT_WINDOW: i64 = 20;

/// Whether a run of versions, oldest first, changed at least three times and came back to an earlier version.
#[must_use]
pub fn flips(versions: &[String]) -> bool {
    let changes = versions.windows(2).filter(|w| w[0] != w[1]).count();
    let returned =
        versions.iter().enumerate().skip(1).any(|(i, v)| versions[i - 1] != *v && versions[..i - 1].contains(v));
    changes >= 3 && returned
}

/// The content of these snapshots (by name and platform) in each of these builds, as `(build id, version)` in build
/// order: one row a build. A version the comparison found the same as its baseline (unchanged, or changed only where
/// ignore rules mask) counts as the baseline's version: two runs a few anti-aliased pixels apart are the same version,
/// by the project's own threshold.
///
/// The baseline is read from `snapshots`, never `effective_snapshots`: that view repeats a snapshot's id for every
/// build that sources its group, so joining it on id gives one row for each of those builds (production, 6 Dec 2026:
/// a group sourced across hundreds of builds ran the build page out of memory).
///
/// # Errors
/// On a database error.
pub async fn versions_in(
    builds: &[i64],
    keys: &HashSet<(String, String)>,
) -> laravel::Result<HashMap<(String, String), Vec<(i64, String)>>> {
    let mut out: HashMap<(String, String), Vec<(i64, String)>> = HashMap::new();
    if builds.is_empty() || keys.is_empty() {
        return Ok(out);
    }
    let mut names: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let rows = db::query!(
        "SELECT s.build_id, s.name, s.platform, \
           CASE WHEN s.state IN ('unchanged', 'ignored') AND b.source_fingerprint <> '' THEN b.source_fingerprint \
                ELSE s.source_fingerprint END AS version \
         FROM effective_snapshots s LEFT JOIN snapshots b ON b.id = s.base_snapshot_id \
         WHERE s.build_id IN ({...builds}) AND s.name IN ({...names}) AND s.source_fingerprint <> '' \
         AND s.state NOT IN ('removed', 'failed') \
         ORDER BY s.build_id"
    )
    .select()
    .await?;
    for r in rows {
        let key: (String, String) = (r.try_get("name")?, r.try_get("platform")?);
        if keys.contains(&key) {
            out.entry(key).or_default().push((r.try_get("build_id")?, r.try_get("version")?));
        }
    }
    Ok(out)
}

/// The snapshots of this build that look flaky, by name and platform. Only a hint for whoever reviews: nothing is
/// ignored or approved because of it. A snapshot looks flaky when either:
/// - another build of the suite at the same commit (a rerun, or the commit built on another branch) had other
///   content for it, in the same environment; or
/// - over the newest builds of its suite up to this one ([`FLAKY_WINDOW`]), on its own branch or on the default
///   branch, its content changed at least three times and came back to a version it had before (A, B, A, B).
///
/// # Errors
/// On a database error.
pub async fn flaky_in(build: &Build) -> laravel::Result<HashSet<(String, String)>> {
    let (project_id, name, id, environment, commit) =
        (build.project_id, build.name.as_str(), build.id, build.environment.as_str(), build.commit_sha.as_str());
    let default_branch: String =
        db::query!("SELECT default_branch FROM projects WHERE id = {project_id}").scalar().await?.unwrap_or_default();
    let mut branches = vec![build.branch.clone()];
    if !default_branch.is_empty() && default_branch != build.branch {
        branches.push(default_branch);
    }
    let mut windows: Vec<Vec<i64>> = Vec::new();
    for branch in &branches {
        let ids: Vec<i64> = db::query!(
            "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND branch = {branch} \
             AND environment = {environment} AND id <= {id} ORDER BY id DESC LIMIT {FLAKY_WINDOW}"
        )
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get("id").ok())
        .collect();
        // Three changes need at least four builds.
        if ids.len() >= 4 {
            windows.push(ids);
        }
    }
    let same_commit: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND commit_sha = {commit} \
         AND environment = {environment} AND id <> {id} ORDER BY id DESC LIMIT {SAME_COMMIT_WINDOW}"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get("id").ok())
    .collect();

    // Only this build's changes get the hint (an unchanged snapshot has nothing to review), and only up to
    // [`FLAKY_MAX_CHANGES`] of them.
    let mine: HashSet<(String, String)> =
        db::query!("SELECT name, platform FROM snapshots WHERE build_id = {id} AND state IN ('changed', 'added')")
            .select()
            .await?
            .iter()
            .filter_map(|r| Some((r.try_get("name").ok()?, r.try_get("platform").ok()?)))
            .collect();
    if !hints_flaky(mine.len()) {
        return Ok(std::collections::HashSet::new());
    }
    let mut all: Vec<i64> = windows.iter().flatten().copied().chain(same_commit.iter().copied()).collect();
    all.push(id);
    all.sort_unstable();
    all.dedup();
    let history = versions_in(&all, &mine).await?;

    let mut flaky = std::collections::HashSet::new();
    for (key, seen) in history {
        let mine = seen.iter().find(|(b, _)| *b == id).map(|(_, v)| v);
        let rerun_differs = mine.is_some_and(|mine| seen.iter().any(|(b, v)| same_commit.contains(b) && v != mine));
        let flipped = windows.iter().any(|window| {
            let run: Vec<String> = seen.iter().filter(|(b, _)| window.contains(b)).map(|(_, v)| v.clone()).collect();
            flips(&run)
        });
        if rerun_differs || flipped {
            flaky.insert(key);
        }
    }
    Ok(flaky)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flipping_back_and_forth_is_flaky() {
        let run = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
        assert!(flips(&run("ABAB")));
        assert!(flips(&run("AABBAAB")));
        assert!(flips(&run("ABCA")));
        assert!(!flips(&run("AAAA")));
        assert!(!flips(&run("ABCD")));
        assert!(!flips(&run("ABA")));
        assert!(!flips(&run("AABBA")));
    }

    #[test]
    fn a_build_that_changed_too_much_gets_no_flaky_hint() {
        assert!(!hints_flaky(0), "nothing changed");
        assert!(hints_flaky(1) && hints_flaky(FLAKY_MAX_CHANGES));
        assert!(!hints_flaky(FLAKY_MAX_CHANGES + 1), "3,600 changes would read 133k rows");
    }
}
