//! Merge commits: a subset CI build at a merge commit takes what the merged pull requests changed there without a
//! review from their own builds ([`from_merges`]), approves what they approved ([`approve_merged`]), and waits for
//! their head builds to finish ([`MERGE_WAIT_MINUTES`], [`wake_merge_builds`]). A pull request's build also waits for
//! its base branch's build ([`wait_for_base`]).

use super::*;

/// What a subset CI build at a merge commit takes from the pull requests merged there instead of carrying its
/// baselines forward ([`from_merges`]).
#[derive(Default)]
pub(super) struct FromMerges {
    /// The snapshots they changed or added without a review: carried in place of the baseline, compared with it.
    pub(super) carried: HashMap<Key, Snapshot>,
    /// The baselines they removed without a review.
    pub(super) removed: HashSet<Key>,
    /// Document bases drawn the way the pull request's render was ([`redraw_like`]).
    pub(super) bases: HashMap<Key, Snapshot>,
    /// The pull request build each of those came from: the one that sent that version.
    pub(super) from: HashMap<Key, i64>,
    /// Those builds, in the order they were first used.
    pub(super) builds: Vec<Build>,
    pub(super) warnings: Vec<String>,
    /// A pull request's build at its head commit is still running: the build waits for it ([`MERGE_WAIT_MINUTES`]).
    pub(super) waiting: bool,
    /// It waited that long in vain and took an earlier build's versions: it waits for a review whatever they are.
    pub(super) hold: bool,
    /// Every snapshot a merged pull request's build said something about (changed, removed, unchanged, approved or
    /// failed): there the pull request's head stands, and the branch's own unreviewed version of it doesn't carry
    /// (`reruns::unreviewed_carry`).
    pub(super) touched: HashSet<Key>,
}

/// How long a CI build at a merge commit waits for a merged pull request's build at its head commit to finish before
/// it takes the pull request's newest finished build instead (and waits for a review). Well within
/// [`GIVE_UP_AFTER_HOURS`]; while it waits, the sweep runs it again every few minutes ([`RESTART_AFTER_MINUTES`]),
/// and the head build's finishing runs it at once ([`wake_merge_builds`]).
pub const MERGE_WAIT_MINUTES: i32 = 60;

/// The CI builds at merge commits that wait for this build, a merged pull request's build at its head commit
/// ([`from_merges`]): run them again now it has finished.
pub(super) async fn wake_merge_builds(build_id: i64) -> laravel::Result<()> {
    let waiting: Vec<i64> = db::query!(
        "SELECT w.id FROM builds b \
         JOIN merges m ON m.project_id = b.project_id AND m.head_branch = b.branch AND m.head_sha = b.commit_sha \
         JOIN builds w ON w.project_id = m.project_id AND w.branch = m.base_branch AND w.commit_sha = m.merge_commit \
           AND w.mode = 'ci' AND w.name = b.name AND w.environment = b.environment AND w.state = 'processing' \
         WHERE b.id = {build_id} AND b.mode = 'ci'"
    )
    .select_as()
    .await?;
    for id in waiting {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
    }
    Ok(())
}

/// Whether a pull request's (or another branch's) build should wait before it's compared: its base branch's CI build
/// of a commit in its history nearer than the anchor's is still processing, or still coming in (main's CI
/// often uploads after a pull request's). Comparing now would take an older anchor
/// and show the base branch's newer changes as the branch's own: build #3757 was compared with main's #3736 while
/// main's build of the commit it was based on, with #563's changes, was still processing (9 Dec 2026). It waits at
/// most [`MERGE_WAIT_MINUTES`] after the build came in, then compares with the anchor it has (its page names it);
/// the base build's finishing runs it again at once ([`wake_waiting_on_base`]). It records the build it waits for
/// (`builds.waiting_for_build_id`), the oldest of them, so `/status` counts it apart from the builds being processed
/// and its check says so; the first time, its check is posted again ("Waiting for main's build #N").
pub(super) async fn wait_for_base(
    build: &Build,
    project: &crate::models::Project,
    anchor: Option<&Build>,
) -> laravel::Result<bool> {
    let base = Box::pin(base_still_processing(build, project, anchor)).await?;
    let id = build.id;
    let changed: Option<i64> = db::query!(
        "UPDATE builds SET waiting_for_build_id = {base}, \
           waited_until = CASE WHEN waiting_for_build_id IS NOT NULL THEN now() ELSE waited_until END \
         WHERE id = {id} AND waiting_for_build_id IS DISTINCT FROM {base} RETURNING id"
    )
    .scalar()
    .await?;
    if base.is_some() {
        tracing::info!(build_id = id, base = base, "waiting for the base branch's build of the suite");
        // Only the check's text depends on it: a failure to post it mustn't fail the build
        if changed.is_some()
            && let Err(e) = Box::pin(crate::events::BuildChanged { build_id: id }.dispatch().into_future()).await
        {
            tracing::warn!(build_id = id, error = %e, "couldn't post the check of a build waiting for its base");
        }
    }
    Ok(base.is_some())
}

