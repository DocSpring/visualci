//! A merge queue build settled by composition. A group of queued pull requests that each changed the same screenshot
//! shows a change none of them approved as it is: each approved its own part, over a base without the others'. The
//! queue build waits for a human, and the queue stalls (group builds #3297 and #3313-3316, 26 changes each, 8 Dec 2026).
//!
//! Such a snapshot settles when its change is exactly the sum of approved parts. Each of the group's pull requests (or
//! earlier entries of its group) whose newest approval changed that snapshot has its approved change in the queue
//! build whole: every region it changed is a changed region here, with the same old pixels and the same new pixels.
//! Together they hold every changed region of every changed page, and no two pull requests' changed regions on a page
//! overlap. A region the base branch moved since (a line added above it) is found where it is now, the same size at the
//! same left edge. The old pixels matter: when the base branch changed a region since a pull request's build, the
//! region's old pixels differ, and it waits. A region nobody approved, an approved change left out or half applied (a conflict the
//! queue build is there to catch), a page added or removed, any overlap, a page with as many regions as a diff keeps
//! (some may have been dropped), or an approval withdrawn, rejected or made by someone who may no longer approve: it
//! waits for a human. A change an earlier entry settled by composition is never a part itself: its own parts are.
//! When the snapshot compares with an earlier entry of its group (approved, so the queue build's base), the changes
//! of that entry and those ahead of it are in the base, not the diff: only the pull requests after it are asked for.
//!
//! A text snapshot (JSON, HTML, text) settles the same way by its hunks: [`super::composition_text`].
//!
//! [`mark`] finds them while the build compares (it reads images); [`apply`] approves them in the conclusion's
//! transaction, checking again that each approval still stands. A settled snapshot is approved with a `carried`
//! baseline (the first part's approver and review) and names its pull requests in `meta.composed_prs`, which the
//! build page, `get_build` and the check show.

use laravel::db;
use visualci_core::diff::Region;

use super::matching::{ALIGN_FOR, Images, PageChange, moved_rows, page_changes, same_moved, same_pixels};
use super::merge_queue::queued_pr;
use crate::models::{Build, Snapshot};
use crate::storage::BlobStore;

/// The approved changes a settled snapshot is made of (baseline ids), in its `meta`.
pub const FROM: &str = "composed_from";
/// The pull requests whose approved changes they are, in its `meta`.
pub const PRS: &str = "composed_prs";

/// A branch's newest approval of a snapshot: its (name, platform, environment), pull request, baseline id and snapshot
/// id.
type Candidate = ((String, String, String), i32, i64, i64);

/// An approved changed snapshot on one of the group's branches.
struct Part {
    pr: i32,
    baseline_id: i64,
    pages: Vec<PageChange>,
}

fn overlaps(a: &Region, b: &Region) -> bool {
    a.x < b.x.saturating_add(b.width)
        && b.x < a.x.saturating_add(a.width)
        && a.y < b.y.saturating_add(b.height)
        && b.y < a.y.saturating_add(a.height)
}

/// A part found in the queue build: which of the queue build's regions it holds, by page position.
struct Found<'p> {
    part: &'p Part,
    held: Vec<(i32, Vec<Region>)>,
}

/// Whether two found parts from different pull requests hold overlapping regions of any page.
fn clash(a: &Found<'_>, b: &Found<'_>) -> bool {
    a.part.pr != b.part.pr
        && a.held.iter().any(|(pa, ra)| {
            b.held.iter().filter(|(pb, _)| pb == pa).any(|(_, rb)| ra.iter().any(|x| rb.iter().any(|y| overlaps(x, y))))
        })
}

/// `visualci_core::diff` keeps a page's 200 largest regions and drops the rest: a list that long may be missing
/// changes, so it proves nothing.
const MAX_REGIONS: usize = 200;

