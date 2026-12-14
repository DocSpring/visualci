//! The flaky hint (sc-8876): which of a build's changes look like they differ between runs rather than in the code,
//! from other runs of the same commit and from the recent builds of its branch and the default branch. A hint for
//! reviewers only: nothing is ignored or approved because of it. A change that isn't flaky but comes back to the
//! content an earlier build had gets the other hint, [`Hints::same_as`]: a revert, or a flip the data can't tell from
//! one. A change back to a version reviewers approved in turn with another, again and again, gets a third
//! ([`Hints::switching`]): the page switches between two versions, and approving whichever comes up only moves the
//! baseline to the one the next build won't have.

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

/// How many of a snapshot's newest reviewed approvals the switching hint reads, on any branch of its suite.
const APPROVALS: i64 = 12;

/// Whether a change to `head` is a switch between two versions rather than a revert: reviewers approved the two in
/// turn with at least two switches between them (Y, then X, then Y, newest last), and `head` is X once more.
/// `approved` is the snapshot's reviewed approvals' versions, newest first. One return to a version approved before
/// (X, then Y, now X) is what a revert looks like, and keeps that hint ([`Hints::same_as`]).
///
/// fleetlayer, 7 to 10 Dec 2026: a sign-in screenshot rendered one of two ways, and six approvals across four pull
/// requests each moved the baseline to the version the next build didn't have.
#[must_use]
pub fn switches(head: &str, approved: &[&str]) -> bool {
    let mut turns: Vec<&str> = Vec::new();
    for v in approved {
        if turns.last() != Some(v) {
            turns.push(v);
        }
    }
    turns.len() >= 3 && turns[0] != head && turns[1] == head && turns[2] == turns[0]
}

/// The newest build of `window` before `id` whose content was `mine` and that a build with other content followed
/// (A, B, then A in `id`), if any. Content that stayed the same (an unapproved change run again: B, B) names none.
fn came_back(seen: &[Seen], window: &[i64], id: i64, mine: &str) -> Option<i64> {
    let run: Vec<&Seen> = seen.iter().filter(|s| s.build < id && window.contains(&s.build)).collect();
    let last_other = run.iter().rposition(|s| s.version != mine)?;
    run[..last_other].iter().rev().find(|s| s.version == mine).map(|s| s.build)
}

/// A snapshot's content in one build: its version, and the build its baseline came from (none when it had none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub build: i64,
    pub version: String,
    pub base_build: Option<i64>,
}

/// Whether a run of a snapshot's versions, oldest first, came back to a version it had before (A, B, A) on its own:
/// with a baseline no newer than the build that last had that version. Content that keeps changing (A, B, C, D) isn't
/// flaky, and neither is content that comes back because a newer baseline brought it back: a revert merged on the
/// default branch is compared with the reverting pull request's build, which is newer than the version it restores.
///
/// Production, 6 Dec 2026: main's changelog screenshot ran A, B, A when a change landed and was reverted, and every
/// pull request that then changed the changelog was told its change looked flaky.
#[must_use]
pub fn flips(run: &[Seen]) -> bool {
    run.iter().enumerate().skip(2).any(|(i, now)| {
        now.version != run[i - 1].version
            && run[..i - 1]
                .iter()
                .rev()
                .find(|before| before.version == now.version)
                .is_some_and(|before| now.base_build.is_none_or(|base| base <= before.build))
    })
}

/// The content of these snapshots (by name and platform) in each of these builds, in build order: one a build. A version the comparison found the same as its baseline (unchanged, or changed only where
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
) -> laravel::Result<HashMap<(String, String), Vec<Seen>>> {
    let mut out: HashMap<(String, String), Vec<Seen>> = HashMap::new();
    if builds.is_empty() || keys.is_empty() {
        return Ok(out);
    }
    let mut names: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let rows = db::query!(
        "SELECT s.build_id, s.name, s.platform, \
           CASE WHEN s.state IN ('unchanged', 'ignored') AND b.source_fingerprint <> '' THEN b.source_fingerprint \
                ELSE s.source_fingerprint END AS version, b.build_id AS base_build \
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
            out.entry(key).or_default().push(Seen {
                build: r.try_get("build_id")?,
                version: r.try_get("version")?,
                base_build: r.try_get("base_build")?,
            });
        }
    }
    Ok(out)
}