/// [`wait_for_base`]'s test: the oldest base branch build it should wait for, if any.
async fn base_still_processing(
    build: &Build,
    project: &crate::models::Project,
    anchor: Option<&Build>,
) -> laravel::Result<Option<i64>> {
    let base = baselines::base_branch(build, project);
    if build.mode != "ci" || build.branch == base || build.branch == project.default_branch {
        return Ok(None);
    }
    let commits = baselines::ancestry(build);
    // Only commits nearer than the anchor's (the build it copied from, if it sent nothing): an older one's build
    // couldn't change what it's compared with
    let observed = match anchor {
        Some(a) => Some(Box::pin(baselines::observed(a)).await?),
        None => None,
    };
    let nearer = observed.and_then(|a| commits.iter().position(|c| *c == a.commit_sha)).unwrap_or(commits.len());
    let commits = &commits[..nearer];
    if commits.is_empty() {
        return Ok(None);
    }
    let (project_id, name, environment) = (build.project_id, build.name.as_str(), build.environment.as_str());
    let (id, minutes, default) = (build.id, MERGE_WAIT_MINUTES, project.default_branch.as_str());
    let waiting: Option<i64> = db::query!(
        "SELECT b.id FROM builds w JOIN builds b ON b.project_id = {project_id} AND b.name = {name} \
             AND b.environment = {environment} AND b.mode = 'ci' AND b.id <> {id} \
             AND (b.state = 'processing' OR (b.state = 'receiving' AND b.created_at > now() - make_interval(mins => {minutes}))) \
             AND b.branch IN ({base}, {default}) AND b.commit_sha IN ({...commits}) \
         WHERE w.id = {id} AND COALESCE(w.finalized_at, w.created_at) > now() - make_interval(mins => {minutes}) \
         ORDER BY b.created_at, b.id LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(waiting)
}

/// The CI builds on other branches waiting for this one, a base branch's build of a commit in their history
/// ([`wait_for_base`]): run them again now it has finished.
pub(super) async fn wake_waiting_on_base(build_id: i64) -> laravel::Result<()> {
    let waiting: Vec<i64> = db::query!(
        "SELECT w.id FROM builds b \
         JOIN projects p ON p.id = b.project_id \
         JOIN builds w ON w.project_id = b.project_id AND w.name = b.name AND w.environment = b.environment \
           AND w.mode = 'ci' AND w.state = 'processing' AND w.branch <> b.branch AND w.id <> b.id \
           AND (w.commit_sha = b.commit_sha OR w.parent_commits @> jsonb_build_array(b.commit_sha)) \
         WHERE b.id = {build_id} AND b.mode = 'ci' AND (b.branch = p.default_branch OR b.branch = w.base_branch)"
    )
    .select_as()
    .await?;
    for id in waiting {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
    }
    Ok(())
}

/// A version a merged pull request approved after its merge was recorded (so `record_merge` didn't copy it), carried
/// as a change at the merge commit, is approved here too: its pull request approved that exact content, so it needs no
/// second review. The approval is recorded under the pull request's review (who approved it, and when).
pub(super) async fn approve_merged(build: &Build, merge: &FromMerges) -> laravel::Result<()> {
    let id = build.id;
    for ((name, platform), theirs) in &merge.carried {
        if theirs.review.as_deref() != Some("approved") {
            continue;
        }
        let (name, platform) = (name.as_str(), platform.as_str());
        let row = Snapshot::query()
            .filter(Snapshot::build_id.eq(id) & Snapshot::name.eq(name) & Snapshot::platform.eq(platform))
            .first()
            .await?;
        let Some(mut row) = row.filter(|r| is_change(r) && r.review.as_deref() != Some("approved")) else { continue };
        let theirs_id = theirs.id;
        let by = db::query!(
            "SELECT approved_by, review_id FROM baselines WHERE snapshot_id = {theirs_id} ORDER BY id DESC LIMIT 1"
        )
        .select()
        .await?;
        let (approved_by, review_id): (Option<i64>, Option<i64>) = match by.first() {
            Some(r) => (r.try_get("approved_by")?, r.try_get("review_id")?),
            None => (None, None),
        };
        // Only while its approver may still approve here, as for a carried approval
        let project = crate::models::Project::find_or_fail(build.project_id).await?;
        if !crate::domain::approvers::still_approves(&project, approved_by, review_id).await? {
            continue;
        }
        baselines::record(build, &[&row], approved_by, review_id, "merged").await?;
        let review = Some("approved".to_string());
        update!(row { review }).await?;
    }
    Ok(())
}

/// A pull request's version of a snapshot holds what the baseline does: the same fingerprint and settings. A document's
/// render may differ (another renderer drew it); its fingerprint says whether the document did.
fn same_as_base(theirs: &Snapshot, base: &Snapshot) -> bool {
    let mut theirs = theirs.clone();
    theirs.render_id = base.render_id;
    groups::same_content(&theirs, base)
}

fn display_key(key: &Key) -> String {
    if key.1.is_empty() { key.0.clone() } else { format!("{} ({})", key.0, key.1) }
}

/// At a merge commit, a subset CI build's snapshots that CI skipped are the merged pull requests': their jobs ran on
/// their branches (CI skips them here, their inputs unchanged since). What a pull request itself changed, added or
/// removed there without a review comes from its builds up to its head commit (`baselines::merged_snapshots`), to be
/// compared with this branch's baseline and wait for a review here, instead of the old baseline silently standing
/// (DocSpring PR #1326, builds 147 and 159). Only snapshots carried because CI skipped them: never one the build sent,
/// nor one in a group or manifest the client matched with the baseline, which shows the merge commit holds the
/// baseline. With several pull requests merged at one commit, each counts for its own; where two disagree, the newest
/// merge's version stands and the build says so.
pub(super) async fn from_merges(
    build: &Build,
    carry: &groups::Carry,
    sent: &HashSet<Key>,
    base_snapshots: &HashMap<Key, Snapshot>,
) -> laravel::Result<FromMerges> {
    let mut out = FromMerges::default();
    if !build.subset {
        return Ok(out);
    }
    let mut failed: Vec<String> = Vec::new();
    for pr in baselines::merged_prs(build).await? {
        if let Some(unfinished) = &pr.unfinished {
            let (id, minutes) = (build.id, MERGE_WAIT_MINUTES);
            let still_waiting: Option<bool> = db::query!(
                "SELECT COALESCE(finalized_at, created_at) > now() - make_interval(mins => {minutes}) FROM builds \
                 WHERE id = {id}"
            )
            .scalar()
            .await?;
            if still_waiting.unwrap_or(false) {
                out.waiting = true;
                return Ok(out);
            }
            let used = pr.build.as_ref().map_or_else(
                || "none of its builds".to_string(),
                |b| format!("build #{}, of an earlier commit", b.number),
            );
            out.warnings.push(format!(
                "Build #{} of {}, at the pull request's last commit, hadn't finished {MERGE_WAIT_MINUTES} minutes \
                 after this build, so what the pull request merged at this commit is taken from {used}, and this \
                 build waits for a review.",
                unfinished.number, pr.head_branch
            ));
            out.hold = true;
        }
        if pr.build.is_none() {
            continue;
        }
        let mut theirs: Vec<(Key, Snapshot)> = baselines::merged_snapshots(build, &pr).await?.into_iter().collect();
        theirs.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, theirs) in theirs {
            // An approved version is carried too: one `record_merge` copied is the baseline already (same as base,
            // below), and one approved after the merge is approved here as well (`approve_merged`).
            if sent.contains(&key) || carry.covers(&key.0) {
                continue;
            }
            out.touched.insert(key.clone());
            // The build that sent this version (or compared it), which the build's warnings name.
            let source = match out.builds.iter().find(|b| b.id == theirs.build_id) {
                Some(b) => b.clone(),
                None => {
                    let b = Build::find_or_fail(theirs.build_id).await?;
                    out.builds.push(b.clone());
                    b
                }
            };
            let base = base_snapshots.get(&key);
            let removal = match theirs.state.as_str() {
                "changed" | "added" if !base.is_some_and(|b| same_as_base(&theirs, b)) => false,
                "removed" if base.is_some() => true,
                "failed" => {
                    failed.push(format!("{} (build #{} of {})", display_key(&key), source.number, source.branch));
                    continue;
                }
                _ => continue,
            };
            if let Some(other) = out.from.get(&key).and_then(|id| out.builds.iter().find(|b| b.id == *id)) {
                let agree = if removal {
                    out.removed.contains(&key)
                } else {
                    out.carried.get(&key).is_some_and(|o| same_as_base(&theirs, o))
                };
                if !agree {
                    out.warnings.push(format!(
                        "{} differs between build #{} of {} and build #{} of {}, pull requests both merged at this \
                         commit: this build takes #{}'s, from the later merge.",
                        display_key(&key),
                        other.number,
                        other.branch,
                        source.number,
                        source.branch,
                        other.number
                    ));
                }
                continue;
            }
            out.from.insert(key.clone(), source.id);
            if removal {
                out.removed.insert(key);
            } else {
                out.carried.insert(key, theirs);
            }
        }
    }
    if !failed.is_empty() {
        out.warnings.push(format!(
            "{} failed in the pull request merged at this commit, so {} this branch's baseline here: {}.",
            if failed.len() == 1 { "One snapshot" } else { "Some snapshots" },
            if failed.len() == 1 { "it keeps" } else { "they keep" },
            failed.join(", ")
        ));
    }
    Ok(out)
}

/// The base branch's build a pull request's build is waiting for ([`wait_for_base`]), while that build is unfinished.
///
/// # Errors
/// On a database error.
pub async fn waiting_base(build: &Build) -> laravel::Result<Option<Build>> {
    if build.state != "processing" {
        return Ok(None);
    }
    let Some(id) = build.waiting_for_build_id else { return Ok(None) };
    Ok(Build::find(id).await?.filter(|b| matches!(b.state.as_str(), "receiving" | "processing")))
}
