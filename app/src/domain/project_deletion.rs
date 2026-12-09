//! Deleting a project (an organization's admins, in the web app or with the MCP tool `delete_project`), restoring it (staff, the admin MCP server's
//! `restore_project`) and purging it.
//!
//! - [`delete`] sets `deleted_at`: from then on the project is in no list, its pages, API and MCP answers are 404s,
//!   its project tokens don't authenticate, uploads and new builds are refused and forge webhooks ignore it. Every
//!   lookup of a project for a person, a token or a webhook reads live projects only (`Project::live`). Its slug and
//!   its repository are free at once: a new project, or the repository picked again, makes a fresh project. Its
//!   checks still waiting on the forge, and the newest check of each open pull request (a strict project's failure
//!   too), are completed as neutral, "Project deleted" (`forge::checks`, queued per build); its pull request comments
//!   are edited to say it was deleted (`forge::pr_comment`); and its public gallery's cached URLs are purged.
//! - [`purge`], 7 days later ([`PURGE_AFTER_DAYS`]): the queued `projects.purge` job, dispatched with that delay, and
//!   the daily `projects-purge` sweep for any job that was lost ([`sweep`]). It deletes the project row, which takes
//!   its builds, snapshots, pages, baselines, variants, tokens and threads with it, then the renders and diffs only it
//!   used, its bulk downloads' archives, and the blobs nothing else names (blobs are shared by hash across every
//!   project, so a blob another project uses stays). Page texts nothing names go with the next `retention:prune`.
//!   `/status` reports `deleted_project_purge_overdue_seconds`, how far past the 7 days the oldest one is: past a day,
//!   the job and the sweep have both stopped.
//! - Credits it used stay counted: `credit_transactions` rows keep their organization and lose only the project.

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::time::ToSpan;

use crate::forge::checks::{ReportCheck, check_state};
use crate::forge::pr_comment::PostPrComment;
use crate::models::{Build, Project, User};
use crate::storage::BlobStore;

/// How long a deleted project can be restored before it's purged.
pub const PURGE_AFTER_DAYS: i32 = 7;

/// How long a blob must have gone unregistered before the purge deletes it: a build in another project may be
/// registering the same file now (as retention's grace).
const BLOB_GRACE_HOURS: i32 = 24;

/// How many builds, or blobs, one statement deletes.
const BATCH: i64 = 200;

/// Delete a project: hide it everywhere now, complete its waiting checks, purge its gallery's cached URLs, and queue
/// its purge. The caller checks that `by` is an admin of its organization.
///
/// # Errors
/// On a database error, or when a job can't be queued.
pub async fn delete(project: &Project, by: &User) -> laravel::Result<()> {
    let (id, user_id) = (project.id, by.id);
    let deleted: Option<i64> = db::query!(
        "UPDATE projects SET deleted_at = now(), deleted_by = {user_id}, updated_at = now() \
         WHERE id = {id} AND deleted_at IS NULL RETURNING id"
    )
    .scalar()
    .await?;
    if deleted.is_none() {
        return Ok(());
    }
    tracing::info!(project_id = id, user_id, "project deleted");
    // Checks posted again, as "Project deleted": the newest of each suite on each open pull request (a pull request
    // that requires the check could never merge on a failure, and no build will come to clear it), and any that would
    // stay in progress. Completed checks on older commits stay as they were.
    let newest: Vec<Build> = db::query!(
        "SELECT * FROM (SELECT DISTINCT ON (pr_number, name) * FROM builds \
           WHERE project_id = {id} AND mode = 'ci' AND pr_number IS NOT NULL AND forge_check_id IS NOT NULL \
           ORDER BY pr_number, name, id DESC) b \
         WHERE review_state <> 'closed' ORDER BY id"
    )
    .select_as()
    .await?;
    // SQL leaves out the builds whose check is completed whatever the project (`forge::checks`); a strict project's
    // waiting build is one too, which needs its settings, so `check_state` (of the project as it was) decides the rest.
    let waiting: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {id} AND mode = 'ci' AND forge_check_id IS NOT NULL \
           AND state <> 'failed' AND conclusion IS DISTINCT FROM 'failed' \
           AND NOT (state = 'completed' AND (conclusion IS NOT DISTINCT FROM 'unchanged' \
             OR review_state IN ('approved', 'auto_approved', 'rejected', 'superseded', 'closed'))) \
         ORDER BY id"
    )
    .select_as()
    .await?;
    let mut posted = std::collections::HashSet::new();
    let waiting = waiting.into_iter().filter(|b| check_state(b, project, None).0 != "completed");
    for build in newest.into_iter().chain(waiting) {
        if posted.insert(build.id) {
            // Queued: the forge refusing a post retries in the job and never undoes the deletion.
            if let Err(e) = (ReportCheck { build_id: build.id }).dispatch().await {
                tracing::warn!(project_id = id, build_id = build.id, error = %e, "deleting: the check wasn't posted");
            }
        }
    }
    // Its pull request comments say it was deleted, through the newest CI build of each pull request it commented on.
    let comments: Vec<i64> = db::query!(
        "SELECT (SELECT b.id FROM builds b WHERE b.project_id = c.project_id AND b.pr_number = c.pr_number \
           AND b.mode = 'ci' ORDER BY b.id DESC LIMIT 1) AS id \
         FROM pr_comments c WHERE c.project_id = {id} ORDER BY c.pr_number"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get::<Option<i64>>("id").ok().flatten())
    .collect();
    for build_id in comments {
        if let Err(e) = (PostPrComment { build_id }).dispatch().await {
            tracing::warn!(project_id = id, build_id, error = %e, "deleting: the pull request comment wasn't updated");
        }
    }
    crate::domain::gallery::purge_project(id).await?;
    PurgeProject { project_id: id }.dispatch().delay((PURGE_AFTER_DAYS * 24).hours()).await?;
    Ok(())
}