/// Each of the part's regions on `theirs` as a changed region of `page` with the same old and new pixels: where it is,
/// or moved down or up by what the base branch added or removed above it since the part's build (PR #659's added line
/// moved PR #660's changed step 15 px down, and queue build #4444 waited, 9 Dec 2026). A region's offset is where the
/// two bases' rows align ([`moved_rows`]): identical pixels elsewhere on the page (a list's repeated rows) never stand
/// in for it, and an unmoved base allows no offset. Rows are compared whole, so a moved region whose rows the base also
/// changed beside it (an earlier entry's change on the same rows) waits for review, on purpose: nobody saw the two
/// together. Each of the queue build's regions holds one region of the part at most: a change applied in half never
/// counts whole. The same size and the same left edge; only the height of the
/// page may differ. `None` when one isn't found.
async fn held_on(images: &mut Images<'_>, page: &PageChange, theirs: &PageChange) -> Option<Vec<Region>> {
    if page.width != theirs.width || theirs.regions.is_empty() || theirs.regions.len() >= MAX_REGIONS {
        return None;
    }
    if page.height == theirs.height
        && theirs.regions.iter().all(|r| page.regions.contains(r))
        && same_pixels(images, page, theirs, &theirs.regions).await
    {
        return Some(theirs.regions.clone());
    }
    let rows = moved_rows(images, theirs, page, std::time::Instant::now() + ALIGN_FOR).await?;
    let mut pairs = Vec::new();
    for r in &theirs.regions {
        // Every row of the region kept by the base branch, all moved by the same offset
        let mut offset = None;
        for y in r.y..r.y.saturating_add(r.height) {
            let to = (*rows.get(y as usize)?)?;
            let dy = i64::from(to) - i64::from(y);
            if *offset.get_or_insert(dy) != dy {
                return None;
            }
        }
        let y = u32::try_from(i64::from(r.y) + offset?).ok()?;
        let moved = Region { y, ..*r };
        if !page.regions.contains(&moved) || pairs.iter().any(|(_, q)| *q == moved) {
            return None;
        }
        pairs.push((*r, moved));
    }
    if !same_moved(images, theirs, page, &pairs).await.into_iter().all(|same| same) {
        return None;
    }
    Some(pairs.into_iter().map(|(_, q)| q).collect())
}

/// The queue build's regions `part` holds, when every region of every page it changed is one of them with the same old
/// and new pixels: the part's change is in the queue build whole.
async fn whole<'p>(images: &mut Images<'_>, ours: &[PageChange], part: &'p Part) -> Option<Found<'p>> {
    if part.pages.is_empty() {
        return None;
    }
    let mut held = Vec::new();
    for theirs in &part.pages {
        let page = ours.iter().find(|p| p.position == theirs.position)?;
        held.push((theirs.position, held_on(images, page, theirs).await?));
    }
    Some(Found { part, held })
}

/// The parts the queue build's change is exactly the sum of, one per pull request, or `None`: each pull request with
/// an approved change of this snapshot in the group has one of its parts in whole (a change left out or half applied
/// is a conflict a person looks at), together they hold every changed region of every page, and no two pull requests'
/// regions overlap.
async fn compose<'p>(images: &mut Images<'_>, ours: &[PageChange], parts: &'p [Part]) -> Option<Vec<&'p Part>> {
    if ours.iter().any(|p| p.regions.is_empty() || p.regions.len() >= MAX_REGIONS) {
        return None;
    }
    let mut prs: Vec<i32> = parts.iter().map(|p| p.pr).collect();
    prs.sort_unstable();
    prs.dedup();
    let mut used = Vec::new();
    for pr in prs {
        let mut found = None;
        for part in parts.iter().filter(|p| p.pr == pr) {
            if let Some(f) = whole(images, ours, part).await {
                found = Some(f);
                break;
            }
        }
        used.push(found?);
    }
    let held = |page: &PageChange, r: &Region| {
        used.iter().any(|f| f.held.iter().any(|(position, regions)| *position == page.position && regions.contains(r)))
    };
    if !ours.iter().all(|page| page.regions.iter().all(|r| held(page, r))) {
        return None;
    }
    if used.iter().any(|a| used.iter().any(|b| clash(a, b))) {
        return None;
    }
    Some(used.into_iter().map(|f| f.part).collect())
}

