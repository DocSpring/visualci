//! A pull request build's changes that its base branch already has: the build was compared with the base branch as it
//! was when the branch left it, and the base branch approved the same versions since. Rebasing drops them. Four of
//! VisualCI's own pull request builds showed 60 to 76 such changes in one day, among the few of their own (9 Dec 2026).
//! Counted apart from the pull request's own changes, and approved as main's when the build concludes ([`settle`]):
//! nobody has to approve again what main approved already (#667's builds 4477 and 4492 waited on 4 such install-md
//! changes alone, 9 Dec 2026).

use std::collections::HashMap;

use laravel::db;

use super::baselines::base_branch;
use crate::models::{Build, Project, Snapshot};

/// The base branch's build that already has a change: the newest approved CI build of the suite there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OnMain {
    pub branch: String,
    pub build: i32,
}

impl OnMain {
    /// "Already on main (build #3768)", the snapshot's row label on the build page (its group's (?) says what to do).
    #[must_use]
    pub fn label(&self) -> String {
        format!("Already on {} (build #{})", self.branch, self.build)
    }

    /// The build's line, for its page and check: "12 of these changes are already on main (build #3768): rebase to
    /// drop them.", or, once they're approved as main's, "…, approved there."
    #[must_use]
    pub fn line(&self, count: usize, changes: usize, approved: bool) -> String {
        let (one, many) = if approved {
            (", approved there.", ", approved there.")
        } else {
            (": rebase to drop it.", ": rebase to drop them.")
        };
        let at = format!("already on {} (build #{})", self.branch, self.build);
        match (count, changes) {
            (1, 1) => format!("This change is {at}{one}"),
            (1, _) => format!("1 of these changes is {at}{one}"),
            (n, c) if n == c => format!("These {n} changes are {at}{many}"),
            (n, _) => format!("{n} of these changes are {at}{many}"),
        }
    }
}

/// The build's changes (changed, added or removed snapshots) that the base branch already had when the build came in:
/// its newest approved CI build then, older than this one and not built on this build's commit (a merged pull
/// request's own builds aren't measured against its merge), has the same content (by fingerprint) or the same removal,
/// and what the change was compared with isn't this branch's own version (a base branch build's, or a merged pull
/// request's or its queue build's that the base branch took): a change over the pull request's own earlier approved
/// version, a revert, is its own. Empty for a
/// build on its base branch, a merge queue build (it can't be rebased), and one that isn't a completed CI build.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, OnMain>> {
    if build.state != "completed" {
        return Ok(HashMap::new());
    }
    let Some((on, _, ids)) = found(build).await? else { return Ok(HashMap::new()) };
    Ok(ids.into_iter().map(|i| (i, on.clone())).collect())
}

/// [`of_build`]'s changes, whatever the build's state, with the base branch's build that has them (its id).
async fn found(build: &Build) -> laravel::Result<Option<(OnMain, i64, Vec<i64>)>> {
    if build.mode != "ci" || super::merge_queue::queue_base(&build.branch).is_some() {
        return Ok(None);
    }
    let Some(project) = Project::find(build.project_id).await? else { return Ok(None) };
    let branch = base_branch(build, &project);
    if build.branch == branch {
        return Ok(None);
    }
    let Some(newest) = newest_on(build, branch).await? else { return Ok(None) };
    let (id, main_id, own, config) = (build.id, newest.id, build.branch.as_str(), super::snapshots::CONFIG_PLATFORM);
    // What each change was compared with: a version from anywhere but this branch, which main has since replaced. Main's
    // version of a snapshot a merged pull request changed is that pull request's own, or its merge queue build's
    // (`baselines::record_merge`): build #3903's 8 settings changes were compared with #575's queue build 3838, and
    // only its 8 added snapshots were counted (9 Dec 2026). A change over this branch's own earlier version, a revert,
    // is its own.
    let ids: Vec<i64> = db::query!(
        "SELECT s.id FROM effective_snapshots s \
         LEFT JOIN snapshots bs ON bs.id = s.base_snapshot_id \
         LEFT JOIN builds bb ON bb.id = bs.build_id \
         LEFT JOIN effective_snapshots m ON m.build_id = {main_id} AND m.name = s.name AND m.platform = s.platform \
           AND m.state <> 'removed' \
         WHERE s.build_id = {id} AND s.platform <> {config} \
           AND (bb.branch <> {own} OR (s.state = 'added' AND bs.id IS NULL)) \
           AND ((s.state IN ('changed', 'added') AND s.source_fingerprint <> '' \
                 AND m.source_fingerprint = s.source_fingerprint) \
             OR (s.state = 'removed' AND m.id IS NULL))"
    )
    .select_as()
    .await?;
    if ids.is_empty() {
        return Ok(None);
    }
    Ok(Some((OnMain { branch: branch.to_string(), build: newest.number }, main_id, ids)))
}

