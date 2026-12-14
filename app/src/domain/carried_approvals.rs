//! Approvals a branch's CI build carries from an earlier build of the same branch (DocSpring PR #1487): after a rebase,
//! the anchor moves to a newer default-branch build and the branch's own earlier approvals stop counting as baselines
//! (`baselines::resolve` takes only those newer than the anchor), so the same change would wait for the same review
//! again. When the reviewer already saw exactly this content, its approval carries:
//!
//! - an added snapshot, when its content (the fingerprint: a PDF's, or an image's pixels) is identical to a snapshot
//!   approved in an earlier build, or to one a suite's first build approved as it was sent (`first_build`): a merge
//!   queue build of a new suite has no pull request and nothing to compare with, and its pull request's first build
//!   set exactly this content as the baseline (renderer build #6437 over #914's #6426, 14 Dec 2026);
//! - a changed snapshot, only when both its content and its base's are identical to an approved changed snapshot's: the
//!   reviewer saw this very diff;
//! - a removed snapshot, when the same snapshot's removal was approved over an identical base: the reviewer saw this
//!   very version go (an approved removal's baseline row has no snapshot, and a later version on the branch blocks it).
//!
//! Only within one suite of one project, on one branch and environment (a merge queue build: also its queued pull
//! requests' branches, and the same diff on any other queue build for its base branch, approved there by a review: a
//! carried or composed approval there doesn't travel on), in CI mode, and only an approval that still stands:
//!
//! - it's still the branch's newest approved version of that snapshot: once the branch approved something else for it
//!   (a fix of a change approved by mistake), going back is a regression, and waits for review;
//! - it wasn't withdrawn (rejected later in its own build, which deletes its baseline rows), nor, for a carried
//!   approval, the review it came from;
//! - nobody rejected that content on the branch after it was approved (by when the review was made, not which
//!   build it was in: an older pending build can be rejected after a newer one was approved).
//!
//! An approval carries only while its approver may still approve in the project (`approvers::still_approves`).
//!
//! A snapshot with an open comment thread on the branch isn't carried (a review couldn't approve it either), and a
//! build with a failed snapshot carries nothing. A rejection doesn't carry: the snapshot waits for review as usual.
//! Other branches' approvals stay a hint (`baselines::approved_elsewhere`).
//!
//! One more source: a pull request merged into the build's base branch at a commit in the build's history
//! (`merged_into_base`, sc-12218). Its approved version of a snapshot became the base branch's when it merged, so an
//! added or changed snapshot whose content is identical to it carries that approval whatever the build is compared
//! with: a merge queue entry, or a main build, whose anchor is a build from before the merge shows the pull request's
//! change again over an older base, and the reviewer saw this very content (builds #4936 and #4937 over #4921's approved
//! report shot, 10 Dec 2026). It carries only while nothing later on the base branch approved other content for the
//! snapshot, and nobody rejected this content since.
//!
//! And a change approved in steps on the build's branches (`carried_chain`): red to blue in one build, blue to purple in
//! the next carries to purple over red, since every pixel that differs is in one of the steps.
//!
//! A carried approval is a baseline row with approval `carried`, the original approver and the original review's id,
//! and the snapshot reads as approved. When every change in the build carried, the build concludes approved.
//!
//! The build's "visualci.yml" item (its settings against its base's) carries the same way, though it keeps no baseline:
//! when an earlier build on the branch approved exactly these settings against exactly the same base settings, and
//! every build since kept them (`carry_config`, sc-10997): one with no item kept them when its own settings are
//! the same (compared with the approved build itself, it had nothing to approve: `kept_since`). It's stricter than a snapshot's: a build in between that
//! rejected them blocks it whenever that review was made, and so does a rejection made after the approval in any build of
//! the branch. A pull request merged into the branch since the build's anchor counts as the branch here
//! (`merged_since_anchor`): its approved settings are the branch's now. The check names who approved it, until someone
//! reviews the item in this build by hand.

use std::collections::BTreeMap;

use laravel::db;

use crate::models::{Build, Snapshot};

