//! Change groups (sc-12357): a build's snapshots that changed in exactly the same way, shown once and reviewed in one
//! action. When a shared header or a font changes, every screenshot shows the same change. The build page and the MCP
//! show those snapshots as one group with its count, and `review` with the group's id approves or rejects them all.
//!
//! A diff's change key ([`key_in_files`]) hashes each changed region's size with its old and new pixels, and each
//! moved block's size, shift and pixels, as [`super::matching`] compares regions. Where they are isn't part of it, so
//! a footer changed on pages of different heights is one change. Snapshots whose changed pages have the same keys are
//! a group. One with a change of its own beside the shared one isn't in it: approving the group would approve that
//! change unseen. Text snapshots have no regions and are never grouped, nor are pages whose size changed.
//!
//! The keys are worked out once a build's comparisons are done ([`mark`]) and stored on the diff, which later builds
//! reuse. The groups are worked out when they're read, so a review or a rerun changes them at once.

use std::collections::{BTreeSet, HashMap};

use futures_util::StreamExt;
use laravel::db;
use sha2::{Digest, Sha256};
use visualci_core::diff::{DiffResult, Region};

use crate::storage::BlobStore;

/// The key's version: a key made another way never equals one made this way.
const KEY_VERSION: &[u8] = b"vci-change-1";

/// How long a build's processing works out keys before going on without the rest: a page left without one stays out
/// of the groups until a later build reuses its diff.
const MARK_BUDGET: std::time::Duration = std::time::Duration::from_secs(120);

/// A diff's change by content: `None` when it has nothing to compare by (no regions and nothing moved) or either file
/// isn't an image, or a region reaches past its edge. The size changed: the caller doesn't ask. The files are read a
/// row at a time, three times (where each region's pixels differ, then the old pixels, then the new), so a tall page's
/// changes cost a row of memory, not their pixels: a 2880 x 30366 screenshot's copied regions took 222 MB, and two at
/// once took a worker's memory (build 6524).
#[must_use]
pub fn key_in_files(
    base: &[u8],
    head: &[u8],
    regions: &[Region],
    moved: &[visualci_core::moves::Moved],
) -> Option<String> {
    use super::file_rows::fold_region_rows;
    if regions.is_empty() && moved.is_empty() {
        return None;
    }
    // Each region cut down to the box around the pixels that differ: a region is whole tiles
    // ([`visualci_core::diff`]), so the same change at another height starts at another row of its tile. A region where
    // none differ (a mask covered it) has no part.
    let tight: Vec<Region> = differing_boxes(base, head, regions)?.into_iter().flatten().collect();
    // Each part hashed on its own: its kind and size, then its old pixels and its new ones (a moved block: its shift
    // and its pixels where it is now)
    let start = |kind: &[u8], width: u32, height: u32| {
        let mut hash = Sha256::new();
        hash.update(kind);
        for v in [width, height] {
            hash.update(v.to_le_bytes());
        }
        hash
    };
    let parts: Vec<Sha256> = tight.iter().map(|r| start(b"region", r.width, r.height)).collect();
    let mut parts = fold_region_rows(base, &tight, &parts, |h, i, row| h[i].update(row))?;
    let mut rects = tight;
    for m in moved {
        let mut h = start(b"moved", m.width, m.height);
        h.update(m.dy.to_le_bytes());
        h.update(m.fraction.unwrap_or(0).to_le_bytes());
        parts.push(h);
        rects.push(Region { x: m.x, y: m.y, width: m.width, height: m.height });
    }
    let parts = fold_region_rows(head, &rects, &parts, |h, i, row| h[i].update(row))?;
    if parts.is_empty() {
        return None;
    }
    // Sorted: the same changes in another order (another layout) are the same change.
    let mut parts: Vec<Vec<u8>> = parts.into_iter().map(|h| h.finalize().to_vec()).collect();
    parts.sort_unstable();
    let mut h = Sha256::new();
    h.update(KEY_VERSION);
    for p in parts {
        h.update(p);
    }
    Some(hex::encode(h.finalize()))
}