/// The snapshots of this build that look flaky, by name and platform. Only a hint for whoever reviews: nothing is
/// ignored or approved because of it. A snapshot looks flaky when either:
/// - another build of the suite at the same commit (a rerun, or the commit built on another branch) had other
///   content for it, in the same environment; or
/// - over the newest builds of its suite up to this one ([`FLAKY_WINDOW`]), on its own branch or on the default
///   branch, its content came back to a version it had before without a newer baseline bringing it back ([`flips`]); or
/// - a reviewer rejected it as flaky (`review` with `reason: "flaky"`: [`super::rejections`]).
///
/// # Errors
/// On a database error.
pub async fn flaky_in(build: &Build) -> laravel::Result<HashSet<(String, String)>> {
    Ok(hints(build).await?.flaky)
}

/// A build's hints for its reviewers, by snapshot name and platform.
#[derive(Debug, Default)]
pub struct Hints {
    /// Changes that look flaky ([`flaky_in`]).
    pub flaky: HashSet<(String, String)>,
    /// Changes that aren't flaky but whose content is what an earlier build of the windows had: that build's number,
    /// the newest such. A revert reads this way, and so does a flip whose baseline moved in between (Chakra UI, 6 Dec
    /// 2026: a switch 4 pixels apart ran A, B approved, A on a pull request), so it says only what's true of both.
    pub same_as: HashMap<(String, String), i32>,
    /// Changes back to a version reviewers approved in turn with another, at least twice over ([`switches`]): the
    /// number of the newest build that approved this version. Shown in place of the flaky and revert hints.
    pub switching: HashMap<(String, String), i32>,
}

/// [`flaky_in`], and which other changes came back to an earlier build's content ([`Hints::same_as`]).
///
/// # Errors
/// On a database error.
pub async fn hints(build: &Build) -> laravel::Result<Hints> {
    hints_of(build, None).await
}

/// [`hints`] for one snapshot of the build only, as `get_snapshot` shows them: the same
/// answer for it, reading its history alone.
///
/// # Errors
/// On a database error.
pub async fn hints_of(build: &Build, only: Option<&crate::models::Snapshot>) -> laravel::Result<Hints> {
    let (project_id, name, id, environment, commit) =
        (build.project_id, build.name.as_str(), build.id, build.environment.as_str(), build.commit_sha.as_str());
    let default_branch: String =
        db::query!("SELECT default_branch FROM projects WHERE id = {project_id}").scalar().await?.unwrap_or_default();
    let mut branches = vec![build.branch.clone()];
    if !default_branch.is_empty() && default_branch != build.branch {
        branches.push(default_branch);
    }
    let mut windows: Vec<Vec<i64>> = Vec::new();
    // Every branch's window, however few its builds: a pull request's build is in none of the default branch's, so two
    // builds there and this one are enough to name an earlier build's content.
    let mut recent: Vec<Vec<i64>> = Vec::new();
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
        recent.push(ids.clone());
        // A flip back (A, B, A) needs at least three builds.
        if ids.len() >= 3 {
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

    // Changes a reviewer rejected as flaky are flaky, whatever their history says
    let marked: HashSet<(String, String)> = super::rejections::flaky_of(id)
        .await?
        .into_iter()
        .filter(|k| only.is_none_or(|o| o.name == k.0 && o.platform == k.1))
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
        return Ok(Hints { flaky: marked, ..Hints::default() });
    }
    // The cap is the build's, so one snapshot's answer is the build page's.
    let mine: HashSet<(String, String)> =
        mine.into_iter().filter(|k| only.is_none_or(|o| o.name == k.0 && o.platform == k.1)).collect();
    let mut all: Vec<i64> = recent.iter().flatten().copied().chain(same_commit.iter().copied()).collect();
    all.push(id);
    all.sort_unstable();
    all.dedup();
    let history = versions_in(&all, &mine).await?;

    let mut flaky = HashSet::new();
    let mut same_as: HashMap<(String, String), i64> = HashMap::new();
    let mut heads: HashMap<(String, String), String> = HashMap::new();
    for (key, seen) in history {
        let mine = seen.iter().find(|s| s.build == id).map(|s| &s.version);
        if let Some(mine) = mine {
            heads.insert(key.clone(), mine.clone());
        }
        let rerun_differs =
            mine.is_some_and(|mine| seen.iter().any(|s| same_commit.contains(&s.build) && s.version != *mine));
        let flipped = windows.iter().any(|window| {
            let run: Vec<Seen> = seen.iter().filter(|s| window.contains(&s.build)).cloned().collect();
            flips(&run)
        });
        if rerun_differs || flipped {
            flaky.insert(key);
        } else if let Some(earlier) =
            mine.and_then(|mine| recent.iter().filter_map(|window| came_back(&seen, window, id, mine)).max())
        {
            same_as.insert(key, earlier);
        }
    }
    let switching: HashMap<(String, String), i32> =
        approvals(build, &heads).await?.into_iter().filter(|(k, _)| !marked.contains(k)).collect();
    same_as.retain(|k, _| !marked.contains(k) && !switching.contains_key(k));
    flaky.extend(marked);
    let ids: Vec<i64> = same_as.values().copied().collect();
    let mut numbers: HashMap<i64, i32> = HashMap::new();
    if !ids.is_empty() {
        for r in db::query!("SELECT id, number FROM builds WHERE id IN ({...ids})").select().await? {
            numbers.insert(r.try_get("id")?, r.try_get("number")?);
        }
    }
    let same_as = same_as.into_iter().filter_map(|(k, b)| Some((k, *numbers.get(&b)?))).collect();
    Ok(Hints { flaky, same_as, switching })
}