/// Mark the merge queue build's changed snapshots made only of its group's approved changes (`meta.composed_from`).
/// Returns how many.
///
/// # Errors
/// On a database or blob store error.
pub async fn mark(store: &BlobStore, build: &Build) -> laravel::Result<usize> {
    if build.mode != "ci" || queued_pr(&build.branch).is_none() {
        return Ok(0);
    }
    // A run killed part-way runs again from the start: what an earlier run marked is found again or not at all
    let id = build.id;
    db::query!(
        "UPDATE snapshots SET meta = meta - {FROM}::TEXT - {PRS}::TEXT WHERE build_id = {id} AND review IS NULL \
           AND jsonb_exists(meta, {FROM}::TEXT)"
    )
    .update()
    .await?;
    let changed: Vec<Snapshot> = Snapshot::query()
        .filter(
            Snapshot::build_id.eq(build.id)
                & Snapshot::state.eq("changed")
                & Snapshot::platform.ne(super::snapshots::CONFIG_PLATFORM)
                & Snapshot::review.is_null(),
        )
        .get()
        .await?;
    let changed: Vec<Snapshot> = changed.into_iter().filter(|s| !s.sourced).collect();
    if changed.is_empty() {
        return Ok(0);
    }
    let branches: Vec<String> =
        super::merge_queue::source_branches(build).await?.into_iter().filter(|b| b != &build.branch).collect();
    if branches.is_empty() {
        return Ok(0);
    }
    let names: Vec<String> = changed.iter().map(|s| s.name.clone()).collect();
    let (project_id, build_name) = (build.project_id, build.name.as_str());
    // Each branch's newest approval of each snapshot: an older one no longer stands
    let rows = db::query!(
        "SELECT DISTINCT ON (bl.branch, bl.name, bl.platform, bl.environment) bl.id, bl.branch, bl.name, bl.platform, \
           bl.environment, bl.approval, bl.snapshot_id, s.state, b.pr_number, \
           COALESCE(jsonb_exists(s.meta, {PRS}::TEXT), false) AS composed \
         FROM baselines bl JOIN builds b ON b.id = bl.build_id LEFT JOIN snapshots s ON s.id = bl.snapshot_id \
         WHERE bl.project_id = {project_id} AND bl.build_name = {build_name} AND bl.mode = 'ci' \
           AND bl.branch IN ({...branches}) AND bl.name IN ({...names}) \
         ORDER BY bl.branch, bl.name, bl.platform, bl.environment, bl.id DESC"
    )
    .select()
    .await?;
    let mut candidates = Vec::new();
    for r in rows {
        let (approval, state) = (r.try_get::<String>("approval")?, r.try_get::<Option<String>>("state")?);
        let (Some(snapshot_id), true) = (
            r.try_get::<Option<i64>>("snapshot_id")?,
            matches!(approval.as_str(), "review" | "carried") && state.as_deref() == Some("changed"),
        ) else {
            continue;
        };
        // An earlier entry's change settled by composition is no part: its own parts are, each checked again
        if r.try_get::<bool>("composed")? {
            continue;
        };
        let branch: String = r.try_get("branch")?;
        let Some(pr) = r.try_get::<Option<i32>>("pr_number")?.or_else(|| queued_pr(&branch)) else { continue };
        let key: (String, String, String) = (r.try_get("name")?, r.try_get("platform")?, r.try_get("environment")?);
        candidates.push((key, pr, r.try_get::<i64>("id")?, snapshot_id));
    }
    let mut images = Images::new(store);
    let mut marked = 0;
    for s in changed {
        let key = (s.name.clone(), s.platform.clone(), s.environment.clone());
        let done = in_base(&s).await?;
        let mine: Vec<&Candidate> = candidates.iter().filter(|c| c.0 == key && !done.contains(&c.1)).collect();
        if mine.is_empty() {
            continue;
        }
        let used: Vec<(i32, i64)> = if s.kind == "text" {
            let Some(used) = text_parts(store, &s, &mine).await? else { continue };
            used
        } else {
            if !pages_match(s.id).await? {
                continue;
            }
            images.clear();
            let ours = page_changes(s.id).await?;
            if ours.is_empty() {
                continue;
            }
            let mut parts = Vec::new();
            for &&(_, pr, baseline_id, snapshot_id) in &mine {
                parts.push(Part { pr, baseline_id, pages: page_changes(snapshot_id).await? });
            }
            let Some(used) = compose(&mut images, &ours, &parts).await else { continue };
            used.iter().map(|p| (p.pr, p.baseline_id)).collect()
        };
        let from: Vec<i64> = used.iter().map(|p| p.1).collect();
        let mut prs: Vec<i32> = used.iter().map(|p| p.0).collect();
        prs.sort_unstable();
        prs.dedup();
        let (sid, from, prs) = (s.id, serde_json::json!(from), serde_json::json!(prs));
        db::query!(
            "UPDATE snapshots SET meta = meta || jsonb_build_object({FROM}::TEXT, {from}::JSONB, {PRS}::TEXT, \
               {prs}::JSONB), updated_at = now() WHERE id = {sid}"
        )
        .update()
        .await?;
        marked += 1;
    }
    Ok(marked)
}