/// Carry earlier approvals on the build's branch to its matching added, changed and removed snapshots. Runs once, in the
/// conclusion's transaction, before the build concludes. Returns how many snapshots it approved.
///
/// # Errors
/// On a database error.
pub async fn apply(build: &Build, anchor: Option<i64>) -> laravel::Result<usize> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let id = build.id;
    // A build that concludes failed is reviewed for nothing.
    let failed: Option<i32> =
        db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' LIMIT 1").scalar().await?;
    if failed.is_some() {
        return Ok(0);
    }
    // A merge queue build carries its queued pull requests' approvals too (`merge_queue`)
    let branches = super::merge_queue::source_branches(build).await?;
    let mut config = carry_config(build, &branches, i64::MAX).await?;
    // Else a pull request merged since the anchor, each on its own: its builds up to the merge, its own threads
    for (head, upto) in merged_since_anchor(build, anchor).await? {
        if config == 0 {
            config = carry_config(build, &[head], upto).await?;
        }
    }
    // A rejection on any of them blocks the carry
    let rejecting = branches.clone();
    // A merge queue build also carries the same diff approved on another queue build for its base branch: a group
    // rebuilt after the queue dropped it shows what the first build's reviewer saw (queue build #4452 over #4444's
    // approved install-md shots, 9 Dec 2026)
    let queue_prefix =
        super::merge_queue::queue_base(&build.branch).map(|base| format!("gh-readonly-queue/{base}/pr-"));
    let other_queues = queue_prefix.is_some();
    let queue_prefix = queue_prefix.unwrap_or_default();
    let rows = db::query!(
        "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, s.name, s.platform, bl.approved_by, bl.review_id \
         FROM snapshots s \
         JOIN builds b ON b.id = s.build_id \
         JOIN builds b2 ON b2.project_id = b.project_id AND b2.name = b.name AND (b2.branch IN ({...branches}) \
             OR ({other_queues} AND left(b2.branch, length({queue_prefix}::TEXT)) = {queue_prefix}::TEXT)) \
           AND b2.environment = b.environment AND b2.mode = 'ci' AND b2.id < b.id \
         JOIN snapshots s2 ON s2.build_id = b2.id AND s2.name = s.name AND s2.platform = s.platform \
           AND s2.environment = s.environment AND (s2.review = 'approved' \
             OR (s2.review IS NULL AND s2.state = 'added' AND b2.base_build_id IS NULL)) \
           AND ((s2.state IN ('added', 'changed') AND s2.source_fingerprint = s.source_fingerprint) \
             OR (s.state = 'removed' AND s2.state = 'removed')) \
         JOIN baselines bl ON bl.build_id = b2.id AND bl.approval IN ('review', 'carried', 'auto') \
           AND (bl.snapshot_id = s2.id OR (s2.state = 'removed' AND bl.snapshot_id IS NULL AND bl.name = s2.name \
             AND bl.platform = s2.platform AND bl.environment = s2.environment)) \
         LEFT JOIN snapshots base ON base.id = s.base_snapshot_id \
         LEFT JOIN snapshots base2 ON base2.id = s2.base_snapshot_id \
         WHERE s.build_id = {id} AND s.platform <> 'visualci' AND s.review IS NULL AND NOT s.sourced \
           AND ((s.source_fingerprint <> '' AND s.state = 'added') \
             OR (s.state IN ('changed', 'removed') AND s2.state = s.state AND base.source_fingerprint <> '' \
                 AND base.source_fingerprint = base2.source_fingerprint)) \
           AND (bl.approval = 'review' OR (bl.approval = 'auto' AND s.state = 'added' AND b2.base_build_id IS NULL) \
             OR (bl.review_id IS NOT NULL AND EXISTS ( \
             SELECT 1 FROM baselines o WHERE o.project_id = bl.project_id AND o.build_name = bl.build_name \
               AND o.name = bl.name AND o.platform = bl.platform AND o.environment = bl.environment \
               AND o.branch = bl.branch AND o.review_id = bl.review_id AND o.approval = 'review'))) \
           AND NOT EXISTS ( \
             SELECT 1 FROM baselines later LEFT JOIN snapshots ls ON ls.id = later.snapshot_id \
             WHERE later.project_id = b.project_id AND later.build_name = b.name AND later.branch = b2.branch \
               AND later.name = bl.name AND later.platform = bl.platform AND later.environment = bl.environment \
               AND later.id > bl.id AND later.build_id <> b.id \
               AND (CASE WHEN s.state = 'removed' THEN ls.id IS NOT NULL \
                 ELSE ls.id IS NULL OR ls.source_fingerprint <> s.source_fingerprint END)) \
           AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s3 JOIN builds b3 ON b3.id = s3.build_id \
               JOIN reviews r3 ON r3.build_id = b3.id AND r3.action = 'reject' \
                 AND r3.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND (b3.branch IN ({...rejecting}) \
               OR ({other_queues} AND left(b3.branch, length({queue_prefix}::TEXT)) = {queue_prefix}::TEXT)) \
               AND b3.environment = b.environment AND b3.mode = 'ci' AND b3.id <> b.id \
               AND s3.name = s.name AND s3.platform = s.platform \
               AND (CASE WHEN s.state = 'removed' THEN s3.state = 'removed' \
                 ELSE s3.source_fingerprint = s.source_fingerprint END) \
               AND s3.review = 'rejected' AND r3.created_at > bl.created_at) \
         ORDER BY s.id, b2.id DESC, bl.id DESC"
    )
    .select()
    .await?;
    let mut found = found_in(&rows)?;
    let project = crate::models::Project::find_or_fail(build.project_id).await?;
    let merged = merged_into_base(build, &project, &rejecting).await?;
    for (key, approval, snapshot_id) in merged.into_iter().chain(super::carried_chain::found(build, &project).await?) {
        if !found.iter().any(|(_, _, id)| *id == snapshot_id) {
            found.push((key, approval, snapshot_id));
        }
    }
    // An open comment thread blocks approving its snapshot (`reviews::review`): it needs an answer first.
    let keys: Vec<(String, String)> = found.iter().map(|(k, _, _)| k.clone()).collect();
    let mut open = Vec::new();
    for branch in &branches {
        open.extend(super::comments::open_on(build.project_id, branch, &keys).await?);
    }
    // A build-level note on the build's own branch holds every change (`comments::holds`).
    let noted = open.iter().any(|t| super::comments::is_build_level(t) && t.branch == build.branch);
    let blocked = |k: &(String, String)| noted || open.iter().any(|t| t.snapshot_name == k.0 && t.platform == k.1);
    // Grouped by the approval they carry: its approver and review.
    let mut by_approval: BTreeMap<(Option<i64>, Option<i64>), Vec<i64>> = BTreeMap::new();
    for (key, approval, snapshot_id) in found {
        if !blocked(&key) {
            by_approval.entry(approval).or_default().push(snapshot_id);
        }
    }
    let mut carried = config;
    for ((approved_by, review_id), ids) in by_approval {
        // An approver who may no longer approve here (on the "can't approve" list, no longer an approver, read-only,
        // gone; a token once the project stopped tokens approving) carries nothing: the change waits for review.
        if !super::approvers::still_approves(&project, approved_by, review_id).await? {
            continue;
        }
        db::query!("UPDATE snapshots SET review = 'approved', updated_at = now() WHERE id IN ({...ids})")
            .update()
            .await?;
        let snapshots = Snapshot::query().filter(Snapshot::id.is_in(ids)).get().await?;
        let refs: Vec<&Snapshot> = snapshots.iter().collect();
        super::baselines::record(build, &refs, approved_by, review_id, "carried").await?;
        carried += snapshots.len();
    }
    Ok(carried)
}