/// The changes among `heads` (each snapshot's version in this build) that [`switches`] between two versions, with the
/// number of the newest build before this one that approved the version it has now. Reads each snapshot's newest
/// reviewed approvals of the suite before this build ([`APPROVALS`]), on every branch: the approvals that kept a
/// switching page coming back were each a different pull request's.
async fn approvals(
    build: &Build,
    heads: &HashMap<(String, String), String>,
) -> laravel::Result<HashMap<(String, String), i32>> {
    if heads.is_empty() {
        return Ok(HashMap::new());
    }
    let (project_id, name, id, environment) =
        (build.project_id, build.name.as_str(), build.id, build.environment.as_str());
    let mut names: Vec<&str> = heads.keys().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let rows = db::query!(
        "SELECT name, platform, version, number FROM ( \
           SELECT bl.name, bl.platform, s.source_fingerprint AS version, b.number, bl.id, \
             ROW_NUMBER() OVER (PARTITION BY bl.name, bl.platform ORDER BY bl.id DESC) AS n \
           FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id JOIN builds b ON b.id = bl.build_id \
           WHERE bl.project_id = {project_id} AND bl.build_name = {name} AND bl.environment = {environment} \
             AND bl.approval = 'review' AND bl.build_id < {id} AND bl.name IN ({...names}) \
             AND s.source_fingerprint <> '') a \
         WHERE n <= {APPROVALS} ORDER BY name, platform, id DESC"
    )
    .select()
    .await?;
    let mut approved: HashMap<(String, String), Vec<(String, i32)>> = HashMap::new();
    for r in rows {
        let key: (String, String) = (r.try_get("name")?, r.try_get("platform")?);
        approved.entry(key).or_default().push((r.try_get("version")?, r.try_get("number")?));
    }
    let mut out = HashMap::new();
    for (key, head) in heads {
        let Some(run) = approved.get(key) else { continue };
        let versions: Vec<&str> = run.iter().map(|(v, _)| v.as_str()).collect();
        if switches(head, &versions)
            && let Some((_, number)) = run.iter().find(|(v, _)| v == head)
        {
            out.insert(key.clone(), *number);
        }
    }
    Ok(out)
}