/// Restore a deleted project that hasn't been purged: the newest deleted one with this slug in the organization.
/// Refused, saying why, when there's none, when its restore window is over (its purge may be running), when a live
/// project has the slug now, or when another project links its repository now. A link through a GitHub
/// installation that was removed or suspended while it was deleted (whose webhook skipped it) is cleared, as that
/// webhook would have cleared it.
///
/// # Errors
/// On a database error.
pub async fn restore(organization_id: i64, slug: &str) -> laravel::Result<Result<Project, String>> {
    let found: Option<Project> = Project::query()
        .filter(Project::organization_id.eq(organization_id) & Project::slug.eq(slug) & !Project::deleted_at.is_null())
        .order_by(Project::deleted_at.desc())
        .first()
        .await?;
    let Some(project) = found else {
        return Ok(Err(format!("no deleted project {slug} waiting to be purged here")));
    };
    if due(project.id).await? {
        return Ok(Err(format!(
            "{slug} was deleted more than {PURGE_AFTER_DAYS} days ago, so its purge has started: it can't be restored"
        )));
    }
    let taken =
        Project::live().filter(Project::organization_id.eq(organization_id) & Project::slug.eq(slug)).exists().await?;
    if taken {
        return Ok(Err(format!(
            "a project made since it was deleted has the slug {slug}: rename that one first (its settings), then \
             restore this"
        )));
    }
    if let Some(other) = linked_now(&project).await? {
        return Ok(Err(format!(
            "its repository is linked to {other} now, and a repository has one project: unlink it there first"
        )));
    }
    let (id, days) = (project.id, PURGE_AFTER_DAYS);
    // Only inside the window, so a restore and a purge never both go ahead: the purge starts only past it.
    let restored = db::query!(
        "UPDATE projects SET deleted_at = NULL, deleted_by = NULL, updated_at = now() \
         WHERE id = {id} AND deleted_at > now() - make_interval(days => {days}) RETURNING id"
    )
    .scalar::<i64>()
    .await;
    match restored {
        Ok(Some(_)) => {}
        Ok(None) => return Ok(Err(format!("{slug} was purged, restored or past its restore window meanwhile"))),
        // A project took the slug, or linked the repository, between the checks and the update.
        Err(e) if super::projects::is_unique_violation(&e) => {
            return Ok(Err(match linked_now(&project).await? {
                Some(other) => format!("its repository is linked to {other} now, and a repository has one project"),
                None => format!("a project made since it was deleted has the slug {slug}"),
            }));
        }
        Err(e) => return Err(e),
    }
    let unlinked = db::query!(
        "UPDATE projects SET forge_installation = NULL, updated_at = now() \
         WHERE id = {id} AND forge = 'github' AND forge_installation IN (SELECT installation_id \
           FROM github_installations WHERE deleted_at IS NOT NULL OR suspended_at IS NOT NULL)"
    )
    .update()
    .await?;
    tracing::info!(project_id = id, installation_cleared = unlinked > 0, "project restored");
    Project::find_or_fail(id).await.map(Ok)
}

