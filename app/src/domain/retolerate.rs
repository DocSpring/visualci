//! A finished build's changed pages, settled again against today's tolerance (`max_changed`, and its 4 px default for
//! screenshots; PDFs, text and JSON have no default, so without a `max_changed` they're never settled). A page's state
//! is decided when the build is compared, so a build compared before a tolerance applied (the 4 px default, Dec 2026)
//! still asks for a review of a change the rules now pass. This re-reads each changed page's stored diff with the
//! build's settings as they are now ([`super::diffs::state_of`], as comparing does), with no image work. A snapshot
//! left with no changed page is unchanged, and the build is recounted ([`super::processing::recount`]): one left with
//! no changes concludes unchanged and needs no review. Staff run it for many builds (the admin MCP's
//! `retolerate_build`), and a project's reviewers for one (MCP's `recompare_build`, sc-12763). Only builds still waiting
//! for a review, so never one whose pull request closed or merged (`closing`), and only snapshots nobody has reviewed
//! yet: a decision made stands.

use laravel::db;
use laravel::model::update;

use super::build_settings::BuildSettings;
use crate::models::{Build, Diff, Project, Snapshot, SnapshotPage};

/// What one build's settling changed.
#[derive(Debug, serde::Serialize)]
pub struct Settled {
    /// Pages now within tolerance.
    pub pages: usize,
    /// Snapshots left with no changed page, now unchanged.
    pub snapshots: Vec<String>,
    /// The build's conclusion and review state afterwards.
    pub conclusion: Option<String>,
    pub review_state: String,
}

/// Settle `build`'s changed pages against today's tolerance, or say why it can't be: only a completed build waiting
/// for a review. With `dry_run`, count what would change and change nothing.
///
/// # Errors
/// `Ok(Err(message))` for a build that isn't waiting for a review, or whose stored settings no longer read;
/// `Err` on a database error.
pub async fn apply(project: &Project, build: Build, dry_run: bool) -> laravel::Result<Result<Settled, String>> {
    // One transaction, under the build's advisory lock, as reviews take it: a review can't land between the check and
    // the writes, and a failure part-way leaves the build as it was. Inside another transaction it's a savepoint.
    let id = build.id;
    db::transaction(async move |_| locked(project, id, dry_run).await).await
}

async fn locked(project: &Project, id: i64, dry_run: bool) -> laravel::Result<Result<Settled, String>> {
    super::processing::lock(id).await?;
    let build = Build::find_or_fail(id).await?;
    if build.state != "completed" || build.review_state != "pending" {
        let now = if build.state == "completed" {
            format!("{}, not waiting for a review", build.review_state.replace('_', " "))
        } else {
            build.state.clone()
        };
        return Ok(Err(format!(
            "only a completed build waiting for a review can be compared again; build {} is {now}",
            build.number
        )));
    }
    let settings = match BuildSettings::new(project, &build) {
        Ok(settings) => settings,
        Err(e) => return Ok(Err(format!("build {}'s settings don't read: {e}", build.number))),
    };
    let (mut pages, mut snapshots) = (0, Vec::new());
    for snapshot in super::snapshots::of_build(build.id).await? {
        if snapshot.state != "changed" || snapshot.sourced || snapshot.review.is_some() {
            continue;
        }
        let tolerated = tolerated_pages(&snapshot, settings.max_changed(&snapshot)).await?;
        if tolerated.is_empty() {
            continue;
        }
        let left = SnapshotPage::query()
            .filter(SnapshotPage::snapshot_id.eq(snapshot.id) & SnapshotPage::state.eq("changed"))
            .count()
            .await?;
        pages += tolerated.len();
        let unchanged = usize::try_from(left).unwrap_or(usize::MAX) == tolerated.len();
        if unchanged {
            snapshots.push(snapshot.name.clone());
        }
        if dry_run {
            continue;
        }
        for mut page in tolerated {
            update!(page { state: "within_tolerance".to_string() }).await?;
        }
        // The build page rereads the rows changed since its last read (sc-10101)
        let id = snapshot.id;
        if unchanged {
            db::query!("UPDATE snapshots SET state = 'unchanged', updated_at = now() WHERE id = {id}").update().await?;
        } else {
            db::query!("UPDATE snapshots SET updated_at = now() WHERE id = {id}").update().await?;
        }
    }
    let build = if dry_run || pages == 0 { build } else { super::processing::recount(build).await? };
    if !dry_run && pages > 0 {
        let (id, number, count) = (build.id, build.number, pages);
        tracing::info!(build_id = id, number, pages = count, "build settled again against today's tolerance");
    }
    Ok(Ok(Settled { pages, snapshots, conclusion: build.conclusion, review_state: build.review_state }))
}

/// How many of `build_id`'s snapshots are in each state (`changed`, `unchanged` and the rest).
///
/// # Errors
/// On a database error.
pub async fn counts(build_id: i64) -> laravel::Result<serde_json::Map<String, serde_json::Value>> {
    let rows = db::query!(
        "SELECT state, COUNT(*) AS n FROM snapshots WHERE build_id = {build_id} GROUP BY state ORDER BY state"
    )
    .select()
    .await?;
    let mut counts = serde_json::Map::new();
    for r in rows {
        counts.insert(r.try_get::<String>("state")?, serde_json::json!(r.try_get::<i64>("n")?));
    }
    Ok(counts)
}

/// Completed builds still waiting for a review with a changed page that has a diff (in `project_id`, or every
/// project's), oldest first, after the build `after` (0 for the start), at most `limit`. Builds whose changes are real
/// stay pending, so a batch goes on past the last one it checked rather than starting at the oldest again.
///
/// # Errors
/// On a database error.
pub async fn pending(project_id: Option<i64>, after: i64, limit: i64) -> laravel::Result<Vec<i64>> {
    let rows = db::query!(
        "SELECT b.id FROM builds b WHERE b.state = 'completed' AND b.review_state = 'pending' \
           AND ({project_id}::bigint IS NULL OR b.project_id = {project_id}) AND b.id > {after} \
           AND EXISTS (SELECT 1 FROM snapshots s JOIN snapshot_pages p ON p.snapshot_id = s.id \
             WHERE s.build_id = b.id AND s.state = 'changed' AND p.state = 'changed' AND p.op = 'changed' \
               AND p.diff_id IS NOT NULL) \
         ORDER BY b.id LIMIT {limit}"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get("id")).collect()
}

/// `snapshot`'s changed pages whose stored diff `max_changed` now allows. A page that changed size always counts,
/// as when comparing.
async fn tolerated_pages(
    snapshot: &Snapshot,
    max_changed: Option<visualci_core::tolerance::MaxChanged>,
) -> laravel::Result<Vec<SnapshotPage>> {
    if max_changed.is_none() {
        return Ok(Vec::new());
    }
    let changed = SnapshotPage::query()
        .filter(
            SnapshotPage::snapshot_id.eq(snapshot.id)
                & SnapshotPage::state.eq("changed")
                & SnapshotPage::op.eq("changed"),
        )
        .get()
        .await?;
    let mut tolerated = Vec::new();
    for page in changed {
        let Some(diff_id) = page.diff_id else { continue };
        let diff = Diff::find_or_fail(diff_id).await?;
        if super::diffs::state_of(&diff, max_changed) == "within_tolerance" {
            tolerated.push(page);
        }
    }
    Ok(tolerated)
}
