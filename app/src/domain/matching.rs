//! Changes made of other pull requests' approved changes. Two pull requests that change the same screenshot and merge
//! separately leave an image neither of them showed: PR A approved its change without B's, B approved its change
//! without A's. The next build compares with one of those approvals and shows the other's change again, although it
//! was reviewed (main build #93 on 2 Dec 2026: PR #8's settings checkbox over PR #6's approved page).
//!
//! When every changed region of a snapshot's changed pages is exactly a region a merged pull request's build had
//! changed and that PR approved (the same box, the same old pixels and the same new pixels), the snapshot points at
//! that build (`snapshots.matches_build_id`): "matches PR #8's approved change". It's a hint and approves nothing;
//! `review` with `only: "matching"` approves those snapshots in one call.

use std::collections::HashMap;

use image::RgbaImage;
use laravel::db;
use visualci_core::diff::{DiffResult, Region};

use crate::models::{Build, Diff, Snapshot, SnapshotPage};
use crate::storage::BlobStore;

/// A page's change: the diff's canvas and regions, and its two images.
struct PageChange {
    position: i32,
    width: u32,
    height: u32,
    regions: Vec<Region>,
    base_image: String,
    head_image: String,
}

/// The changed pages of a snapshot that has stored rows (a changed snapshot always does).
async fn page_changes(snapshot_id: i64) -> laravel::Result<Vec<PageChange>> {
    let pages: Vec<SnapshotPage> = SnapshotPage::query()
        .filter(SnapshotPage::snapshot_id.eq(snapshot_id) & SnapshotPage::state.eq("changed"))
        .order_by(SnapshotPage::position.asc())
        .get()
        .await?;
    let mut out = Vec::new();
    for p in pages {
        let (Some(diff_id), Some(base_image), Some(head_image)) = (p.diff_id, p.base_image, p.head_image) else {
            continue;
        };
        let Some(diff) = Diff::find(diff_id).await? else { continue };
        let Ok(result) = serde_json::from_value::<DiffResult>(diff.result) else { continue };
        out.push(PageChange {
            position: p.position,
            width: result.width,
            height: result.height,
            regions: result.regions,
            base_image,
            head_image,
        });
    }
    Ok(out)
}

type Candidate = (usize, i64, i64);
/// Decoded images, by blob, so a page shared by several candidates is read once.
struct Images<'a> {
    store: &'a BlobStore,
    cache: HashMap<String, Option<RgbaImage>>,
}

impl Images<'_> {
    async fn get(&mut self, sha: &str) -> Option<&RgbaImage> {
        if !self.cache.contains_key(sha) {
            let decoded = match self.store.get(sha).await {
                Ok(bytes) => image::load_from_memory(&bytes).ok().map(|i| i.to_rgba8()),
                Err(_) => None,
            };
            self.cache.insert(sha.to_string(), decoded);
        }
        self.cache.get(sha).and_then(Option::as_ref)
    }
}

/// Whether two images have the same pixels inside a region (a pixel one has and the other doesn't is a difference).
#[must_use]
pub fn same_in(a: &RgbaImage, b: &RgbaImage, r: &Region) -> bool {
    for y in r.y..r.y.saturating_add(r.height) {
        for x in r.x..r.x.saturating_add(r.width) {
            let pa = (x < a.width() && y < a.height()).then(|| a.get_pixel(x, y));
            let pb = (x < b.width() && y < b.height()).then(|| b.get_pixel(x, y));
            if pa != pb {
                return false;
            }
        }
    }
    true
}

/// Whether every region of `ours` is a region `theirs` changed, from the same old pixels to the same new ones.
async fn covered(images: &mut Images<'_>, ours: &PageChange, theirs: &PageChange) -> bool {
    if (ours.width, ours.height) != (theirs.width, theirs.height) || ours.regions.is_empty() {
        return false;
    }
    if !ours.regions.iter().all(|r| theirs.regions.contains(r)) {
        return false;
    }
    for (a, b) in [(&ours.base_image, &theirs.base_image), (&ours.head_image, &theirs.head_image)] {
        let Some(a) = images.get(a).await.cloned() else { return false };
        let Some(b) = images.get(b).await else { return false };
        if !ours.regions.iter().all(|r| same_in(&a, b, r)) {
            return false;
        }
    }
    true
}