/// The live project (`org/project`) that links the deleted project's repository now, if one does: a repository has one
/// project (`forge::link`, and the `projects_repository_id_live` index).
async fn linked_now(project: &Project) -> laravel::Result<Option<String>> {
    let (Some(forge), Some(url)) = (project.forge.clone(), project.repository_url.as_deref().map(str::to_lowercase))
    else {
        return Ok(None);
    };
    let (repo_id, id) = (project.repository_id.clone(), project.id);
    db::query!(
        "SELECT o.slug || '/' || p.slug FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE p.deleted_at IS NULL AND p.forge = {forge} AND p.id <> {id} \
           AND ((p.repository_id IS NOT NULL AND p.repository_id = {repo_id}) OR lower(p.repository_url) = {url}) \
         ORDER BY p.id LIMIT 1"
    )
    .scalar()
    .await
}

/// What a purge removed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Purged {
    pub builds: u64,
    pub renders: u64,
    pub diffs: u64,
    pub downloads: u64,
    pub blobs: u64,
    /// Objects the store didn't delete: their blob rows stay, and retention tries again once nothing keeps them.
    pub store_errors: u64,
}

/// Whether the project is deleted and past its restore window.
async fn due(project_id: i64) -> laravel::Result<bool> {
    let days = PURGE_AFTER_DAYS;
    Ok(db::query!(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id = {project_id} \
           AND deleted_at <= now() - make_interval(days => {days}))"
    )
    .scalar::<bool>()
    .await?
    .unwrap_or(false))
}

fn strings(rows: &[laravel::db::AnyRow], column: &str) -> Vec<String> {
    rows.iter().filter_map(|r| r.try_get::<Option<String>>(column).ok().flatten()).collect()
}

fn ids(rows: &[laravel::db::AnyRow]) -> Vec<i64> {
    rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()).collect()
}

