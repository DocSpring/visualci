//! Changes made of other pull requests' approved changes. Two pull requests that change the same screenshot and merge
//! separately leave an image neither of them showed: PR A approved its change without B's, B approved its change
//! without A's. The next build compares with one of those approvals and shows the other's change again, although it
//! was reviewed (main build #93 on 2 Dec 2026: PR #8's settings checkbox over PR #6's approved page).
//!
//! When every changed region of a snapshot's changed pages is exactly a region a merged pull request's build had
//! changed and that PR approved (the same box, the same old pixels and the same new pixels), the snapshot points at
//! that build (`snapshots.matches_build_id`): "matches PR #8's approved change". On a pull request's build it's
//! approved as that pull request's ([`super::matched`]); elsewhere it's a hint, and `review` with `only: "matching"`
//! approves those snapshots in one call.
//!
//! An approval made on a merge queue's build counts as its pull request's once the queue's commit is on the base
//! branch, whether or not the build's own commits hold it: such an approval stays on the queue's branch (it never
//! becomes the base branch's), and a pull request made before the merge, whose CI ran on GitHub's merge with the base
//! branch, shows that change against its older baseline. Build #3162 showed PR #411's tooltips, approved only on queue
//! build #3099, and none of its 84 changes matched (8 Dec 2026).

use std::collections::HashMap;

use std::sync::Arc;

use laravel::db;
use visualci_core::diff::{DiffResult, Region};
use visualci_core::image_hash::{Rows, RowsFailed, lock_whole_decodes};

use crate::models::{Build, Diff, Snapshot, SnapshotPage};
use crate::storage::BlobStore;

/// A page's change: the diff's canvas and regions, and its two images.
pub(super) struct PageChange {
    pub(super) position: i32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) regions: Vec<Region>,
    pub(super) size_changed: bool,
    pub(super) changed_pixels: u64,
    base_image: String,
    head_image: String,
}

/// The changed pages of a snapshot that has stored rows (a changed snapshot always does).
pub(super) async fn page_changes(snapshot_id: i64) -> laravel::Result<Vec<PageChange>> {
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
            size_changed: result.size_changed,
            changed_pixels: result.changed_pixels,
            base_image,
            head_image,
        });
    }
    Ok(out)
}

/// How near the approval's commit is, the build that made it, its snapshot and its baseline row.
type Candidate = (usize, i64, i64, i64);
/// The most approvals a changed snapshot is compared with.
const CANDIDATES: i64 = 10;
/// Image files, by blob, so a page shared by several candidates is downloaded once. They stay compressed: a decoded
/// full-page screenshot is 100 MB or more (VISUALCI-PROD-SERVER-6), and [`same_in_files`] reads a row at a time.
pub(super) struct Images<'a> {
    store: &'a BlobStore,
    cache: HashMap<String, Option<Arc<Vec<u8>>>>,
}

impl<'a> Images<'a> {
    pub(super) fn new(store: &'a BlobStore) -> Self {
        Self { store, cache: HashMap::new() }
    }

    /// Forget the files read so far: a snapshot's files are its own.
    pub(super) fn clear(&mut self) {
        self.cache.clear();
    }

    async fn get(&mut self, sha: &str) -> Option<Arc<Vec<u8>>> {
        if !self.cache.contains_key(sha) {
            let bytes = self.store.get(sha).await.ok().map(Arc::new);
            self.cache.insert(sha.to_string(), bytes);
        }
        self.cache.get(sha).cloned().flatten()
    }
}