pub(super) type Found = ((String, String), (Option<i64>, Option<i64>), i64);

/// The build's added and changed snapshots whose content is identical to what a pull request merged into its base
/// branch approved, by that merge's approval (`baselines::record_merge`'s `merged` rows at its merge commit, which must
/// be in the build's history). Only an approval made over the base branch's own version before the merge (its newest
/// earlier row in the history, if it had one): one made over a version the base branch had moved past brings content
/// nobody compared with it (`stale_merges`). Not when the base branch, or the build's own branches (`rejecting`),
/// approved other content for the snapshot since (a later row; another merge's only when it's in the history too: a
/// branch's approved revert stands), nor when this content was rejected there after the merge's approval. Never for a
/// fork pull request's build (`from_fork`).
async fn merged_into_base(
    build: &Build,
    project: &crate::models::Project,
    rejecting: &[String],
) -> laravel::Result<Vec<Found>> {
    // A fork pull request's images come from code nobody reviewed: identical content still waits for a person
    if build.from_fork {
        return Ok(Vec::new());
    }
    let id = build.id;
    let base = super::baselines::base_branch(build, project).to_string();
    let history = super::baselines::ancestry(build);
    let mut rejecting = rejecting.to_vec();
    rejecting.push(base.clone());
    let rows = db::query!(
        "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, s.name, s.platform, bl.approved_by, bl.review_id \
         FROM snapshots s \
         JOIN builds b ON b.id = s.build_id \
         JOIN baselines bl ON bl.project_id = b.project_id AND bl.build_name = b.name AND bl.branch = {base} \
           AND bl.approval = 'merged' AND bl.mode = 'ci' AND bl.commit_sha IN ({...history}) \
           AND bl.name = s.name AND bl.platform = s.platform AND bl.environment = s.environment \
         JOIN snapshots ms ON ms.id = bl.snapshot_id AND ms.source_fingerprint = s.source_fingerprint \
         LEFT JOIN snapshots mb ON mb.id = ms.base_snapshot_id \
         LEFT JOIN LATERAL (SELECT ps.source_fingerprint FROM baselines prev \
             LEFT JOIN snapshots ps ON ps.id = prev.snapshot_id \
           WHERE prev.project_id = bl.project_id AND prev.build_name = bl.build_name AND prev.branch = {base} \
             AND prev.name = bl.name AND prev.platform = bl.platform AND prev.environment = bl.environment \
             AND prev.mode = 'ci' AND prev.id < bl.id AND prev.commit_sha IN ({...history}) \
           ORDER BY prev.id DESC LIMIT 1) before ON true \
         WHERE s.build_id = {id} AND s.platform <> 'visualci' AND s.review IS NULL AND NOT s.sourced \
           AND s.state IN ('added', 'changed') AND s.source_fingerprint <> '' \
           AND (before IS NULL OR before.source_fingerprint IS NOT DISTINCT FROM mb.source_fingerprint) \
           AND NOT EXISTS ( \
             SELECT 1 FROM baselines later LEFT JOIN snapshots ls ON ls.id = later.snapshot_id \
             WHERE later.project_id = bl.project_id AND later.build_name = bl.build_name \
               AND later.branch IN ({...rejecting}) \
               AND later.name = bl.name AND later.platform = bl.platform AND later.environment = bl.environment \
               AND later.mode = 'ci' AND later.id > bl.id AND later.build_id <> b.id \
               AND (later.approval <> 'merged' OR later.commit_sha IN ({...history})) \
               AND (ls.id IS NULL OR ls.source_fingerprint IS DISTINCT FROM s.source_fingerprint)) \
           AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s3 JOIN builds b3 ON b3.id = s3.build_id \
               JOIN reviews r3 ON r3.build_id = b3.id AND r3.action = 'reject' \
                 AND r3.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND b3.branch IN ({...rejecting}) \
               AND b3.environment = b.environment AND b3.mode = 'ci' AND b3.id <> b.id \
               AND s3.name = s.name AND s3.platform = s.platform AND s3.source_fingerprint = s.source_fingerprint \
               AND s3.review = 'rejected' AND r3.created_at > bl.created_at) \
         ORDER BY s.id, bl.id DESC"
    )
    .select()
    .await?;
    found_in(&rows)
}