/// The parts (pull request, baseline id) a text snapshot's change is exactly made of ([`super::composition_text`]),
/// compared as each was: its normalized base and head text.
async fn text_parts(store: &BlobStore, s: &Snapshot, mine: &[&Candidate]) -> laravel::Result<Option<Vec<(i32, i64)>>> {
    let texts = |pages: Vec<super::pages::Page>| match pages.as_slice() {
        [page] => page.base_text.clone().zip(page.head_text.clone()),
        _ => None,
    };
    let Some((base, head)) = texts(super::pages::of(store, s).await?) else { return Ok(None) };
    let mut found = Vec::new();
    for &&(_, pr, baseline_id, snapshot_id) in mine {
        let Some(theirs) = Snapshot::find(snapshot_id).await? else { return Ok(None) };
        let Some(texts) = texts(super::pages::of(store, &theirs).await?) else { return Ok(None) };
        found.push((pr, baseline_id, texts));
    }
    let parts: Vec<_> =
        found.iter().map(|(pr, _, (b, h))| super::composition_text::TextPart { pr: *pr, base: b, head: h }).collect();
    let Some(used) = super::composition_text::compose(&base, &head, &parts) else { return Ok(None) };
    Ok(Some(
        used.iter()
            .filter_map(|u| parts.iter().position(|p| std::ptr::eq(p, *u)))
            .map(|i| (found[i].0, found[i].1))
            .collect(),
    ))
}

/// The pull requests whose changes the snapshot's base holds already: when it compares with an earlier entry of its
/// group (that entry's build was approved), that entry's pull request and those ahead of it in the group. Their changes
/// aren't in this diff, so they aren't asked for in whole.
async fn in_base(s: &Snapshot) -> laravel::Result<Vec<i32>> {
    let Some(base) = s.base_snapshot_id else { return Ok(Vec::new()) };
    let Some(base) = Snapshot::find(base).await? else { return Ok(Vec::new()) };
    let Some(build) = Build::find(base.build_id).await? else { return Ok(Vec::new()) };
    if queued_pr(&build.branch).is_none() {
        return Ok(Vec::new());
    }
    Ok(super::merge_queue::source_branches(&build).await?.iter().filter_map(|b| queued_pr(b)).collect())
}