/// The base branch's newest approved CI build of the build's suite when the build came in: older than it, not built on
/// its commit (a merged pull request's own builds aren't measured against its merge), and not what it compared with.
async fn newest_on(build: &Build, branch: &str) -> laravel::Result<Option<Build>> {
    let (project_id, name, environment) = (build.project_id, build.name.as_str(), build.environment.as_str());
    let (id, commit) = (build.id, build.commit_sha.as_str());
    let newest: Option<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND mode = 'ci' AND state = 'completed' AND branch = {branch} AND covered_by_build_id IS NULL \
           AND review_state IN ('approved', 'auto_approved') AND id < {id} AND commit_sha <> {commit} \
           AND NOT parent_commits @> jsonb_build_array({commit}::text) ORDER BY id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    Ok(newest.filter(|n| Some(n.id) != build.base_build_id))
}

/// Approve the build's "visualci.yml" item when its settings are exactly those of the base branch's newest approved
/// build ([`newest_on`]): the pull request only shows settings main approved since it left main (#765's journeys build
/// 5282, compared with main from before #761, asked for #761's approved settings again, 11 Dec 2026). The item's
/// `meta.on_main_build` names that build for the check, and `meta.on_main_build_id` lets a later rejection of it
/// withdraw the approval (`inherited::unsettle_on_rejection`). Not while a thread on visualci.yml is open on the branch,
/// nor in a build with a failed snapshot.
async fn settle_config(build: &Build) -> laravel::Result<()> {
    if build.mode != "ci" || super::merge_queue::queue_base(&build.branch).is_some() {
        return Ok(());
    }
    let id = build.id;
    let failed: Option<i32> =
        db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' LIMIT 1").scalar().await?;
    if failed.is_some() {
        return Ok(());
    }
    let item = Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id) & Snapshot::platform.eq(super::snapshots::CONFIG_PLATFORM))
        .first()
        .await?;
    let Some(item) = item.filter(|i| i.state == "changed" && i.review.is_none()) else { return Ok(()) };
    let Some(project) = Project::find(build.project_id).await? else { return Ok(()) };
    let branch = base_branch(build, &project);
    if build.branch == branch {
        return Ok(());
    }
    let Some(newest) = newest_on(build, branch).await? else { return Ok(()) };
    let Ok(theirs) = super::build_settings::BuildSettings::new(&project, &newest) else { return Ok(()) };
    if super::compare::config_fingerprint(&theirs.review_settings()) != item.source_fingerprint {
        return Ok(());
    }
    let keys = [(item.name.clone(), item.platform.clone())];
    let open = super::comments::open_on(build.project_id, &build.branch, &keys).await?;
    if open.iter().any(|t| super::comments::holds(t, &build.branch)) {
        return Ok(());
    }
    let (item_id, number, main_id) = (item.id, newest.number, newest.id);
    db::query!(
        "UPDATE snapshots SET review = 'approved', updated_at = now(), \
           meta = meta || jsonb_build_object('on_main_build', {number}, 'on_main_build_id', {main_id}) \
         WHERE id = {item_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Who approved main's version, with which review, in which build.
type Approval = (Option<i64>, Option<i64>, i64);

/// Approve the build's changes main already has ([`of_build`]), as main's, and its visualci.yml item when its settings
/// are main's ([`settle_config`]): each with the approval of main's version (its
/// newest baseline row there, up to main's build that has it), recorded as `inherited` from that row's build, so a
/// later rejection of that build withdraws them (`inherited::unsettle_on_rejection`). A change with no such row waits. Runs once, in the conclusion's
/// transaction, after the branch's own carried approvals and before the build concludes; a build whose every change is
/// main's concludes approved. As with carried approvals, a build with a failed snapshot settles nothing, and a change
/// under an open comment thread (or any, under a note on the build's branch) or whose approver may no longer approve
/// here waits for review. Returns how many it approved.
///
/// # Errors
/// On a database error.
pub async fn settle(build: &Build) -> laravel::Result<usize> {
    settle_config(build).await?;
    let Some((on, main_id, ids)) = found(build).await? else { return Ok(0) };
    let id = build.id;
    let failed: Option<i32> =
        db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' LIMIT 1").scalar().await?;
    if failed.is_some() {
        return Ok(0);
    }
    let snapshots: Vec<Snapshot> = Snapshot::query()
        .filter(Snapshot::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .filter(|s| s.review.is_none() && !s.sourced)
        .collect();
    if snapshots.is_empty() {
        return Ok(0);
    }
    let keys: Vec<(String, String)> = snapshots.iter().map(|s| (s.name.clone(), s.platform.clone())).collect();
    let open = super::comments::open_on(build.project_id, &build.branch, &keys).await?;
    let noted = open.iter().any(|t| super::comments::is_build_level(t) && t.branch == build.branch);
    let blocked = |s: &Snapshot| noted || open.iter().any(|t| t.snapshot_name == s.name && t.platform == s.platform);
    // Main's approval of each: its newest baseline row there, up to main's build that has it. A change with none (no
    // approval to name) waits for review.
    let (project_id, suite) = (build.project_id, build.name.as_str());
    let names: Vec<String> = keys.iter().map(|k| k.0.clone()).collect();
    let branch = on.branch.as_str();
    let rows = db::query!(
        "SELECT DISTINCT ON (name, platform, environment) name, platform, environment, approved_by, review_id, build_id \
         FROM baselines WHERE project_id = {project_id} AND build_name = {suite} AND branch = {branch} \
           AND build_id <= {main_id} AND approval <> 'inherited' AND name IN ({...names}) \
         ORDER BY name, platform, environment, id DESC"
    )
    .select()
    .await?;
    let mut approval_of = HashMap::new();
    for r in rows {
        let key: (String, String, String) = (r.try_get("name")?, r.try_get("platform")?, r.try_get("environment")?);
        let approval: Approval = (r.try_get("approved_by")?, r.try_get("review_id")?, r.try_get("build_id")?);
        approval_of.insert(key, approval);
    }
    // Grouped by the approval they take, and the build it's from: rejecting that build withdraws them
    // (`inherited::unsettle_on_rejection`)
    let mut by_approval: std::collections::BTreeMap<Approval, Vec<&Snapshot>> = std::collections::BTreeMap::new();
    for s in snapshots.iter().filter(|s| !blocked(s)) {
        let key = (s.name.clone(), s.platform.clone(), s.environment.clone());
        if let Some(approval) = approval_of.get(&key) {
            by_approval.entry(*approval).or_default().push(s);
        }
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let mut settled = 0;
    for ((approved_by, review_id, from), group) in by_approval {
        // An approver who may no longer approve here: the change waits for review
        if !super::approvers::still_approves(&project, approved_by, review_id).await? {
            continue;
        }
        let ids: Vec<i64> = group.iter().map(|s| s.id).collect();
        db::query!("UPDATE snapshots SET review = 'approved', updated_at = now() WHERE id IN ({...ids})")
            .update()
            .await?;
        super::baselines::record(build, &group, approved_by, review_id, "inherited").await?;
        db::query!(
            "UPDATE baselines SET inherited_from_build_id = {from} \
             WHERE build_id = {id} AND approval = 'inherited' AND inherited_from_build_id IS NULL"
        )
        .update()
        .await?;
        settled += group.len();
    }
    Ok(settled)
}

/// The build's line ("12 of these changes are already on main (build #3768): rebase to drop them."), or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build: &Build) -> laravel::Result<Option<String>> {
    let changes = line(build, &of_build(build).await?).await?;
    let id = build.id;
    let config: Option<i32> = db::query!(
        "SELECT (meta->>'on_main_build')::int FROM snapshots WHERE build_id = {id} AND platform = 'visualci' \
           AND review = 'approved' AND jsonb_exists(meta, 'on_main_build') \
           AND NOT EXISTS (SELECT 1 FROM reviews r WHERE r.build_id = {id} AND r.snapshot_ids @> jsonb_build_array(snapshots.id))"
    )
    .scalar()
    .await?;
    let config = match config {
        Some(n) => Project::find(build.project_id).await?.map(|p| {
            format!("visualci.yml's settings are already on {} (build #{n}), approved there.", base_branch(build, &p))
        }),
        None => None,
    };
    let lines: Vec<String> = changes.into_iter().chain(config).collect();
    Ok((!lines.is_empty()).then(|| lines.join(" ")))
}

/// [`summary`] from what [`of_build`] found, for a caller that has it already.
///
/// # Errors
/// On a database error.
pub async fn line(build: &Build, found: &HashMap<i64, OnMain>) -> laravel::Result<Option<String>> {
    let Some(on) = found.values().next() else { return Ok(None) };
    let all = super::snapshots::of_build(build.id).await?;
    let changes = all
        .iter()
        .filter(|s| super::snapshots::is_change(s) && s.platform != super::snapshots::CONFIG_PLATFORM)
        .count();
    let approved = all.iter().filter(|s| found.contains_key(&s.id)).all(|s| s.review.as_deref() == Some("approved"));
    Ok(Some(on.line(found.len(), changes.max(found.len()), approved)))
}