/// The snapshots a carry query found, with the approval each carries.
pub(super) fn found_in(rows: &[laravel::db::AnyRow]) -> laravel::Result<Vec<Found>> {
    rows.iter()
        .map(|r| {
            let key = (r.try_get::<String>("name")?, r.try_get::<String>("platform")?);
            let approval = (r.try_get::<Option<i64>>("approved_by")?, r.try_get::<Option<i64>>("review_id")?);
            Ok((key, approval, r.try_get::<i64>("snapshot_id")?))
        })
        .collect()
}

/// The pull requests merged into the build's branch since its anchor (`anchor`, the build it's compared with: not yet
/// `build.base_build_id`, which the conclusion writes after this), by their head branches, each with its newest build
/// made before it merged (a branch name used again after the merge counts nothing later): merges at commits in the
/// build's history nearer than the anchor's (all of it with no anchor). Their visualci.yml approvals carry to the
/// build's item, as the branch's own do. A build's settings are compared with its anchor's, never through baselines, so
/// a merge commit whose first parent has an approved build of the suite compares the pull request's settings with
/// those from before it: DocSpring's pdf and jest suites asked for #1506's approved visualci.yml again on every main
/// build after it merged, while browser, whose build at the first parent waited for review, anchored on the pull
/// request's own build and didn't (9 Dec 2026).
async fn merged_since_anchor(build: &Build, anchor: Option<i64>) -> laravel::Result<Vec<(String, i64)>> {
    let history = super::baselines::ancestry(build);
    let anchor = match anchor {
        Some(id) => Build::find(id).await?,
        None => None,
    };
    let at = anchor.and_then(|a| history.iter().position(|c| *c == a.commit_sha)).unwrap_or(history.len());
    let nearer = &history[..at];
    if nearer.is_empty() {
        return Ok(Vec::new());
    }
    let (project_id, branch) = (build.project_id, build.branch.as_str());
    let rows = db::query!(
        "SELECT m.head_branch, MAX(b.id) AS upto FROM merges m \
         JOIN builds b ON b.project_id = m.project_id AND b.branch = m.head_branch AND b.created_at <= m.created_at \
         WHERE m.project_id = {project_id} AND m.base_branch = {branch} AND m.merge_commit IN ({...nearer}) \
           AND m.head_branch <> {branch} \
         GROUP BY m.head_branch ORDER BY upto DESC"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok((r.try_get::<String>("head_branch")?, r.try_get::<i64>("upto")?))).collect()
}

