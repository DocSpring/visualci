//! A snapshot's history (sc-12364): the CI builds of its suite that added, changed or removed it, newest first, each
//! with its review, who decided it, and the image it had at that step. A build that left it unchanged, or failed to
//! read it, isn't a step: the page shows how the image changed.

use std::collections::HashMap;

use laravel::db;
use serde::Serialize;

use crate::models::{Blob, Build, Snapshot};
use crate::storage::BlobStore;

/// How many steps the page shows, newest first.
pub const LIMIT: i64 = 50;

/// Who decided a step: a review in its own build, or how an approval reached it without one.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Decided {
    /// Someone (or an agent, or a token) approved or rejected it in this build.
    Review { action: String, by: Option<String> },
    /// An earlier build of the branch approved the same change.
    Carried,
    /// The base branch's build approved it (`inherited_from_build_id`).
    Inherited { build: Option<i32> },
    /// Approved without a review: the default branch's first build.
    Automatic,
    /// Still the change a review rejected in an earlier build of the branch (`build`), so the rejection carried over.
    RejectionCarried { build: Option<i32> },
}

#[derive(Serialize, Debug)]
pub struct Step {
    pub build: i32,
    pub snapshot: laravel::str::Uuid,
    pub branch: String,
    pub pr_number: Option<i32>,
    pub commit: String,
    pub created_at: String,
    pub state: String,
    pub review: Option<String>,
    /// The build's review (`pending`, `superseded`, `closed` and the rest): what became of a step nobody decided
    pub build_review: String,
    pub decided: Option<Decided>,
    /// The image at this step: the first changed page of this build's version, or the last version's for a removal.
    pub image: Option<Image>,
}