/// Mark the build's changed snapshots that are made only of changes merged pull requests approved. Returns how many.
///
/// # Errors
/// On a database or blob store error.
pub async fn mark(store: &BlobStore, build: &Build) -> laravel::Result<usize> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let changed: Vec<Snapshot> = Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id) & Snapshot::state.eq("changed") & Snapshot::kind.ne("text"))
        .get()
        .await?;
    if changed.is_empty() {
        return Ok(0);
    }
    let names: Vec<String> = changed.iter().map(|s| s.name.clone()).collect();
    let ancestry = super::baselines::ancestry(build);
    let (project_id, build_name) = (build.project_id, build.name.as_str());
    // The pull requests' own snapshots behind each merged approval in this build's history, nearest merge first.
    let rows = db::query!(
        "SELECT bl.name, bl.platform, bl.commit_sha, bl.build_id, s.id AS snapshot_id \
         FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id \
         WHERE bl.project_id = {project_id} AND bl.build_name = {build_name} AND bl.approval = 'merged' \
           AND bl.commit_sha IN ({...ancestry}) AND bl.name IN ({...names}) AND s.state = 'changed'"
    )
    .select()
    .await?;
    let mut candidates: HashMap<(String, String), Vec<Candidate>> = HashMap::new();
    for r in rows {
        let commit: String = r.try_get("commit_sha")?;
        let near = ancestry.iter().position(|c| c == &commit).unwrap_or(usize::MAX);
        candidates.entry((r.try_get("name")?, r.try_get("platform")?)).or_default().push((
            near,
            r.try_get("build_id")?,
            r.try_get("snapshot_id")?,
        ));
    }
    let mut images = Images { store, cache: HashMap::new() };
    let mut marked = 0;
    for s in changed {
        let Some(mut theirs) = candidates.remove(&(s.name.clone(), s.platform.clone())) else { continue };
        theirs.sort_unstable();
        let ours = page_changes(s.id).await?;
        if ours.is_empty() {
            continue;
        }
        let mut matched = None;
        for (_, their_build, their_snapshot) in theirs {
            let their_pages = page_changes(their_snapshot).await?;
            let mut all = true;
            for page in &ours {
                let Some(other) = their_pages.iter().find(|p| p.position == page.position) else {
                    all = false;
                    break;
                };
                if !covered(&mut images, page, other).await {
                    all = false;
                    break;
                }
            }
            if all {
                matched = Some(their_build);
                break;
            }
        }
        if let Some(their_build) = matched {
            let id = s.id;
            db::query!("UPDATE snapshots SET matches_build_id = {their_build} WHERE id = {id}").update().await?;
            marked += 1;
        }
    }
    Ok(marked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_pixels_inside_a_region_only() {
        let mut a = RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]));
        let b = a.clone();
        a.put_pixel(6, 6, image::Rgba([0, 0, 0, 255]));
        let inside = Region { x: 0, y: 0, width: 4, height: 4 };
        let around = Region { x: 4, y: 4, width: 4, height: 4 };
        assert!(same_in(&a, &b, &inside));
        assert!(!same_in(&a, &b, &around));
        // A pixel only one image has (a taller page) is a difference.
        let tall = RgbaImage::from_pixel(8, 12, image::Rgba([255, 255, 255, 255]));
        assert!(!same_in(&b, &tall, &Region { x: 0, y: 6, width: 8, height: 6 }));
    }
}

/// Where a matching change was approved: the pull request's build, for "matches PR #8's approved change".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Matches {
    pub build: i32,
    pub branch: String,
    pub pr_number: Option<i32>,
    /// "matches PR #8's approved change" (or "the change approved on sc-8740" with no pull request).
    pub label: String,
}

/// The build's matching changes, by snapshot id.
///
/// # Errors
/// On a database error.
pub async fn of_build(build_id: i64) -> laravel::Result<HashMap<i64, Matches>> {
    let rows = db::query!(
        "SELECT s.id, b.number, b.branch, b.pr_number FROM snapshots s JOIN builds b ON b.id = s.matches_build_id \
         WHERE s.build_id = {build_id} AND s.state = 'changed'"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let pr_number: Option<i32> = r.try_get("pr_number")?;
        let branch: String = r.try_get("branch")?;
        let label = match pr_number {
            Some(n) => format!("matches PR #{n}'s approved change"),
            None => format!("matches the change approved on {branch}"),
        };
        out.insert(r.try_get("id")?, Matches { build: r.try_get("number")?, branch, pr_number, label });
    }
    Ok(out)
}