/// Whether two image files have the same pixels inside every region (a pixel one has and the other doesn't is a
/// difference). False when either isn't an image. Read a row at a time ([`Rows`]), down to the lowest region.
#[must_use]
pub fn same_in_files(a: &[u8], b: &[u8], regions: &[Region]) -> bool {
    let compare = |a: &mut Rows<'_>, b: &mut Rows<'_>| -> Result<bool, RowsFailed> {
        let bottom = regions.iter().map(|r| r.y.saturating_add(r.height)).max().unwrap_or(0);
        let (aw, bw) = (a.width() as usize, b.width() as usize);
        for y in 0..bottom {
            let ra = if y < a.height() { Some(a.next_row()?) } else { None };
            let rb = if y < b.height() { Some(b.next_row()?) } else { None };
            for r in regions.iter().filter(|r| y >= r.y && y < r.y.saturating_add(r.height)) {
                for x in r.x as usize..r.x.saturating_add(r.width) as usize {
                    let pa = ra.filter(|_| x < aw).map(|row| &row[x * 4..x * 4 + 4]);
                    let pb = rb.filter(|_| x < bw).map(|row| &row[x * 4..x * 4 + 4]);
                    if pa != pb {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    };
    // A file that won't stream is decoded whole by `Rows::open`.
    let whole = (!Rows::streams(a) || !Rows::streams(b)).then(lock_whole_decodes);
    let (Ok(mut ra), Ok(mut rb)) = (Rows::open(a), Rows::open(b)) else { return false };
    match compare(&mut ra, &mut rb) {
        Ok(same) => same,
        // The streaming decoder gave up part-way through a file: decode both whole, as before.
        Err(RowsFailed) => {
            drop((ra, rb));
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            let (Ok(mut ra), Ok(mut rb)) = (Rows::decoded(a), Rows::decoded(b)) else { return false };
            compare(&mut ra, &mut rb).unwrap_or(false)
        }
    }
}

/// Whether every region of `ours` is a region `theirs` changed, from the same old pixels to the same new ones.
async fn covered(images: &mut Images<'_>, ours: &PageChange, theirs: &PageChange) -> bool {
    if (ours.width, ours.height) != (theirs.width, theirs.height) || ours.regions.is_empty() {
        return false;
    }
    if !ours.regions.iter().all(|r| theirs.regions.contains(r)) {
        return false;
    }
    same_pixels(images, ours, theirs, &ours.regions).await
}

/// Each region's pixels in an image file, read a row at a time; `None` when it isn't an image or a region reaches past
/// its edge.
pub(super) fn pixels_in(file: &[u8], regions: &[Region]) -> Option<Vec<Vec<u8>>> {
    let read = |rows: &mut Rows<'_>| -> Result<Option<Vec<Vec<u8>>>, RowsFailed> {
        let bottom = regions.iter().map(|r| r.y.saturating_add(r.height)).max().unwrap_or(0);
        if bottom > rows.height() || regions.iter().any(|r| r.x.saturating_add(r.width) > rows.width()) {
            return Ok(None);
        }
        let mut out = vec![Vec::new(); regions.len()];
        for y in 0..bottom {
            let row = rows.next_row()?;
            for (pixels, r) in out.iter_mut().zip(regions).filter(|(_, r)| y >= r.y && y < r.y + r.height) {
                pixels.extend_from_slice(&row[r.x as usize * 4..(r.x + r.width) as usize * 4]);
            }
        }
        Ok(Some(out))
    };
    let whole = (!Rows::streams(file)).then(lock_whole_decodes);
    let mut rows = Rows::open(file).ok()?;
    match read(&mut rows) {
        Ok(found) => found,
        Err(RowsFailed) => {
            drop(rows);
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            read(&mut Rows::decoded(file).ok()?).ok().flatten()
        }
    }
}

/// A hash of each pixel row of an image file, read a row at a time; `None` when it isn't an image.
fn row_hashes(file: &[u8]) -> Option<Vec<u64>> {
    use std::hash::{Hash, Hasher};
    let read = |rows: &mut Rows<'_>| -> Result<Vec<u64>, RowsFailed> {
        let mut out = Vec::with_capacity(rows.height() as usize);
        for _ in 0..rows.height() {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            rows.next_row()?.hash(&mut h);
            out.push(h.finish());
        }
        Ok(out)
    };
    let whole = (!Rows::streams(file)).then(lock_whole_decodes);
    let mut rows = Rows::open(file).ok()?;
    match read(&mut rows) {
        Ok(hashes) => Some(hashes),
        Err(RowsFailed) => {
            drop(rows);
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            read(&mut Rows::decoded(file).ok()?).ok()
        }
    }
}

/// How long aligning two pages' rows may take before the diff settles for a rougher answer (fewer rows matched).
pub(super) const ALIGN_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// Where each of the `old` rows (by hash) is among the `new` ones, aligned as a line diff aligns lines (Myers): `None`
/// for a row changed or removed. Past `deadline` the diff stops searching and answers with fewer rows matched, never
/// with a wrong one: a region with a row left unmatched waits for review.
#[must_use]
pub fn align_rows(old: &[u64], new: &[u64], deadline: std::time::Instant) -> Vec<Option<u32>> {
    let mut at = vec![None; old.len()];
    for op in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, old, new, Some(deadline)) {
        if let similar::DiffOp::Equal { old_index, new_index, len } = op {
            for i in 0..len {
                at[old_index + i] = u32::try_from(new_index + i).ok();
            }
        }
    }
    at
}

/// Where each row of `theirs`'s base is on `ours`'s base ([`align_rows`]): rows the base branch kept, moved by what it
/// added or removed above them. `None` overall when either isn't an image.
pub(super) async fn moved_rows(
    images: &mut Images<'_>,
    theirs: &PageChange,
    ours: &PageChange,
    deadline: std::time::Instant,
) -> Option<Vec<Option<u32>>> {
    let (a, b) = (images.get(&theirs.base_image).await?, images.get(&ours.base_image).await?);
    let held = crate::held_slot::for_blocking();
    tokio::task::spawn_blocking(move || {
        let _held = held;
        Some(align_rows(&row_hashes(&a)?, &row_hashes(&b)?, deadline))
    })
    .await
    .ok()
    .flatten()
}

/// For each pair of same-sized regions, whether `a`'s pixels in the first are `b`'s in the second: a block that moved
/// between the two files (a line added above it) compared where it is in each.
#[must_use]
pub fn same_moved_in_files(a: &[u8], b: &[u8], pairs: &[(Region, Region)]) -> Vec<bool> {
    let firsts: Vec<Region> = pairs.iter().map(|p| p.0).collect();
    let seconds: Vec<Region> = pairs.iter().map(|p| p.1).collect();
    match (pixels_in(a, &firsts), pixels_in(b, &seconds)) {
        (Some(pa), Some(pb)) => pa.iter().zip(&pb).map(|(x, y)| x == y).collect(),
        _ => vec![false; pairs.len()],
    }
}

/// For each pair (a region of `theirs`, one of `ours`), whether the two pages have the same old pixels and the same new
/// pixels there.
pub(super) async fn same_moved(
    images: &mut Images<'_>,
    theirs: &PageChange,
    ours: &PageChange,
    pairs: &[(Region, Region)],
) -> Vec<bool> {
    let mut same = vec![true; pairs.len()];
    for (a, b) in [(&theirs.base_image, &ours.base_image), (&theirs.head_image, &ours.head_image)] {
        let (Some(a), Some(b)) = (images.get(a).await, images.get(b).await) else { return vec![false; pairs.len()] };
        let pairs = pairs.to_vec();
        let held = crate::held_slot::for_blocking();
        let found = tokio::task::spawn_blocking(move || {
            let _held = held;
            same_moved_in_files(&a, &b, &pairs)
        })
        .await
        .unwrap_or_default();
        for (s, f) in same.iter_mut().zip(found.iter().chain(std::iter::repeat(&false))) {
            *s = *s && *f;
        }
    }
    same
}

/// Whether `ours` and `theirs` have the same old pixels and the same new pixels inside `regions`.
/// Whether the page's base and head have the same pixels inside every one of `regions`.
pub(super) async fn unchanged_in(images: &mut Images<'_>, page: &PageChange, regions: &[Region]) -> bool {
    let (Some(a), Some(b)) = (images.get(&page.base_image).await, images.get(&page.head_image).await) else {
        return false;
    };
    let regions = regions.to_vec();
    let held = crate::held_slot::for_blocking();
    tokio::task::spawn_blocking(move || {
        let _held = held;
        same_in_files(&a, &b, &regions)
    })
    .await
    .unwrap_or(false)
}

pub(super) async fn same_pixels(
    images: &mut Images<'_>,
    ours: &PageChange,
    theirs: &PageChange,
    regions: &[Region],
) -> bool {
    for (a, b) in [(&ours.base_image, &theirs.base_image), (&ours.head_image, &theirs.head_image)] {
        let (Some(a), Some(b)) = (images.get(a).await, images.get(b).await) else { return false };
        let regions = regions.to_vec();
        // Decoding is CPU-bound: off the runtime's threads.
        // The request's slot goes with the work (crate::held_slot).
        let held = crate::held_slot::for_blocking();
        let same = tokio::task::spawn_blocking(move || {
            let _held = held;
            same_in_files(&a, &b, &regions)
        })
        .await
        .unwrap_or(false);
        if !same {
            return false;
        }
    }
    true
}

/// A build's changed snapshots that aren't text (documents and images): the ones with pages to compare.
pub(super) async fn changed_images(build_id: i64) -> laravel::Result<Vec<Snapshot>> {
    Snapshot::query()
        .filter(Snapshot::build_id.eq(build_id) & Snapshot::state.eq("changed") & Snapshot::kind.ne("text"))
        .get()
        .await
}

/// Mark the build's changed snapshots that are made only of changes merged pull requests approved. Returns how many.
///
/// # Errors
/// On a database or blob store error.
pub async fn mark(store: &BlobStore, build: &Build) -> laravel::Result<usize> {
    if build.mode != "ci" {
        return Ok(0);
    }
    let changed = changed_images(build.id).await?;
    if changed.is_empty() {
        return Ok(0);
    }
    let names: Vec<String> = changed.iter().map(|s| s.name.clone()).collect();
    let ancestry = super::baselines::ancestry(build);
    let project = crate::models::Project::find_or_fail(build.project_id).await?;
    let base = super::baselines::base_branch(build, &project);
    let (project_id, build_name, build_id) = (build.project_id, build.name.as_str(), build.id);
    // The pull requests' own snapshots behind each merged approval in this build's history, and each made on a merge
    // queue's build whose commit the base branch has built since. Those in this build's history first, nearest merge
    // first, then the newest: the first `CANDIDATES` of each snapshot, so one with a long history compares a few, never
    // every approval it ever had. A match names the build whose review made the approval: a queue group's last entry
    // carries its earlier entries' approvals, and the change is the earlier pull request's.
    let rows = db::query!(
        "SELECT name, platform, commit_sha, build_id, snapshot_id, baseline_id FROM ( \
           SELECT bl.name, bl.platform, bl.commit_sha, COALESCE(r.build_id, bl.build_id) AS build_id, \
             s.id AS snapshot_id, bl.id AS baseline_id, ROW_NUMBER() OVER (PARTITION BY bl.name, bl.platform \
               ORDER BY array_position(ARRAY[{...ancestry}]::text[], bl.commit_sha) NULLS LAST, bl.build_id DESC) AS n \
           FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id LEFT JOIN reviews r ON r.id = bl.review_id \
           WHERE bl.project_id = {project_id} AND bl.build_name = {build_name} AND bl.name IN ({...names}) \
             AND s.state = 'changed' AND bl.build_id <> {build_id} \
             AND ((bl.approval = 'merged' AND bl.commit_sha IN ({...ancestry})) \
               OR (bl.approval IN ('review', 'carried') AND bl.branch LIKE 'gh-readonly-queue/%' \
                 AND EXISTS (SELECT 1 FROM builds mb WHERE mb.project_id = {project_id} AND mb.branch = {base} \
                   AND mb.commit_sha = bl.commit_sha AND mb.mode = 'ci')))) c \
         WHERE n <= {CANDIDATES}"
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
            r.try_get("baseline_id")?,
        ));
    }
    let mut images = Images::new(store);
    let mut marked = 0;
    for s in changed {
        let Some(mut theirs) = candidates.remove(&(s.name.clone(), s.platform.clone())) else { continue };
        // A snapshot's files are its own: keep only one snapshot's at a time.
        images.clear();
        theirs.sort_unstable_by_key(|&(near, their_build, _, _)| (near, std::cmp::Reverse(their_build)));
        let ours = page_changes(s.id).await?;
        // A page added or removed (no diff to compare) is a change nobody approved
        let sid = s.id;
        let changed: Option<i64> =
            db::query!("SELECT COUNT(*) FROM snapshot_pages WHERE snapshot_id = {sid} AND state = 'changed'")
                .scalar()
                .await?;
        if ours.is_empty() || changed != Some(ours.len() as i64) {
            continue;
        }
        let mut matched = None;
        for (_, their_build, their_snapshot, their_baseline) in theirs {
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
                matched = Some((their_build, their_baseline));
                break;
            }
        }
        if let Some((their_build, their_baseline)) = matched {
            let id = s.id;
            // `updated_at` too: the build page rereads the rows changed since its last read (sc-10101). The approval's
            // baseline row, for `matched::settle`, in a column of the server's own (`meta` is the uploader's).
            db::query!(
                "UPDATE snapshots SET matches_build_id = {their_build}, matches_baseline_id = {their_baseline}, \
                   updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
            marked += 1;
        }
    }
    Ok(marked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(img: &image::RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn compares_pixels_inside_a_region_only() {
        let mut a = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]));
        let b = a.clone();
        a.put_pixel(6, 6, image::Rgba([0, 0, 0, 255]));
        let (a, b) = (png(&a), png(&b));
        let inside = Region { x: 0, y: 0, width: 4, height: 4 };
        let around = Region { x: 4, y: 4, width: 4, height: 4 };
        assert!(same_in_files(&a, &b, &[inside]));
        assert!(!same_in_files(&a, &b, &[around]));
        assert!(!same_in_files(&a, &b, &[inside, around]));
        // A pixel only one image has (a taller page) is a difference.
        let tall = png(&image::RgbaImage::from_pixel(8, 12, image::Rgba([255, 255, 255, 255])));
        assert!(!same_in_files(&b, &tall, &[Region { x: 0, y: 6, width: 8, height: 6 }]));
        assert!(same_in_files(&b, &tall, &[Region { x: 0, y: 0, width: 8, height: 8 }]));
        // A region past both images' edges compares nothing there; a file that isn't an image matches nothing.
        assert!(same_in_files(&b, &b, &[Region { x: 4, y: 4, width: 40, height: 40 }]));
        assert!(!same_in_files(b"not an image", &b, &[inside]));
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
        let branch: String = r.try_get("branch")?;
        // A merge queue's build has no pull request of its own: its branch names the one it was made for
        let pr_number: Option<i32> =
            r.try_get::<Option<i32>>("pr_number")?.or_else(|| super::merge_queue::queued_pr(&branch));
        let label = match pr_number {
            Some(n) => format!("matches PR #{n}'s approved change"),
            None => format!("matches the change approved on {branch}"),
        };
        out.insert(r.try_get("id")?, Matches { build: r.try_get("number")?, branch, pr_number, label });
    }
    Ok(out)
}