/// Purge a deleted project past its restore window: its rows, the renders and diffs only it used, its downloads'
/// archives, and the blob objects nothing else names. `None` when it isn't due (restored, not 7 days old yet, or
/// purged already). Without a store (tests of the rows alone), objects are left.
///
/// It isn't one transaction: a big project's builds would hold their locks (and a long transaction) for minutes, and
/// the store's deletes can't roll back anyway. Each step is safe to run again, so a crash part-way through leaves a
/// deleted project with fewer rows, which the next run (the job's retry, or the daily sweep) finishes. Blob objects
/// whose rows nothing names any more after such a crash are deleted by retention's sweep. Every statement that
/// deletes the project's rows checks that it's still past its window, so a purge that finds it restored stops there.
///
/// # Errors
/// On a database error. A store that refuses a delete is counted, not returned.
pub async fn purge(project_id: i64, store: Option<&BlobStore>) -> laravel::Result<Option<Purged>> {
    if !due(project_id).await? {
        return Ok(None);
    }
    let mut purged = Purged::default();
    let days = PURGE_AFTER_DAYS;

    // What it names before its rows go: the blobs, the diffs and renders it used, and its downloads' archives.
    let blobs = strings(
        &db::query!(
            "SELECT DISTINCT sha FROM ( \
               SELECT s.source_blob AS sha FROM snapshots s JOIN builds b ON b.id = s.build_id \
                 WHERE b.project_id = {project_id} \
               UNION SELECT p.head_image FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
                 JOIN builds b ON b.id = s.build_id WHERE b.project_id = {project_id} \
               UNION SELECT p.base_image FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
                 JOIN builds b ON b.id = s.build_id WHERE b.project_id = {project_id} \
               UNION SELECT d.overlay_blob FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
                 JOIN builds b ON b.id = s.build_id JOIN diffs d ON d.id = p.diff_id WHERE b.project_id = {project_id} \
               UNION SELECT jsonb_array_elements_text(d.comment_images->'shas') FROM snapshot_pages p \
                 JOIN snapshots s ON s.id = p.snapshot_id JOIN builds b ON b.id = s.build_id \
                 JOIN diffs d ON d.id = p.diff_id WHERE b.project_id = {project_id} \
               UNION SELECT r.source_blob FROM renders r WHERE r.project_id = {project_id} \
               UNION SELECT pg->>'image' FROM renders r, jsonb_array_elements(r.pages) pg \
                 WHERE r.project_id = {project_id} \
               UNION SELECT image FROM variants WHERE project_id = {project_id} \
               UNION SELECT thumb_sha256 FROM gallery_thumbnails WHERE project_id = {project_id} \
               UNION SELECT i.sha256 FROM gallery_version_items i JOIN gallery_versions v ON v.id = i.version_id \
                 WHERE v.project_id = {project_id} \
               UNION SELECT i.thumb_sha256 FROM gallery_version_items i JOIN gallery_versions v ON v.id = i.version_id \
                 WHERE v.project_id = {project_id} \
             ) named WHERE sha IS NOT NULL"
        )
        .select()
        .await?,
        "sha",
    );
    let diffs = ids(&db::query!(
        "SELECT DISTINCT p.diff_id AS id FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
           JOIN builds b ON b.id = s.build_id WHERE b.project_id = {project_id} AND p.diff_id IS NOT NULL"
    )
    .select()
    .await?);
    let renders = ids(&db::query!(
        "SELECT id FROM renders WHERE project_id = {project_id} \
         UNION SELECT s.render_id FROM snapshots s JOIN builds b ON b.id = s.build_id \
           WHERE b.project_id = {project_id} AND s.render_id IS NOT NULL"
    )
    .select()
    .await?);

    // Its downloads' archives, then their rows (the builds' would cascade to them).
    let downloads = db::query!(
        "SELECT d.id, d.object_key FROM downloads d JOIN builds b ON b.id = d.build_id \
         WHERE b.project_id = {project_id}"
    )
    .select()
    .await?;
    for d in &downloads {
        let id: i64 = d.try_get("id")?;
        if let (Some(store), Some(key)) = (store, d.try_get::<Option<String>>("object_key")?)
            && let Err(e) = store.delete_object(&key).await
        {
            tracing::warn!(project_id, key, error = %e, "purge: deleting a download's archive failed");
            purged.store_errors += 1;
        }
        db::query!(
            "DELETE FROM downloads WHERE id = {id} AND EXISTS (SELECT 1 FROM projects WHERE id = {project_id} \
               AND deleted_at <= now() - make_interval(days => {days}))"
        )
        .delete()
        .await?;
        purged.downloads += 1;
    }

    // Groups that name one of its builds as their source (`source_build_id` has no ON DELETE) let go of it first, so
    // the builds can go in any order and batch.
    db::query!(
        "UPDATE build_groups SET source_build_id = NULL WHERE source_build_id IN (SELECT b.id FROM builds b \
           JOIN projects p ON p.id = b.project_id \
           WHERE b.project_id = {project_id} AND p.deleted_at <= now() - make_interval(days => {days}))"
    )
    .update()
    .await?;
    // Its builds, newest first and a batch at a time.
    loop {
        let limit = BATCH;
        let n = db::query!(
            "DELETE FROM builds WHERE id IN (SELECT b.id FROM builds b JOIN projects p ON p.id = b.project_id \
               WHERE b.project_id = {project_id} AND p.deleted_at <= now() - make_interval(days => {days}) \
               ORDER BY b.id DESC LIMIT {limit})"
        )
        .delete()
        .await?;
        purged.builds += n;
        if n == 0 {
            break;
        }
    }
    // The row, and with it everything else that's only its own (baselines, variants, tokens, threads, comments).
    let gone = db::query!(
        "DELETE FROM projects WHERE id = {project_id} AND deleted_at <= now() - make_interval(days => {days})"
    )
    .delete()
    .await?;
    if gone == 0 {
        tracing::warn!(project_id, ?purged, "purge: the project was restored part-way through; stopped");
        return Ok(None);
    }

    // Renders and diffs it used that no other project's snapshot or page uses. Both are shared by content, and a
    // build elsewhere may have just found one (it touches `used_at`) and not yet saved the row that names it: only
    // those nobody made or used in the grace period go.
    let grace = BLOB_GRACE_HOURS;
    for chunk in renders.chunks(1000) {
        let chunk = chunk.to_vec();
        purged.renders += db::query!(
            "DELETE FROM renders r WHERE r.id IN ({...chunk}) \
               AND r.created_at < now() - make_interval(hours => {grace}) \
               AND (r.used_at IS NULL OR r.used_at < now() - make_interval(hours => {grace})) \
               AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.render_id = r.id)"
        )
        .delete()
        .await?;
    }
    for chunk in diffs.chunks(1000) {
        let chunk = chunk.to_vec();
        purged.diffs += db::query!(
            "DELETE FROM diffs d WHERE d.id IN ({...chunk}) \
               AND d.created_at < now() - make_interval(hours => {grace}) \
               AND (d.used_at IS NULL OR d.used_at < now() - make_interval(hours => {grace})) \
               AND NOT EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.diff_id = d.id) \
               AND NOT EXISTS (SELECT 1 FROM ignored_changes ic WHERE ic.diff_id = d.id)"
        )
        .delete()
        .await?;
    }

    // The blobs nothing names now: marked (as retention marks them), then each object and row deleted under the row's
    // lock, unless something named it meanwhile.
    for chunk in blobs.chunks(usize::try_from(BATCH).unwrap_or(200)) {
        let shas = chunk.to_vec();
        let marked: Vec<String> = strings(
            &db::query!(
                "UPDATE blobs SET deleting = true, updated_at = now() WHERE sha256 IN ( \
                   SELECT b.sha256 FROM blobs b WHERE b.sha256 IN ({...shas}) AND NOT b.deleting \
                     AND b.updated_at < now() - make_interval(hours => {grace}) \
                     AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.source_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.head_image = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.base_image = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM diffs d WHERE d.overlay_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM diffs d WHERE d.comment_images->'shas' @> to_jsonb(b.sha256)) \
                     AND NOT EXISTS (SELECT 1 FROM renders r WHERE r.source_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM variants v WHERE v.image = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM ignored_changes ic JOIN diffs d ON d.id = ic.diff_id \
                       WHERE d.head_image = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM gallery_thumbnails t WHERE t.thumb_sha256 = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM gallery_version_items v WHERE v.sha256 = b.sha256 OR v.thumb_sha256 = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM renders r, jsonb_array_elements(r.pages) pg \
                       WHERE pg->>'image' = b.sha256) \
                   FOR UPDATE SKIP LOCKED) \
                 RETURNING sha256"
            )
            .select()
            .await?,
            "sha256",
        );
        for sha256 in &marked {
            match super::retention::delete_marked(store, sha256).await? {
                super::retention::Deleted::Yes => purged.blobs += 1,
                super::retention::Deleted::KeptForNow => {}
                super::retention::Deleted::StoreFailed => purged.store_errors += 1,
            }
        }
        // No mark outlives the purge: what wasn't deleted is a blob like any other again.
        if !marked.is_empty() {
            db::query!("UPDATE blobs SET deleting = false WHERE sha256 IN ({...marked}) AND deleting").update().await?;
        }
    }
    tracing::info!(project_id, ?purged, "project purged");
    Ok(Some(purged))
}

