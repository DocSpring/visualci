//! Why a merge queue build's change waits for review although its pull request approved that snapshot: the queue build
//! carries an approval only of the very diff the reviewer saw (`carried_approvals`), and the base branch (or a pull
//! request ahead in the queue) may have changed the snapshot since the pull request's build, or the pull request
//! approved its change in steps, or another version. Queue build #3175 waited 13 minutes on 12 such changes (PR #476's
//! Select over a field #434 had added to the page since #476's build #3158), and only reading every one told why
//! (8 Dec 2026). A hint for the reviewer: it approves nothing.

use std::collections::HashMap;

use laravel::db;

use crate::models::Build;

/// The pull request build whose approval of a snapshot didn't carry, and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct NotCarried {
    pub build: i32,
    pub pr_number: Option<i32>,
    /// `base`: the base branch changed the snapshot since that build (named by the pull request whose merge did, when
    /// one did: "PR #536 changed this on main"). `queue`: a pull request ahead in the queue
    /// changed it. `steps`: that build approved it over the pull request's own earlier version. `version`: that
    /// build approved other content. `rejected`: that build's newest review of it rejected it. A removal's reasons are
    /// a change's, its base the version it removes.
    pub reason: &'static str,
    /// "PR #476's approval didn't carry over: main changed this after build #3158", the same words on the snapshot
    /// page (with `build #3158` its link), in `get_build` and in the check.
    pub label: String,
    /// The label for several changes, for the check ("… didn't carry over for {count} changes: main changed them …").
    #[serde(skip)]
    pub many: String,
}