#[derive(Serialize, Debug)]
pub struct Image {
    pub url: String,
    pub color: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

/// The steps of `snapshot`'s history in the project and suite of `build`, newest first, at most [`LIMIT`], and
/// whether there are older ones.
///
/// # Errors
/// On a database or storage error.
pub async fn of(snapshot: &Snapshot, build: &Build) -> laravel::Result<(Vec<Step>, bool)> {
    let (project_id, suite, name, platform) = (build.project_id, &build.name, &snapshot.name, &snapshot.platform);
    let fetch = LIMIT + 1;
    let rows: Vec<Snapshot> = db::query!(
        "SELECT s.* FROM snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE s.name = {name} AND s.platform = {platform} AND s.state IN ('added', 'changed', 'removed') \
           AND b.project_id = {project_id} AND b.name = {suite} AND b.mode = 'ci' \
         ORDER BY s.build_id DESC LIMIT {fetch}"
    )
    .select_as()
    .await?;
    let more = rows.len() as i64 > LIMIT;
    let rows: Vec<Snapshot> = rows.into_iter().take(LIMIT as usize).collect();
    if rows.is_empty() {
        return Ok((Vec::new(), false));
    }
    let build_ids: Vec<i64> = rows.iter().map(|s| s.build_id).collect();
    let builds: HashMap<i64, Build> =
        Build::query().filter(Build::id.is_in(build_ids.clone())).get().await?.into_iter().map(|b| (b.id, b)).collect();
    let mut reviews = reviews_of(&rows).await?;
    let mut approvals = approvals_of(&build_ids, name, platform).await?;
    let mut images = images_of(&rows).await?;
    let mut steps = Vec::new();
    for s in &rows {
        let Some(b) = builds.get(&s.build_id) else { continue };
        let decided = match (s.review.as_deref(), reviews.remove(&s.id)) {
            // The newest review in the build that names it, when it made the snapshot's current decision
            (Some(review), Some((action, by)))
                if (review, action.as_str()) == ("approved", "approve")
                    || (review, action.as_str()) == ("rejected", "reject") =>
            {
                Some(Decided::Review { action, by })
            }
            (Some("approved"), _) => Some(approvals.remove(&s.build_id).unwrap_or(Decided::Automatic)),
            // Approved with its build rather than on its own (the default branch's first build): only the baseline
            // the build recorded says so
            (None, _) => approvals.remove(&s.build_id),
            (Some("rejected"), _) => Some(Decided::RejectionCarried { build: rejected_before(s, b).await? }),
            _ => None,
        };
        steps.push(Step {
            build: b.number,
            snapshot: s.pid,
            branch: b.branch.clone(),
            pr_number: b.pr_number,
            commit: b.commit_sha.clone(),
            created_at: b
                .created_at
                .in_tz("UTC")
                .map(|z| z.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
                .unwrap_or_default(),
            state: s.state.clone(),
            review: s.review.clone(),
            build_review: b.review_state.clone(),
            decided,
            image: images.remove(&s.id),
        });
    }
    Ok((steps, more))
}

/// Each snapshot's newest approve or reject in its own build: the action and who made it.
async fn reviews_of(rows: &[Snapshot]) -> laravel::Result<HashMap<i64, (String, Option<String>)>> {
    let ids: Vec<i64> = rows.iter().map(|s| s.id).collect();
    let found = db::query!(
        "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, r.action, r.source, r.client_name, r.agent, r.token_name, \
           r.agent_named, u.name AS approver \
         FROM snapshots s \
         JOIN reviews r ON r.build_id = s.build_id AND r.action IN ('approve', 'reject') \
           AND r.snapshot_ids @> jsonb_build_array(s.id) \
         LEFT JOIN users u ON u.id = r.user_id \
         WHERE s.id IN ({...ids}) ORDER BY s.id, r.id DESC"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in found {
        let id: i64 = r.try_get("snapshot_id")?;
        let action: String = r.try_get("action")?;
        out.insert(id, (action, super::reviews::by_row(&r)?));
    }
    Ok(out)
}

/// The newest earlier build of `build`'s branch in which a review rejected this snapshot: where a rejection that
/// carried over (`reruns::keep_rejections`, which doesn't record it) was made.
async fn rejected_before(s: &Snapshot, build: &Build) -> laravel::Result<Option<i32>> {
    let (name, platform, id) = (&s.name, &s.platform, build.id);
    let (project_id, suite, branch) = (build.project_id, &build.name, &build.branch);
    db::query!(
        "SELECT b.number FROM snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE s.name = {name} AND s.platform = {platform} AND s.review = 'rejected' \
           AND b.project_id = {project_id} AND b.name = {suite} AND b.branch = {branch} AND b.id < {id} \
           AND EXISTS (SELECT 1 FROM reviews r WHERE r.build_id = b.id AND r.action = 'reject' \
                       AND r.snapshot_ids @> jsonb_build_array(s.id)) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .scalar()
    .await
}

/// How each build's approval of this snapshot was recorded, when no review in the build made it.
async fn approvals_of(build_ids: &[i64], name: &str, platform: &str) -> laravel::Result<HashMap<i64, Decided>> {
    let ids = build_ids.to_vec();
    let found = db::query!(
        "SELECT DISTINCT ON (bl.build_id) bl.build_id, bl.approval, ib.number AS from_build \
         FROM baselines bl LEFT JOIN builds ib ON ib.id = bl.inherited_from_build_id \
         WHERE bl.build_id IN ({...ids}) AND bl.name = {name} AND bl.platform = {platform} AND bl.approval <> 'merged' \
         ORDER BY bl.build_id, bl.id DESC"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in found {
        let decided = match r.try_get::<String>("approval")?.as_str() {
            "carried" => Decided::Carried,
            "inherited" => Decided::Inherited { build: r.try_get("from_build")? },
            _ => Decided::Automatic,
        };
        out.insert(r.try_get::<i64>("build_id")?, decided);
    }
    Ok(out)
}

/// Each step's image while it's stored: the first changed page of the version it brought, else its first page; a
/// removal shows the version it removed.
async fn images_of(rows: &[Snapshot]) -> laravel::Result<HashMap<i64, Image>> {
    let refs: Vec<&Snapshot> = rows.iter().collect();
    let pages = super::pages::of_many_without_text(&refs).await?;
    let removed: Vec<i64> = rows.iter().filter(|s| s.state == "removed").filter_map(|s| s.base_snapshot_id).collect();
    let bases = if removed.is_empty() {
        Vec::new()
    } else {
        Snapshot::query().filter(Snapshot::id.is_in(removed)).get().await?
    };
    let base_pages = super::pages::of_many_without_text(&bases.iter().collect::<Vec<_>>()).await?;
    let mut wanted: HashMap<i64, String> = HashMap::new();
    for s in rows {
        let own = pages.get(&s.id).map(Vec::as_slice).unwrap_or_default();
        let sha = if s.state == "removed" {
            s.base_snapshot_id
                .and_then(|b| base_pages.get(&b))
                .and_then(|p| p.first())
                .and_then(|p| p.head_image.clone())
        } else {
            own.iter().find(|p| p.state == "changed").or(own.first()).and_then(|p| p.head_image.clone())
        };
        if let Some(sha) = sha {
            wanted.insert(s.id, sha);
        }
    }
    let shas: Vec<String> = wanted.values().cloned().collect();
    let blobs: HashMap<String, Blob> = if shas.is_empty() {
        HashMap::new()
    } else {
        Blob::query().filter(Blob::sha256.is_in(shas)).get().await?.into_iter().map(|b| (b.sha256.clone(), b)).collect()
    };
    let store = BlobStore::current().await?;
    let mut out = HashMap::new();
    for (id, sha) in wanted {
        // Retention deleted the image: the step shows without it
        let Some(blob) = blobs.get(&sha) else { continue };
        out.insert(
            id,
            Image {
                url: store.download_url(&sha)?,
                color: blob.color.clone().filter(|c| !c.is_empty()),
                width: blob.width,
                height: blob.height,
            },
        );
    }
    Ok(out)
}