/// Add a snapshot's hints to its JSON as the build page and the MCP tools show them: `unstable` (`runs` or `rerun`)
/// when its content differed between runs at the same commit ([`super::unstable`]), whatever its state, with
/// `unstable_cause` and `unstable_fix` when its pixels suggest why; and for a change
/// only, `flip_of_build` with the number of the build that last approved the version it switched back to, or else
/// `flaky: true`, or `same_as_build` with the number of the earlier build whose content it came back to.
pub fn show(hints: &Hints, s: &crate::models::Snapshot, into: &mut serde_json::Value) {
    if let Some(unstable) = &s.unstable {
        into["unstable"] = unstable.as_str().into();
        if let Some(cause) = s.unstable_cause.as_deref().and_then(visualci_core::unstable_cause::Cause::parse) {
            into["unstable_cause"] = cause.as_str().into();
            into["unstable_fix"] = cause.advice().into();
        }
    }
    if !super::snapshots::is_change(s) {
        return;
    }
    let key = (s.name.clone(), s.platform.clone());
    if let Some(n) = hints.switching.get(&key) {
        into["flip_of_build"] = (*n).into();
    } else if hints.flaky.contains(&key) {
        into["flaky"] = true.into();
    } else if let Some(n) = hints.same_as.get(&key) {
        into["same_as_build"] = (*n).into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Versions in builds 1, 2, 3…, each compared with the baseline in `bases` (same position; 0 for none).
    fn run(versions: &str, bases: &[i64]) -> Vec<Seen> {
        versions
            .chars()
            .zip(1..)
            .map(|(v, build)| Seen {
                build,
                version: v.to_string(),
                base_build: bases.get(usize::try_from(build - 1).unwrap()).copied().filter(|b| *b > 0),
            })
            .collect()
    }

    #[test]
    fn coming_back_to_an_earlier_version_is_flaky() {
        assert!(flips(&run("ABA", &[])), "a flip back with the baseline it always had");
        assert!(flips(&run("ABAB", &[])));
        assert!(flips(&run("AABBAAB", &[])));
        assert!(flips(&run("ABCA", &[])));
        assert!(!flips(&run("AAAA", &[])));
        assert!(!flips(&run("ABCD", &[])), "a page that keeps changing, like a changelog, isn't flaky");
        assert!(!flips(&run("AAB", &[])));
    }

    #[test]
    fn a_version_a_newer_baseline_brings_back_is_a_revert() {
        // Main's changelog screenshot over build 1751's window (6 Dec 2026), each main build compared with the merged
        // pull request's build: 578e (builds 5, 6), f38a (7: #327 landed), 578e (8: its revert, baseline 7.5).
        let changelog = [
            Seen { build: 1, version: "6128".into(), base_build: Some(0) },
            Seen { build: 2, version: "6128".into(), base_build: Some(1) },
            Seen { build: 3, version: "d754".into(), base_build: Some(2) },
            Seen { build: 4, version: "8a33".into(), base_build: Some(3) },
            Seen { build: 5, version: "578e".into(), base_build: Some(4) },
            Seen { build: 6, version: "578e".into(), base_build: Some(5) },
            Seen { build: 8, version: "f38a".into(), base_build: Some(7) },
            Seen { build: 10, version: "578e".into(), base_build: Some(9) },
        ];
        assert!(!flips(&changelog));
        // The same versions with the baseline it had at build 6: it came back by itself.
        let mut flaky = changelog.to_vec();
        flaky[7].base_build = Some(6);
        assert!(flips(&flaky));
    }

    #[test]
    fn switching_needs_two_versions_approved_in_turn_twice_over() {
        // Newest first: Y approved last, X before it, Y before that, and the head is X again.
        assert!(switches("X", &["Y", "X", "Y"]));
        assert!(switches("X", &["Y", "Y", "X", "X", "Y"]), "approvals of one version in a row are one turn");
        assert!(switches("X", &["Y", "X", "Y", "Z"]), "what came before the two doesn't matter");
        assert!(!switches("X", &["Y", "X"]), "one return is a revert");
        assert!(!switches("X", &["Y", "Y", "X"]), "still one return");
        assert!(!switches("X", &["Y", "Z", "Y"]), "the head was never one of the two");
        assert!(!switches("X", &["X", "Y", "X"]), "the head is the approved version: no change to explain");
        assert!(!switches("X", &["Y", "X", "Z"]), "three versions: a page that keeps changing");
        assert!(!switches("X", &[]));
    }

    #[test]
    fn a_build_that_changed_too_much_gets_no_flaky_hint() {
        assert!(!hints_flaky(0), "nothing changed");
        assert!(hints_flaky(1) && hints_flaky(FLAKY_MAX_CHANGES));
        assert!(!hints_flaky(FLAKY_MAX_CHANGES + 1), "3,600 changes would read 133k rows");
    }
}