/// Purge every deleted project past its restore window: the daily sweep behind the queued jobs. Returns how many. A
/// project whose purge fails is logged and the rest are still purged.
///
/// # Errors
/// On a database error listing them, or when any purge failed (after trying them all).
pub async fn sweep(store: Option<&BlobStore>) -> laravel::Result<usize> {
    let days = PURGE_AFTER_DAYS;
    let due: Vec<i64> = db::query!(
        "SELECT id FROM projects WHERE deleted_at <= now() - make_interval(days => {days}) ORDER BY deleted_at"
    )
    .select_as()
    .await?;
    let (mut n, mut failed) = (0, 0);
    for id in due {
        match purge(id, store).await {
            Ok(Some(_)) => n += 1,
            Ok(None) => {}
            Err(e) => {
                tracing::error!(project_id = id, error = %e, "purge: failed; the next sweep tries again");
                failed += 1;
            }
        }
    }
    if failed > 0 {
        return Err(laravel::Error::msg(format!("purging deleted projects: {failed} failed, {n} purged")));
    }
    Ok(n)
}

/// Purge a deleted project once its restore window is over ([`purge`]): dispatched with that delay when it's deleted.
/// Does nothing when it was restored (or deleted again later, whose own job comes later).
#[derive(Queueable)]
pub struct PurgeProject {
    pub project_id: i64,
}

#[job(name = "projects.purge", tries = 3, backoff = [5.minutes(), 1.hours()])]
impl PurgeProject {
    async fn handle(self) -> laravel::Result<()> {
        if !due(self.project_id).await? {
            return Ok(());
        }
        let store = BlobStore::current().await?;
        let purged = purge(self.project_id, Some(&store)).await?;
        if let Some(p) = purged
            && p.store_errors > 0
        {
            tracing::warn!(project_id = self.project_id, failed = p.store_errors, "purge: some objects stayed");
        }
        Ok(())
    }
}