/// Each region's box around the pixels that differ between the two files, in the page's pixels; `None` for a region
/// where none differ. `None` overall when either isn't an image or a region reaches past either one's edge.
fn differing_boxes(base: &[u8], head: &[u8], regions: &[Region]) -> Option<Vec<Option<Region>>> {
    super::file_rows::read_pair(base, head, |a, b| {
        let bottom = regions.iter().map(|r| r.y.saturating_add(r.height)).max().unwrap_or(0);
        let past = |w: u32, h: u32| bottom > h || regions.iter().any(|r| r.x.saturating_add(r.width) > w);
        if past(a.width(), a.height()) || past(b.width(), b.height()) {
            return Ok(None);
        }
        let mut boxes: Vec<Option<[u32; 4]>> = vec![None; regions.len()];
        for y in 0..bottom {
            let (old, new) = (a.next_row()?, b.next_row()?);
            for (found, r) in boxes.iter_mut().zip(regions).filter(|(_, r)| y >= r.y && y < r.y + r.height) {
                let span = r.x as usize * 4..(r.x + r.width) as usize * 4;
                let (old, new) = (old[span.clone()].as_chunks::<4>().0, new[span].as_chunks::<4>().0);
                for (x, _) in (r.x..).zip(old.iter().zip(new)).filter(|(_, (o, n))| o != n) {
                    let [x0, y0, x1, y1] = found.get_or_insert([x, y, x, y]);
                    (*x0, *y0, *x1, *y1) = ((*x0).min(x), (*y0).min(y), (*x1).max(x), (*y1).max(y));
                }
            }
        }
        let boxes = boxes
            .into_iter()
            .map(|b| b.map(|[x0, y0, x1, y1]| Region { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }));
        Ok(Some(boxes.collect()))
    })
}

/// Work out the change key of each changed page's diff in this build that has none yet. Returns how many were stored.
/// Each file is downloaded once; the pixels are read off the runtime, a row at a time. Past [`MARK_BUDGET`] it stops
/// and the rest stay ungrouped.
///
/// # Errors
/// On a database error. A file that can't be read leaves that diff without a key (an empty one).
pub async fn mark(store: &BlobStore, build_id: i64) -> laravel::Result<usize> {
    let rows = db::query!(
        "SELECT DISTINCT d.id, d.base_image, d.head_image, d.size_changed, d.result FROM snapshots s \
         JOIN snapshot_pages p ON p.snapshot_id = s.id AND p.state = 'changed' \
         JOIN diffs d ON d.id = p.diff_id \
         WHERE s.build_id = {build_id} AND s.state = 'changed' AND s.kind <> 'text' AND d.change_key IS NULL"
    )
    .select()
    .await?;
    let started = std::time::Instant::now();
    let concurrency = laravel::config().section::<crate::config::Processing>().fingerprint_concurrency.max(1);
    let mut work = Vec::new();
    for r in rows {
        let (id, base, head): (i64, String, String) =
            (r.try_get("id")?, r.try_get("base_image")?, r.try_get("head_image")?);
        let size_changed: bool = r.try_get("size_changed")?;
        let result: serde_json::Value = r.try_get("result")?;
        work.push((id, base, head, size_changed, serde_json::from_value::<DiffResult>(result).ok()));
    }
    let keys = futures_util::stream::iter(work)
        .map(|(id, base, head, size_changed, result)| async move {
            if started.elapsed() > MARK_BUDGET {
                return None;
            }
            let Some(result) = result.filter(|_| !size_changed) else { return Some((id, String::new())) };
            let (Ok(base), Ok(head)) = (store.get(&base).await, store.get(&head).await) else {
                return Some((id, String::new()));
            };
            // The request's slot goes with the work (crate::held_slot).
            let held = crate::held_slot::for_blocking();
            let key = tokio::task::spawn_blocking(move || {
                let _held = held;
                key_in_files(&base, &head, &result.regions, &result.moved)
            })
            .await
            .ok()
            .flatten();
            Some((id, key.unwrap_or_default()))
        })
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await;
    let mut stored = 0;
    for (id, key) in keys.into_iter().flatten() {
        db::query!("UPDATE diffs SET change_key = {key} WHERE id = {id} AND change_key IS NULL").update().await?;
        stored += 1;
    }
    // Their rows' groups changed: the build page rereads the rows changed since its last read (sc-10101).
    if stored > 0 {
        db::query!(
            "UPDATE snapshots SET updated_at = now() \
             WHERE build_id = {build_id} AND state = 'changed' AND kind <> 'text'"
        )
        .update()
        .await?;
    }
    Ok(stored)
}

/// A group: two or more of a build's changed snapshots whose changes are the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// Stable while the members' changes are: the first 12 hex digits of a hash of their keys.
    pub id: String,
    /// The members, by name and platform.
    pub snapshot_ids: Vec<i64>,
    /// Their names, in the same order.
    pub names: Vec<String>,
    /// How many of them have no review yet.
    pub unreviewed: usize,
}