/// For a merge queue build waiting for review, its changes still waiting whose queued pull requests approved that
/// snapshot, each with the newest such approval and why it didn't carry, by snapshot id. Empty for any other build.
/// A change with an approval of this very diff somewhere (it didn't carry for another reason: its approver may no
/// longer approve, an open thread) gets no hint.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, NotCarried>> {
    let Some(base_branch) = super::merge_queue::queue_base(&build.branch) else { return Ok(HashMap::new()) };
    if build.mode != "ci" || build.state != "completed" || build.review_state != "pending" {
        return Ok(HashMap::new());
    }
    let sources = super::merge_queue::source_branches(build).await?;
    let branches: Vec<String> = sources.into_iter().filter(|b| *b != build.branch).collect();
    if branches.is_empty() {
        return Ok(HashMap::new());
    }
    let id = build.id;
    // Per change, its queued pull requests' approvals of the snapshot: a pull request's own build before a queue
    // build's, the newest first. `exact` when any of them is of this very diff.
    // The queue build's snapshot `q` (its build `qb`, its base `qbase` from build `qbaseb`) against the pull requests'
    // approved snapshots `p` (build `pb`, base `pbase` from build `pbaseb`).
    let rows = db::query!(
        "SELECT DISTINCT ON (q.id) q.id, q.state, pb.number, pb.branch, pb.pr_number, qbaseb.branch AS base_from, \
           qbaseb.pr_number AS base_pr, \
           EXISTS (SELECT 1 FROM baselines mb WHERE mb.snapshot_id = q.base_snapshot_id \
             AND mb.project_id = qb.project_id AND mb.branch = {base_branch}) AS base_on_branch, \
           (EXISTS (SELECT 1 FROM merges m WHERE m.project_id = qb.project_id AND m.base_branch = {base_branch} \
              AND m.merge_commit = qbaseb.commit_sha) \
            OR EXISTS (SELECT 1 FROM builds mb WHERE mb.project_id = qb.project_id AND mb.branch = {base_branch} \
              AND mb.commit_sha = qbaseb.commit_sha)) AS base_merged, \
           p.source_fingerprint = q.source_fingerprint AS same_version, p.review AS p_review, \
           qbase.source_fingerprint IS NOT DISTINCT FROM pbase.source_fingerprint AS same_base, \
           pbaseb.branch = pb.branch AS own_base, \
           BOOL_OR(p.review = 'approved' AND p.source_fingerprint = q.source_fingerprint \
             AND qbase.source_fingerprint IS NOT DISTINCT FROM pbase.source_fingerprint) OVER (PARTITION BY q.id) AS exact \
         FROM snapshots q \
         JOIN builds qb ON qb.id = q.build_id \
         JOIN builds pb ON pb.branch IN ({...branches}) AND pb.id < qb.id AND pb.mode = 'ci' \
           AND (pb.project_id, pb.name, pb.environment) = (qb.project_id, qb.name, qb.environment) \
         JOIN snapshots p ON p.build_id = pb.id AND p.review IN ('approved', 'rejected') \
           AND (p.state = 'removed') = (q.state = 'removed') AND p.state IN ('added', 'changed', 'removed') \
           AND (p.name, p.platform, p.environment) = (q.name, q.platform, q.environment) \
         LEFT JOIN snapshots qbase ON qbase.id = q.base_snapshot_id \
         LEFT JOIN builds qbaseb ON qbaseb.id = qbase.build_id \
         LEFT JOIN snapshots pbase ON pbase.id = p.base_snapshot_id \
         LEFT JOIN builds pbaseb ON pbaseb.id = pbase.build_id \
         WHERE q.build_id = {id} AND q.state IN ('added', 'changed', 'removed') AND q.review IS NULL AND NOT q.sourced \
           AND q.source_fingerprint <> '' AND q.platform <> 'visualci' \
         ORDER BY q.id, pb.branch LIKE 'gh-readonly-queue/%', pb.id DESC"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let (state, same_version, same_base, exact): (String, bool, bool, bool) =
            (r.try_get("state")?, r.try_get("same_version")?, r.try_get("same_base")?, r.try_get("exact")?);
        if exact {
            continue;
        }
        let own_base = r.try_get::<Option<bool>>("own_base")?.unwrap_or(false);
        let base_from = r.try_get::<Option<String>>("base_from")?;
        let (number, branch): (i32, String) = (r.try_get("number")?, r.try_get("branch")?);
        let pr_number = r.try_get::<Option<i32>>("pr_number")?.or_else(|| super::merge_queue::queued_pr(&branch));
        let queued = base_from.as_deref().and_then(super::merge_queue::queued_pr).filter(|n| Some(*n) != pr_number);
        // A queue entry's version is one ahead in the queue only until it merges (a merge recorded at its commit, or the
        // base branch built there): then it's the base branch's version, changed by that pull request. Queue build #5192
        // blamed PR #733, merged hours before (10 Dec 2026).
        let merged = r.try_get::<Option<bool>>("base_merged")?.unwrap_or(false);
        let ahead = queued.filter(|_| !merged);
        // The base branch's version of a snapshot a merged pull request changed is that pull request's own (its approval,
        // copied there by `baselines::record_merge`, or its queue build's), and stays its base after the base branch builds
        // unchanged on it: it's the base branch's all the same, changed by that pull request
        let merged_pr = r
            .try_get::<Option<i32>>("base_pr")?
            .or(queued)
            .filter(|n| Some(*n) != pr_number && base_from.as_deref() != Some(base_branch));
        let from_base_branch = base_from.as_deref() == Some(base_branch)
            || r.try_get::<bool>("base_on_branch")?
            || (queued.is_some() && merged);
        let whose = match pr_number {
            Some(n) => format!("PR #{n}'s approval"),
            None => format!("Build #{number}'s approval"),
        };
        let changed = |who: &str| {
            (format!("{who} changed this after build #{number}"), format!("{who} changed them after build #{number}"))
        };
        // A removal has a base like a change: the version it removes
        let over_base = matches!(state.as_str(), "changed" | "removed");
        if r.try_get::<String>("p_review")? == "rejected" {
            let who = pr_number.map_or_else(|| format!("Build #{number}"), |n| format!("PR #{n}"));
            let label = format!("{who} rejected this in build #{number}");
            let many = format!("{who} rejected these {{count}} changes in build #{number}");
            let reason = "rejected";
            out.insert(r.try_get::<i64>("id")?, NotCarried { build: number, pr_number, reason, label, many });
            continue;
        }
        let (reason, (one, many)) = if over_base && !same_base && ahead.is_some() {
            ("queue", changed(&format!("PR #{}", ahead.unwrap_or_default())))
        } else if over_base && !same_base && from_base_branch && own_base {
            // The pull request approved its change over its own earlier version, and the queue shows it over the base
            // branch's: the diff nobody reviewed is the whole change, whatever the base branch did
            let why = format!("build #{number} approved it over the pull request's own earlier version");
            ("steps", (why.clone(), why.replacen(" it ", " them ", 1)))
        } else if over_base && !same_base && from_base_branch {
            // Named by the pull request whose merge changed it there, when one did: "PR #536 changed this on main"
            let said = match merged_pr {
                Some(n) => (
                    format!("PR #{n} changed this on {base_branch} after build #{number}"),
                    format!("PR #{n} changed them on {base_branch} after build #{number}"),
                ),
                None => changed(base_branch),
            };
            ("base", said)
        } else if !same_version {
            let why = format!("build #{number} approved another version");
            ("version", (why.clone(), why))
        } else {
            continue;
        };
        let label = format!("{whose} didn't carry over: {one}");
        let many = format!("{whose} didn't carry over for {{count}} changes: {many}");
        out.insert(r.try_get::<i64>("id")?, NotCarried { build: number, pr_number, reason, label, many });
    }
    Ok(out)
}

/// For a merge queue build's check: its changes waiting for review whose pull requests approved them otherwise, one
/// line per reason and build ("PR #476's approval didn't carry over for 12 changes: main changed them after build
/// #3158."), or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build: &Build) -> laravel::Result<Option<String>> {
    let found = of_build(build).await?;
    // One line per wording: two changes two merged pull requests reworked are two lines, each naming its own
    let mut counts: std::collections::BTreeMap<(i32, &'static str, &str), (usize, &NotCarried)> = Default::default();
    for n in found.values() {
        counts.entry((n.build, n.reason, n.many.as_str())).or_insert((0, n)).0 += 1;
    }
    let lines: Vec<String> = counts
        .values()
        .map(|(count, n)| match count {
            1 => format!("{}.", n.label),
            _ => format!("{}.", n.many.replace("{count}", &count.to_string())),
        })
        .collect();
    Ok((!lines.is_empty()).then(|| lines.join(" ")))
}