/// Carry an earlier approval of the build's "visualci.yml" item: one on the same branch, environment and suite, of the
/// same settings against the same base settings (the reviewer saw this very diff), made by a review that names it.
/// Only while every build of the branch since kept exactly those settings, unrejected (one that changed them, or went
/// back to settings no looser than its base and so had no item, means returning to them is reviewed again), nobody
/// rejected them on the branch since (a rejected item updated after the approval, a retry's recreated one included), nor
/// on the build's own branch when the approval is a merged pull request's, no comment thread on visualci.yml is open on
/// `branches`, and the approver still may. Only builds up to `upto` count (a merged pull request's, up to its merge).
/// The item keeps the review it carried (`meta.carried_review_id`), for the check. Returns 1 when it carried.
async fn carry_config(build: &Build, branches: &[String], upto: i64) -> laravel::Result<usize> {
    let (id, branches) = (build.id, branches.to_vec());
    let found = db::query!(
        "SELECT s.id, s.source_fingerprint, r.user_id, r.id AS review_id, b2.id AS approved_in, b2.branch AS approved_on \
         FROM snapshots s \
         JOIN snapshot_pages p ON p.snapshot_id = s.id AND p.position = 0 \
         JOIN builds b ON b.id = s.build_id \
         JOIN builds b2 ON b2.project_id = b.project_id AND b2.name = b.name AND b2.branch IN ({...branches}) \
           AND b2.environment = b.environment AND b2.mode = 'ci' AND b2.id < b.id AND b2.id <= {upto} \
         JOIN snapshots s2 ON s2.build_id = b2.id AND s2.name = s.name AND s2.platform = 'visualci' \
           AND s2.review = 'approved' AND s2.source_fingerprint = s.source_fingerprint \
         JOIN snapshot_pages p2 ON p2.snapshot_id = s2.id AND p2.position = 0 \
           AND p2.base_text_sha IS NOT DISTINCT FROM p.base_text_sha \
         JOIN reviews r ON r.build_id = b2.id AND r.action = 'approve' AND r.snapshot_ids @> jsonb_build_array(s2.id) \
         WHERE s.build_id = {id} AND s.platform = 'visualci' AND s.state = 'changed' AND s.review IS NULL \
           AND NOT EXISTS ( \
             SELECT 1 FROM builds b3 JOIN snapshots s3 ON s3.build_id = b3.id AND s3.name = s.name \
               AND s3.platform = 'visualci' \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND b3.branch IN (b2.branch, b.branch) \
               AND b3.environment = b.environment AND b3.mode = 'ci' AND b3.id <> b.id \
               AND ((b3.branch = b2.branch AND b3.id > b2.id AND b3.id < b.id AND b3.id <= {upto} AND b3.state = 'completed' \
                     AND (s3.source_fingerprint <> s.source_fingerprint OR s3.review IS NOT DISTINCT FROM 'rejected')) \
                 OR (s3.source_fingerprint = s.source_fingerprint AND s3.review = 'rejected' \
                     AND s3.updated_at > r.created_at))) \
         ORDER BY b2.id DESC, r.id DESC"
    )
    .select()
    .await?;
    let project = crate::models::Project::find_or_fail(build.project_id).await?;
    // The newest approval whose branch kept its settings since: a queue build's pull requests each have their own
    let mut kept = None;
    let mut gone_back = std::collections::HashSet::new();
    for row in found {
        // An older approval on a branch that went back since a newer one went back too
        if gone_back.contains(&row.try_get::<String>("approved_on")?) {
            continue;
        }
        let (settings, approved_in, approved_on) = (
            row.try_get::<String>("source_fingerprint")?,
            row.try_get::<i64>("approved_in")?,
            row.try_get::<String>("approved_on")?,
        );
        if kept_since(build, &project, (&approved_on, approved_in, upto), &settings).await? {
            kept = Some(row);
            break;
        }
        gone_back.insert(approved_on);
    }
    let Some(row) = kept else { return Ok(0) };
    let (snapshot_id, approved_by, review_id) =
        (row.try_get::<i64>("id")?, row.try_get::<Option<i64>>("user_id")?, row.try_get::<i64>("review_id")?);
    // An open thread on visualci.yml needs an answer before its settings are approved, as with any snapshot
    let config = [(super::snapshots::CONFIG_NAME.to_string(), super::snapshots::CONFIG_PLATFORM.to_string())];
    for branch in &branches {
        let open = super::comments::open_on(build.project_id, branch, &config).await?;
        if open.iter().any(|t| super::comments::holds(t, &build.branch)) {
            return Ok(0);
        }
    }
    if !super::approvers::still_approves(&project, approved_by, Some(review_id)).await? {
        return Ok(0);
    }
    db::query!(
        "UPDATE snapshots SET review = 'approved', updated_at = now(), \
           meta = meta || jsonb_build_object('carried_review_id', {review_id}) WHERE id = {snapshot_id}"
    )
    .update()
    .await?;
    Ok(1)
}