/// Whether every page of the snapshot is on both sides (none added or removed), and every changed one has its diff.
pub(super) async fn pages_match(snapshot_id: i64) -> laravel::Result<bool> {
    let odd: Option<i32> = db::query!(
        "SELECT 1 FROM snapshot_pages WHERE snapshot_id = {snapshot_id} \
           AND (base_index IS NULL OR head_index IS NULL OR (state = 'changed' AND (diff_id IS NULL \
             OR base_image IS NULL OR head_image IS NULL))) LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(odd.is_none())
}

/// Approve the snapshots [`mark`] found, in the conclusion's transaction, when each approval they're made of still
/// stands: still its branch's newest for that snapshot, nobody rejected that snapshot on its branch since, no comment
/// thread open on it, and its approver may still approve. One that no longer qualifies loses its mark and waits.
/// Returns how many it approved.
///
/// # Errors
/// On a database error.
pub async fn apply(build: &Build) -> laravel::Result<usize> {
    if build.mode != "ci" || queued_pr(&build.branch).is_none() {
        return Ok(0);
    }
    let id = build.id;
    // One that carried as a whole (`carried_approvals`) needs no composition
    db::query!(
        "UPDATE snapshots SET meta = meta - {FROM}::TEXT - {PRS}::TEXT WHERE build_id = {id} \
           AND review IS NOT NULL AND jsonb_exists(meta, {FROM}::TEXT)"
    )
    .update()
    .await?;
    let failed: Option<i32> =
        db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' LIMIT 1").scalar().await?;
    let marked: Vec<Snapshot> = Snapshot::query()
        .filter(Snapshot::build_id.eq(id) & Snapshot::state.eq("changed") & Snapshot::review.is_null())
        .get()
        .await?
        .into_iter()
        .filter(|s| s.meta.get(FROM).is_some())
        .collect();
    let project = crate::models::Project::find_or_fail(build.project_id).await?;
    let mut approved = 0;
    for s in marked {
        let approval = if failed.is_some() { None } else { standing(build, &project, &s).await? };
        let sid = s.id;
        let Some((approved_by, review_id)) = approval else {
            db::query!(
                "UPDATE snapshots SET meta = meta - {FROM}::TEXT - {PRS}::TEXT, updated_at = now() WHERE id = {sid}"
            )
            .update()
            .await?;
            continue;
        };
        db::query!("UPDATE snapshots SET review = 'approved', updated_at = now() WHERE id = {sid}").update().await?;
        super::baselines::record(build, &[&s], approved_by, review_id, "carried").await?;
        approved += 1;
    }
    Ok(approved)
}

/// The approver and review a settled snapshot records (its first part's), when every part still stands.
async fn standing(
    build: &Build,
    project: &crate::models::Project,
    s: &Snapshot,
) -> laravel::Result<Option<(Option<i64>, Option<i64>)>> {
    let from: Vec<i64> = serde_json::from_value(s.meta[FROM].clone()).unwrap_or_default();
    if from.is_empty() {
        return Ok(None);
    }
    let rows = db::query!(
        "SELECT bl.id, bl.branch, bl.approved_by, bl.review_id FROM baselines bl \
         WHERE bl.id IN ({...from}) AND bl.approval IN ('review', 'carried') \
           AND NOT EXISTS (SELECT 1 FROM baselines later WHERE later.project_id = bl.project_id \
             AND later.build_name = bl.build_name AND later.branch = bl.branch AND later.name = bl.name \
             AND later.platform = bl.platform AND later.environment = bl.environment AND later.id > bl.id) \
           AND NOT EXISTS (SELECT 1 FROM reviews r JOIN builds b3 ON b3.id = r.build_id \
             JOIN snapshots s3 ON s3.build_id = b3.id AND r.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE r.action = 'reject' AND b3.project_id = bl.project_id AND b3.branch = bl.branch \
               AND s3.name = bl.name AND s3.platform = bl.platform AND r.created_at > bl.created_at) \
         ORDER BY bl.id"
    )
    .select()
    .await?;
    if rows.len() != from.len() {
        return Ok(None);
    }
    let key = [(s.name.clone(), s.platform.clone())];
    let mut first = None;
    let mut branches = vec![build.branch.clone()];
    for r in &rows {
        let (approved_by, review_id) =
            (r.try_get::<Option<i64>>("approved_by")?, r.try_get::<Option<i64>>("review_id")?);
        if !super::approvers::still_approves(project, approved_by, review_id).await? {
            return Ok(None);
        }
        first.get_or_insert((approved_by, review_id));
        branches.push(r.try_get("branch")?);
    }
    for branch in &branches {
        let open = super::comments::open_on(build.project_id, branch, &key).await?;
        if open.iter().any(|t| super::comments::holds(t, &build.branch)) {
            return Ok(None);
        }
    }
    Ok(first)
}

/// The pull requests a settled snapshot is made of, for the build page and `get_build`: `None` unless it settled by
/// composition (and nobody has reviewed it by hand since).
#[must_use]
pub fn of_snapshot(s: &Snapshot) -> Option<serde_json::Value> {
    let prs: Vec<i32> = serde_json::from_value(s.meta.get(PRS)?.clone()).ok()?;
    (s.review.as_deref() == Some("approved") && !prs.is_empty())
        .then(|| serde_json::json!({ "prs": prs, "label": label(&prs) }))
}

/// "Settled: made of PR #5's and PR #6's approved changes".
fn label(prs: &[i32]) -> String {
    let names: Vec<String> = prs.iter().map(|n| format!("PR #{n}'s")).collect();
    let joined = match names.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    format!("Settled: made of {joined} approved changes")
}

/// For the check: "3 changes settled by composition: each changed region is one PR #5 or PR #6 approved, with the same
/// pixels before and after.", or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build_id: i64) -> laravel::Result<Option<String>> {
    let snapshots: Vec<Snapshot> =
        Snapshot::query().filter(Snapshot::build_id.eq(build_id) & Snapshot::review.eq("approved")).get().await?;
    let mut prs: Vec<i32> = Vec::new();
    let mut n = 0;
    for s in &snapshots {
        if let Some(mine) = s.meta.get(PRS).and_then(|v| serde_json::from_value::<Vec<i32>>(v.clone()).ok()) {
            n += 1;
            prs.extend(mine);
        }
    }
    if n == 0 {
        return Ok(None);
    }
    prs.sort_unstable();
    prs.dedup();
    let names: Vec<String> = prs.iter().map(|p| format!("PR #{p}")).collect();
    let changes = if n == 1 { "1 change".to_string() } else { format!("{n} changes") };
    Ok(Some(format!(
        "{changes} settled by composition: each changed region or hunk is one {} approved, with the same content \
         before and after.",
        names.join(" or ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_overlap_only_when_they_share_a_pixel() {
        let a = Region { x: 0, y: 0, width: 10, height: 10 };
        assert!(overlaps(&a, &Region { x: 9, y: 9, width: 5, height: 5 }));
        assert!(!overlaps(&a, &Region { x: 10, y: 0, width: 5, height: 5 }), "touching edges");
        assert!(!overlaps(&a, &Region { x: 0, y: 10, width: 5, height: 5 }));
    }

    #[test]
    fn labels_name_every_pull_request() {
        assert_eq!(label(&[5]), "Settled: made of PR #5's approved changes");
        assert_eq!(label(&[5, 6]), "Settled: made of PR #5's and PR #6's approved changes");
        assert_eq!(label(&[5, 6, 7]), "Settled: made of PR #5's, PR #6's and PR #7's approved changes");
    }
}