/// A build's change groups, the largest first, and each grouped snapshot's group id.
#[derive(Clone, Debug, Default)]
pub struct Groups {
    pub groups: Vec<Group>,
    pub of_snapshot: HashMap<i64, String>,
}

impl Groups {
    /// The group with this id, if the build has it.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }
}

/// The build's change groups ([`Groups`]). A changed snapshot with a changed page whose key isn't worked out (or can't
/// be) is in none.
///
/// # Errors
/// On a database error.
pub async fn of_build(build_id: i64) -> laravel::Result<Groups> {
    let rows = db::query!(
        "SELECT s.id, s.name, s.platform, s.review, d.change_key FROM snapshots s \
         JOIN snapshot_pages p ON p.snapshot_id = s.id AND p.state = 'changed' \
         LEFT JOIN diffs d ON d.id = p.diff_id \
         WHERE s.build_id = {build_id} AND s.state = 'changed' AND s.kind <> 'text'"
    )
    .select()
    .await?;
    let mut snapshots: HashMap<i64, Member> = HashMap::new();
    for r in rows {
        let id: i64 = r.try_get("id")?;
        let key: Option<String> = r.try_get("change_key")?;
        let member = match snapshots.entry(id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(Member {
                name: r.try_get("name")?,
                platform: r.try_get("platform")?,
                reviewed: r.try_get::<Option<String>>("review")?.is_some(),
                ..Member::default()
            }),
        };
        match key.filter(|k| !k.is_empty()) {
            Some(k) => {
                member.keys.insert(k);
            }
            None => member.unkeyed = true,
        }
    }
    Ok(grouped(snapshots))
}

/// A changed snapshot as grouping sees it: its changed pages' keys, and whether one of them has none.
#[derive(Clone, Debug, Default)]
pub(crate) struct Member {
    pub(crate) name: String,
    pub(crate) platform: String,
    pub(crate) reviewed: bool,
    pub(crate) keys: BTreeSet<String>,
    pub(crate) unkeyed: bool,
}

/// [`of_build`]'s grouping: snapshots with the same keys, two or more of them, each group's members by name and
/// platform.
pub(crate) fn grouped(snapshots: HashMap<i64, Member>) -> Groups {
    // Each member as it's sorted: by name and platform, then whether it's reviewed and its id.
    type Sorted = (String, String, bool, i64);
    let mut by_keys: HashMap<Vec<String>, Vec<Sorted>> = HashMap::new();
    for (id, m) in snapshots {
        if m.unkeyed || m.keys.is_empty() {
            continue;
        }
        by_keys.entry(m.keys.into_iter().collect()).or_default().push((m.name, m.platform, m.reviewed, id));
    }
    let mut groups: Vec<(Group, String)> = by_keys
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(keys, mut members)| {
            members.sort();
            let mut h = Sha256::new();
            for k in &keys {
                h.update(k.as_bytes());
            }
            let group = Group {
                id: hex::encode(h.finalize())[..12].to_string(),
                snapshot_ids: members.iter().map(|m| m.3).collect(),
                names: members.iter().map(|m| m.0.clone()).collect(),
                unreviewed: members.iter().filter(|m| !m.2).count(),
            };
            let first = group.names[0].clone();
            (group, first)
        })
        .collect();
    groups.sort_by(|(a, an), (b, bn)| b.snapshot_ids.len().cmp(&a.snapshot_ids.len()).then_with(|| an.cmp(bn)));
    let groups: Vec<Group> = groups.into_iter().map(|(g, _)| g).collect();
    let of_snapshot = groups.iter().flat_map(|g| g.snapshot_ids.iter().map(|&s| (s, g.id.clone()))).collect();
    Groups { groups, of_snapshot }
}

/// The snapshots of the build's change group `id`, for a review of them all. `Ok(Err(message))` when the build has no
/// such group (a rerun or a later comparison changed it): a review of nothing is a mistake to say, never an empty one.
///
/// # Errors
/// On a database error.
pub async fn members(build_id: i64, id: &str) -> laravel::Result<Result<Vec<i64>, String>> {
    Ok(match of_build(build_id).await?.find(id) {
        Some(g) => Ok(g.snapshot_ids.clone()),
        None => Err(format!("no change group {id:?} in this build: read the build again for its groups")),
    })
}

#[cfg(test)]
#[path = "change_groups_tests.rs"]
mod tests;
