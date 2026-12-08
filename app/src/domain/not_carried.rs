//! Why a merge queue build's change waits for review although its pull request approved that snapshot: the queue build
//! carries an approval only of the very diff the reviewer saw (`carried_approvals`), and the base branch may have
//! changed the snapshot since the pull request's build, or the pull request approved another version of it. Queue
//! build #3175 waited 13 minutes on 12 such changes (PR #476's Select over a field #434 had added to the page since
//! #476's build #3158), and only reading every one told why (8 Dec 2026). A hint for the reviewer: it approves nothing.

use std::collections::HashMap;

use laravel::db;

use crate::models::Build;

/// The pull request build whose approval of a snapshot didn't carry, and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct NotCarried {
    pub build: i32,
    pub pr_number: Option<i32>,
    /// `base`: the base branch changed the snapshot since that build. `version`: that build approved another version.
    pub reason: &'static str,
    /// "Not carried: main changed it since PR #476's build #3158".
    pub label: String,
}

/// For a merge queue build's changes still waiting for review, the newest approval of the same snapshot in its queued
/// pull requests' builds, and why it didn't carry, by snapshot id. Empty for any other build. A change whose approval
/// was of this very diff (it didn't carry for another reason: its approver may no longer approve, an open thread) gets
/// no hint.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, NotCarried>> {
    if build.mode != "ci" || super::merge_queue::queued_pr(&build.branch).is_none() {
        return Ok(HashMap::new());
    }
    let sources = super::merge_queue::source_branches(build).await?;
    let branches: Vec<String> = sources.into_iter().filter(|b| *b != build.branch).collect();
    if branches.is_empty() {
        return Ok(HashMap::new());
    }
    let id = build.id;
    let rows = db::query!(
        "SELECT DISTINCT ON (s.id) s.id, s.state, b2.number, b2.branch, b2.pr_number, \
           s2.source_fingerprint = s.source_fingerprint AS same_version, \
           base.source_fingerprint IS NOT DISTINCT FROM base2.source_fingerprint AS same_base \
         FROM snapshots s \
         JOIN builds b ON b.id = s.build_id \
         JOIN builds b2 ON b2.project_id = b.project_id AND b2.name = b.name AND b2.branch IN ({...branches}) \
           AND b2.environment = b.environment AND b2.mode = 'ci' AND b2.id < b.id \
         JOIN snapshots s2 ON s2.build_id = b2.id AND s2.name = s.name AND s2.platform = s.platform \
           AND s2.environment = s.environment AND s2.state IN ('added', 'changed') AND s2.review = 'approved' \
         LEFT JOIN snapshots base ON base.id = s.base_snapshot_id \
         LEFT JOIN snapshots base2 ON base2.id = s2.base_snapshot_id \
         WHERE s.build_id = {id} AND s.state IN ('added', 'changed') AND s.review IS NULL \
           AND s.platform <> 'visualci' \
         ORDER BY s.id, b2.id DESC"
    )
    .select()
    .await?;
    let project = crate::models::Project::find_or_fail(build.project_id).await?;
    let base_branch = super::baselines::base_branch(build, &project);
    let mut out = HashMap::new();
    for r in rows {
        let (state, same_version, same_base): (String, bool, bool) =
            (r.try_get("state")?, r.try_get("same_version")?, r.try_get("same_base")?);
        let reason = if state == "changed" && !same_base {
            "base"
        } else if !same_version {
            "version"
        } else {
            continue;
        };
        let (number, branch): (i32, String) = (r.try_get("number")?, r.try_get("branch")?);
        let pr_number = r.try_get::<Option<i32>>("pr_number")?.or_else(|| super::merge_queue::queued_pr(&branch));
        let theirs = match pr_number {
            Some(n) => format!("PR #{n}'s build #{number}"),
            None => format!("build #{number}"),
        };
        let label = if reason == "base" {
            format!("Not carried: {base_branch} changed it since {theirs}")
        } else {
            format!("Not carried: {theirs} approved another version")
        };
        out.insert(r.try_get::<i64>("id")?, NotCarried { build: number, pr_number, reason, label });
    }
    Ok(out)
}

/// For a merge queue build's check: its changes waiting for review whose pull requests approved another version, one
/// line per reason and build ("12 changes didn't carry: main changed them since PR #476's build #3158."), or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build: &Build) -> laravel::Result<Option<String>> {
    let found = of_build(build).await?;
    let mut counts: std::collections::BTreeMap<(i32, &'static str), (usize, String)> = Default::default();
    for n in found.values() {
        let entry = counts.entry((n.build, n.reason)).or_insert((0, n.label.clone()));
        entry.0 += 1;
    }
    let lines: Vec<String> = counts
        .values()
        .map(|(count, label)| {
            let why = label.strip_prefix("Not carried: ").unwrap_or(label);
            let changes = if *count == 1 { "1 change".to_string() } else { format!("{count} changes") };
            format!("{changes} didn't carry ({why}).")
        })
        .collect();
    Ok((!lines.is_empty()).then(|| lines.join(" ")))
}