/// Whether every completed build of the approval's branch since it (`(branch, approved build, upto)`) that has no
/// visualci.yml item kept the approved settings (`settings`, the item's fingerprint). A build with no item hides no more
/// than its base: one compared with the approved build itself kept them (a merge queue build, compared with main, shows
/// them again: #761's journeys suite, 11 Dec 2026), and one that went back to stricter settings didn't. Its settings are
/// worked out again from its visualci.yml and the project's settings now: a project change since makes them differ,
/// which only waits for a review.
async fn kept_since(
    build: &Build,
    project: &crate::models::Project,
    (branch, after, upto): (&str, i64, i64),
    settings: &str,
) -> laravel::Result<bool> {
    let (project_id, name, environment, before) =
        (build.project_id, build.name.as_str(), build.environment.as_str(), build.id);
    // One build per distinct visualci.yml: the settings depend only on it and the project
    let ids: Vec<i64> = db::query!(
        "SELECT DISTINCT ON (b3.config::TEXT) b3.id FROM builds b3 WHERE b3.project_id = {project_id} AND b3.name = {name} AND b3.branch = {branch} \
           AND b3.environment = {environment} AND b3.mode = 'ci' AND b3.state = 'completed' \
           AND b3.id > {after} AND b3.id < {before} AND b3.id <= {upto} \
           AND NOT EXISTS (SELECT 1 FROM snapshots s3 WHERE s3.build_id = b3.id AND s3.platform = 'visualci')"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get::<i64>("id"))
    .collect::<laravel::Result<_>>()?;
    for id in ids {
        let Some(between) = Build::find(id).await? else { continue };
        let Ok(its) = super::build_settings::BuildSettings::new(project, &between) else { return Ok(false) };
        if super::compare::config_fingerprint(&its.review_settings()) != settings {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What a build carried, for its check: "Approved earlier on this branch by Ada Lovelace (build #12)", one line per
/// approval it carried (its visualci.yml's last), or `None` when it carried nothing.
///
/// # Errors
/// On a database error.
pub async fn summary(build_id: i64) -> laravel::Result<Option<String>> {
    let rows = db::query!(
        "SELECT DISTINCT ON (o.number, r.id) o.number, o.branch, COUNT(*) OVER (PARTITION BY o.number, r.id) AS n, \
           u.name AS approver, r.source, r.client_name, r.agent, r.token_name, r.agent_named, \
           bl.review_id IS NULL AND bl.approved_by IS NULL AS as_sent \
         FROM baselines bl \
         LEFT JOIN reviews r ON r.id = bl.review_id \
         LEFT JOIN builds o ON o.id = r.build_id \
         LEFT JOIN users u ON u.id = bl.approved_by \
         LEFT JOIN snapshots cs ON cs.id = bl.snapshot_id \
         WHERE bl.build_id = {build_id} AND bl.approval = 'carried' \
           AND NOT COALESCE(jsonb_exists(cs.meta, 'composed_prs'), false) \
         ORDER BY o.number, r.id"
    )
    .select()
    .await?;
    // A merge queue build's came from its queued pull requests
    let own = Build::find(build_id).await?.map(|b| b.branch).unwrap_or_default();
    let queued = super::merge_queue::queued_pr(&own).is_some();
    let place = if queued { "on its pull request" } else { "earlier on this branch" };
    let mut lines = Vec::new();
    for r in &rows {
        let n: i64 = r.try_get("n")?;
        let changes = if n == 1 { "1 change".to_string() } else { format!("{n} changes") };
        // A suite's first build approved them as it was sent (`first_build`): nobody to name
        if r.try_get::<bool>("as_sent")? {
            let whose = if queued { "its pull request's" } else { "this branch's" };
            lines.push(format!("{changes}: the baseline {whose} first build set."));
            continue;
        }
        // Another queue build's approval of the same diff
        let other = r
            .try_get::<Option<String>>("branch")?
            .filter(|b| queued && *b != own && b.starts_with("gh-readonly-queue/"));
        let place = match (other, r.try_get::<Option<i32>>("number")?) {
            (Some(_), Some(n)) => format!("on merge queue build #{n}"),
            _ => place.to_string(),
        };
        lines.push(format!("{changes} approved {place} by {}.", approved_by(r)?));
    }
    let config = db::query!(
        "SELECT o.number, o.branch, o.pr_number, u.name AS approver, r.source, r.client_name, r.agent, r.token_name, r.agent_named \
         FROM snapshots s JOIN reviews r ON r.id = (s.meta->>'carried_review_id')::bigint \
         LEFT JOIN builds o ON o.id = r.build_id LEFT JOIN users u ON u.id = r.user_id \
         WHERE s.build_id = {build_id} AND s.platform = 'visualci' AND s.review = 'approved' \
           AND NOT EXISTS (SELECT 1 FROM reviews r2 WHERE r2.build_id = s.build_id \
             AND r2.snapshot_ids @> jsonb_build_array(s.id))"
    )
    .select()
    .await?;
    for r in &config {
        // From a pull request merged into the branch (`merged_since_anchor`)
        let merged = !queued && r.try_get::<String>("branch")? != own;
        let place = match r.try_get::<Option<i32>>("pr_number")? {
            Some(n) if merged => format!("in pull request #{n}"),
            _ if merged => "in a merged pull request".to_string(),
            _ => place.to_string(),
        };
        lines.push(format!("visualci.yml approved {place} by {}.", approved_by(r)?));
    }
    Ok((!lines.is_empty()).then(|| lines.join(" ")))
}

/// Who made a carried approval, and in which build: "Ada Lovelace (build #12)".
fn approved_by(r: &db::AnyRow) -> laravel::Result<String> {
    let who = super::reviews::by_row(r)?.unwrap_or_else(|| "someone".to_string());
    let build = r.try_get::<Option<i32>>("number")?.map(|n| format!(" (build #{n})")).unwrap_or_default();
    Ok(format!("{who}{build}"))
}
