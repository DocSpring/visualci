//! What a reviewer sees of a snapshot (the web app and the MCP server): its pages with image URLs and text diffs, the
//! lines that moved to another page, a text snapshot's format and JSON changes, the comparison with an earlier build,
//! and the review order of a build's snapshots.

use std::collections::HashMap;

use laravel::db;
use visualci_core::align::{PageOp, align_pages};
use visualci_core::snapshot_text::{self, Format};

use super::pages::{self, Page};
use super::snapshots::text_format;
use crate::models::{Blob, Build, Diff, Snapshot};
use crate::storage::BlobStore;

/// One page of a snapshot's comparison, for reviewers.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PageDetail {
    pub position: i32,
    pub op: String,
    pub state: String,
    pub head_index: Option<i32>,
    pub base_index: Option<i32>,
    pub head_image: Option<String>,
    pub base_image: Option<String>,
    pub overlay_image: Option<String>,
    pub head_url: Option<String>,
    pub base_url: Option<String>,
    pub overlay_url: Option<String>,
    /// Retention deleted this page's images: the URLs are empty and the diff numbers remain.
    pub expired: bool,
    /// Each side's image size, `[width, height]`, when known: they differ when the page or screenshot was resized, and
    /// the diff then covers the larger canvas, both images aligned top-left.
    pub base_size: Option<[i32; 2]>,
    pub head_size: Option<[i32; 2]>,
    pub diff: Option<visualci_core::diff::DiffResult>,
    pub text_diff: Vec<visualci_core::text::LineChange>,
}

/// What a reviewer sees of a text snapshot beyond its line diff.
#[derive(Clone, Debug, serde::Serialize)]
pub struct TextDetail {
    /// `text`, `json` or `html`: how it was normalized and compared.
    pub format: String,
    pub base_lines: usize,
    pub head_lines: usize,
    /// JSON: the changes by path (`items[3].price: 10 → 12`), at most [`JSON_CHANGE_LIMIT`].
    pub json_changes: Vec<snapshot_text::PathChange>,
    pub json_changes_truncated: bool,
    /// Why it was compared differently from its format (JSON that didn't parse).
    pub note: Option<String>,
    /// The unified diff (`@@` hunks), for agents. Left out of the web app's JSON, which has the lines.
    #[serde(skip)]
    pub unified: String,
    /// Each side's whole normalized text: `None` for a side the snapshot doesn't have.
    pub base: Option<String>,
    pub head: Option<String>,
}

pub const JSON_CHANGE_LIMIT: usize = 200;

/// Everything a reviewer sees of a snapshot.
pub struct ReviewDetail {
    pub pages: Vec<PageDetail>,
    pub moved: Vec<visualci_core::text::MovedLine>,
    pub text: Option<TextDetail>,
}

/// Unchanged lines shown around each change, unless the reviewer asks for the whole text.
pub const DEFAULT_CONTEXT: usize = 3;

/// Every page of the comparison with presigned image URLs, text diffs (with `context` unchanged lines around each
/// change), the lines that moved to another page, and for text snapshots their format and JSON changes by path.
///
/// # Errors
/// On a database error.
pub async fn review_detail(snapshot: &Snapshot, store: &BlobStore, context: usize) -> laravel::Result<ReviewDetail> {
    let rows = pages::of(store, snapshot).await?;
    detail_of(snapshot, store, context, &rows).await
}

/// This snapshot in an earlier build of the same project, suite (build name) and branch: build `number`, or the newest earlier one where
/// it wasn't failed, removed or pending. Read through `effective_snapshots`, so a build that holds it as a sourced
/// group counts.
///
/// # Errors
/// On a database error.
pub async fn earlier(
    snapshot: &Snapshot,
    build: &Build,
    number: Option<i32>,
) -> laravel::Result<Option<(Build, Snapshot)>> {
    let (project_id, branch, before, suite) =
        (build.project_id, build.branch.as_str(), build.number, build.name.as_str());
    let (name, platform) = (snapshot.name.as_str(), snapshot.platform.as_str());
    let found: Option<Snapshot> = db::query!(
        "SELECT s.* FROM effective_snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE b.project_id = {project_id} AND b.name = {suite} AND b.branch = {branch} AND b.number < {before} \
           AND ({number}::INT IS NULL OR b.number = {number}) \
           AND s.name = {name} AND s.platform = {platform} AND s.state NOT IN ('failed', 'removed', 'pending') \
         ORDER BY b.number DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some(found) = found else { return Ok(None) };
    let Some(earlier_build) = Build::find(found.build_id).await? else { return Ok(None) };
    Ok(Some((earlier_build, found)))
}

/// The comparison of this snapshot's new side with an earlier build's new side (the previous build of the branch,
/// say): "did the fix answer the comment?". A view only: it changes no state, review or credits. Diffs are computed on
/// first use and cached like any other.
///
/// # Errors
/// When an image is missing or can't be diffed.
pub async fn review_detail_against(
    snapshot: &Snapshot,
    store: &BlobStore,
    earlier: &Snapshot,
    options: visualci_core::diff::DiffOptions,
    mask: &visualci_core::config::ImageMask,
    context: usize,
) -> laravel::Result<ReviewDetail> {
    let heads = async |s: &Snapshot| -> laravel::Result<Vec<Page>> {
        let mut rows: Vec<Page> = pages::of(store, s).await?.into_iter().filter(|r| r.head_index.is_some()).collect();
        rows.sort_by_key(|r| r.head_index);
        Ok(rows)
    };
    let (old, new) = (heads(earlier).await?, heads(snapshot).await?);
    let key = |r: &Page| r.head_image.clone().or_else(|| r.head_text.clone()).unwrap_or_default();
    let text =
        |rows: &[Page]| -> Vec<String> { rows.iter().map(|r| r.head_text.clone().unwrap_or_default()).collect() };
    let (old_text, new_text) = (text(&old), text(&new));
    let has_text = old_text.iter().chain(&new_text).any(|t| !t.is_empty());
    let ops = align_pages(
        &old.iter().map(key).collect::<Vec<_>>(),
        &new.iter().map(key).collect::<Vec<_>>(),
        has_text.then_some(old_text.as_slice()),
        has_text.then_some(new_text.as_slice()),
    );
    let row = |position: usize, op: &str, state: &str, b: Option<&Page>, h: Option<&Page>, diff_id: Option<i64>| Page {
        position: i32::try_from(position).unwrap_or(i32::MAX),
        op: op.into(),
        state: state.into(),
        head_index: h.and_then(|h| h.head_index),
        base_index: b.and_then(|b| b.head_index),
        head_image: h.and_then(|h| h.head_image.clone()),
        base_image: b.and_then(|b| b.head_image.clone()),
        head_text: h.and_then(|h| h.head_text.clone()),
        base_text: b.and_then(|b| b.head_text.clone()),
        diff_id,
    };
    let mut rows = Vec::new();
    for (position, op) in ops.iter().enumerate() {
        rows.push(match *op {
            PageOp::Unchanged { base: b, head: h } => {
                row(position, "unchanged", "unchanged", Some(&old[b]), Some(&new[h]), None)
            }
            PageOp::Inserted { head: h } => row(position, "inserted", "changed", None, Some(&new[h]), None),
            PageOp::Removed { base: b } => row(position, "removed", "changed", Some(&old[b]), None, None),
            PageOp::Changed { base: b, head: h } => {
                let (bp, hp) = (&old[b], &new[h]);
                match (&bp.head_image, &hp.head_image) {
                    (Some(bi), Some(hi)) => {
                        let diff = super::diffs::find_or_compute(store, bi, hi, options, mask, None).await?;
                        let state = if super::diffs::is_change(&diff) {
                            "changed"
                        } else {
                            super::diffs::unchanged_state(&diff)
                        };
                        row(position, "changed", state, Some(bp), Some(hp), Some(diff.id))
                    }
                    _ => {
                        let state = if bp.head_text == hp.head_text { "unchanged" } else { "changed" };
                        row(position, "changed", state, Some(bp), Some(hp), None)
                    }
                }
            }
        });
    }
    detail_of(snapshot, store, context, &rows).await
}

async fn detail_of(
    snapshot: &Snapshot,
    store: &BlobStore,
    context: usize,
    rows: &[Page],
) -> laravel::Result<ReviewDetail> {
    let mut pages = Vec::new();
    let (mut base_texts, mut head_texts) = (Vec::new(), Vec::new());
    // The images that still exist (retention deletes some), with their sizes where known.
    let named: Vec<String> = rows.iter().flat_map(|r| [r.head_image.clone(), r.base_image.clone()]).flatten().collect();
    let mut stored: HashMap<String, Option<[i32; 2]>> = HashMap::new();
    for chunk in named.chunks(10_000) {
        for b in Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await? {
            stored.insert(b.sha256, b.width.zip(b.height).map(|(w, h)| [w, h]));
        }
    }
    let size = |sha: &Option<String>| sha.as_ref().and_then(|s| stored.get(s).copied().flatten());
    for row in rows {
        if let (Some(i), Some(t)) = (row.base_index, &row.base_text) {
            base_texts.push((i, t.clone()));
        }
        if let (Some(i), Some(t)) = (row.head_index, &row.head_text) {
            head_texts.push((i, t.clone()));
        }
        let diff = match row.diff_id {
            Some(id) => Diff::find(id).await?,
            None => None,
        };
        let text_diff = if row.state == "unchanged" {
            Vec::new()
        } else {
            visualci_core::text::page_diff(
                row.base_text.as_deref().unwrap_or(""),
                row.head_text.as_deref().unwrap_or(""),
                context,
            )
        };
        let expired = [&row.head_image, &row.base_image].into_iter().flatten().any(|s| !stored.contains_key(s));
        let overlay = diff.as_ref().and_then(|d| d.overlay_blob.clone()).filter(|_| !expired);
        let url = |s: &Option<String>| s.as_ref().filter(|_| !expired).and_then(|s| store.download_url(s).ok());
        pages.push(PageDetail {
            position: row.position,
            op: row.op.clone(),
            state: row.state.clone(),
            head_index: row.head_index,
            base_index: row.base_index,
            head_url: url(&row.head_image),
            base_url: url(&row.base_image),
            overlay_url: overlay.as_ref().and_then(|s| store.download_url(s).ok()),
            expired,
            base_size: size(&row.base_image),
            head_size: size(&row.head_image),
            head_image: row.head_image.clone(),
            base_image: row.base_image.clone(),
            overlay_image: overlay,
            diff: diff.as_ref().and_then(super::diffs::result),
            text_diff,
        });
    }
    let ordered = |mut v: Vec<(i32, String)>| {
        v.sort_by_key(|(i, _)| *i);
        v.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
    };
    let text = text_format(snapshot).map(|format| {
        let row = rows.first();
        let base = row.and_then(|r| r.base_text.as_deref()).unwrap_or("");
        let head = row.and_then(|r| r.head_text.as_deref()).unwrap_or("");
        let mut detail = text_detail(format, base, head, row.is_some_and(|r| r.base_text.is_some()));
        detail.base = row.and_then(|r| r.base_text.clone());
        detail.head = row.and_then(|r| r.head_text.clone()).filter(|_| snapshot.state != "removed");
        detail
    });
    let moved = if text.is_some() {
        Vec::new()
    } else {
        visualci_core::text::moved_lines(&ordered(base_texts), &ordered(head_texts))
    };
    Ok(ReviewDetail { pages, moved, text })
}

/// The format a text was compared in, its JSON changes by path, and its unified diff. The stored texts are already
/// normalized, so JSON that doesn't parse here was compared as plain text.
#[must_use]
pub fn text_detail(format: Format, base: &str, head: &str, has_base: bool) -> TextDetail {
    let parse = |t: &str| serde_json::from_str::<serde_json::Value>(t);
    let (format, json_changes, truncated, note) = match format {
        Format::Json => match (parse(head), has_base.then(|| parse(base))) {
            (Ok(h), Some(Ok(b))) => {
                let (changes, more) = snapshot_text::json_changes(&b, &h, JSON_CHANGE_LIMIT);
                (Format::Json, changes, more, None)
            }
            (Ok(_), None) => (Format::Json, Vec::new(), false, None),
            (Ok(_), Some(Err(_))) => (
                Format::Json,
                Vec::new(),
                false,
                Some("the base wasn't valid JSON, so there are no changes by path".into()),
            ),
            (Err(e), _) => {
                (Format::Text, Vec::new(), false, Some(format!("not valid JSON ({e}), compared as plain text")))
            }
        },
        other => (other, Vec::new(), false, None),
    };
    TextDetail {
        format: format.as_str().to_string(),
        base_lines: base.lines().count(),
        head_lines: head.lines().count(),
        json_changes,
        json_changes_truncated: truncated,
        note,
        unified: snapshot_text::unified(base, head, DEFAULT_CONTEXT),
        base: None,
        head: None,
    }
}

/// How big a snapshot's change is, for putting the biggest in front of a reviewer first: the largest share of a page
/// that changed (an inserted or removed page counts whole; for text, the share of lines added or removed) and, to break
/// ties, how many pixels (or lines) changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct ChangeSize {
    pub fraction: f64,
    pub amount: i64,
}

/// The order snapshots are listed in for review.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReviewOrder {
    /// Changed snapshots, the largest change first; then added, removed, failed and the rest. The default.
    #[default]
    Change,
    /// By name.
    Name,
}

/// Each changed snapshot's [`ChangeSize`] in a build, by snapshot id. Changes are always the build's own rows.
///
/// # Errors
/// On a database error.
pub async fn change_sizes(build_id: i64) -> laravel::Result<HashMap<i64, ChangeSize>> {
    let mut sizes = HashMap::new();
    let pixels = db::query!(
        "SELECT p.snapshot_id, \
           MAX(CASE WHEN p.op IN ('inserted', 'removed') THEN 1.0 ELSE COALESCE(d.changed_fraction, 0) END)::FLOAT8 \
             AS fraction, \
           COALESCE(SUM(d.changed_pixels), 0)::BIGINT AS amount \
         FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id LEFT JOIN diffs d ON d.id = p.diff_id \
         WHERE s.build_id = {build_id} AND s.kind <> 'text' AND p.state = 'changed' GROUP BY p.snapshot_id"
    )
    .select()
    .await?;
    for r in pixels {
        sizes.insert(
            r.try_get::<i64>("snapshot_id")?,
            ChangeSize { fraction: r.try_get("fraction")?, amount: r.try_get("amount")? },
        );
    }
    let texts = db::query!(
        "SELECT p.snapshot_id, bt.body AS base_text, ht.body AS head_text FROM snapshot_pages p \
         JOIN snapshots s ON s.id = p.snapshot_id \
         LEFT JOIN texts bt ON bt.sha256 = p.base_text_sha LEFT JOIN texts ht ON ht.sha256 = p.head_text_sha \
         WHERE s.build_id = {build_id} AND s.kind = 'text' AND p.state = 'changed'"
    )
    .select()
    .await?;
    for r in texts {
        let base: String = r.try_get::<Option<String>>("base_text")?.unwrap_or_default();
        let head: String = r.try_get::<Option<String>>("head_text")?.unwrap_or_default();
        let changed = visualci_core::text::page_diff(&base, &head, 0).iter().filter(|l| l.tag != " ").count();
        let lines = base.lines().count().max(head.lines().count()).max(1);
        let size = ChangeSize {
            #[allow(clippy::cast_precision_loss)]
            fraction: (changed as f64 / lines as f64).min(1.0),
            amount: i64::try_from(changed).unwrap_or(i64::MAX),
        };
        let entry = sizes.entry(r.try_get::<i64>("snapshot_id")?).or_default();
        if size.fraction > entry.fraction {
            *entry = size;
        }
    }
    Ok(sizes)
}

/// The review order of a state: what needs a decision first.
fn state_rank(state: &str) -> u8 {
    match state {
        "changed" => 0,
        "added" => 1,
        "removed" => 2,
        "failed" => 3,
        "pending" => 4,
        "ignored" => 5,
        _ => 6,
    }
}

/// Sort a build's snapshots for review. Ties go by name and platform, so the order is the same every time.
pub fn sort_for_review(list: &mut [Snapshot], sizes: &HashMap<i64, ChangeSize>, order: ReviewOrder) {
    let by_name = |a: &Snapshot, b: &Snapshot| a.name.cmp(&b.name).then_with(|| a.platform.cmp(&b.platform));
    match order {
        ReviewOrder::Name => list.sort_by(by_name),
        ReviewOrder::Change => list.sort_by(|a, b| {
            let (sa, sb) =
                (sizes.get(&a.id).copied().unwrap_or_default(), sizes.get(&b.id).copied().unwrap_or_default());
            state_rank(&a.state)
                .cmp(&state_rank(&b.state))
                .then_with(|| sb.fraction.total_cmp(&sa.fraction))
                .then_with(|| sb.amount.cmp(&sa.amount))
                .then_with(|| by_name(a, b))
        }),
    }
}

/// How many of a branch's newest builds the flaky hint looks at, on the build's own branch and on the default branch.
pub const FLAKY_WINDOW: i64 = 8;

/// Above this many changes in a build the flaky hint isn't worked out: a change that big is the change itself, not a
/// few flaky screenshots, and reading every one of them across the windows would cost rows by the hundred thousand
/// (and pass PostgreSQL's 65,535 parameters).
pub const FLAKY_MAX_CHANGES: usize = 500;

/// Whether the flaky hint is worked out for a build with this many changed or added snapshots.
#[must_use]
pub const fn hints_flaky(changes: usize) -> bool {
    changes > 0 && changes <= FLAKY_MAX_CHANGES
}

/// How many other builds of the same commit the flaky hint compares with.
const SAME_COMMIT_WINDOW: i64 = 20;

/// Whether a run of versions, oldest first, changed at least three times and came back to an earlier version.
#[must_use]
pub fn flips(versions: &[String]) -> bool {
    let changes = versions.windows(2).filter(|w| w[0] != w[1]).count();
    let returned =
        versions.iter().enumerate().skip(1).any(|(i, v)| versions[i - 1] != *v && versions[..i - 1].contains(v));
    changes >= 3 && returned
}

/// The content of these snapshots (by name and platform) in each of these builds, as `(build id, version)` in build
/// order: one row a build. A version the comparison found the same as its baseline (unchanged, or changed only where
/// ignore rules mask) counts as the baseline's version: two runs a few anti-aliased pixels apart are the same version,
/// by the project's own threshold.
///
/// The baseline is read from `snapshots`, never `effective_snapshots`: that view repeats a snapshot's id for every
/// build that sources its group, so joining it on id gives one row for each of those builds (production, 6 Dec 2026:
/// a group sourced across hundreds of builds ran the build page out of memory).
///
/// # Errors
/// On a database error.
pub async fn versions_in(
    builds: &[i64],
    keys: &std::collections::HashSet<(String, String)>,
) -> laravel::Result<HashMap<(String, String), Vec<(i64, String)>>> {
    let mut out: HashMap<(String, String), Vec<(i64, String)>> = HashMap::new();
    if builds.is_empty() || keys.is_empty() {
        return Ok(out);
    }
    let mut names: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let rows = db::query!(
        "SELECT s.build_id, s.name, s.platform, \
           CASE WHEN s.state IN ('unchanged', 'ignored') AND b.source_fingerprint <> '' THEN b.source_fingerprint \
                ELSE s.source_fingerprint END AS version \
         FROM effective_snapshots s LEFT JOIN snapshots b ON b.id = s.base_snapshot_id \
         WHERE s.build_id IN ({...builds}) AND s.name IN ({...names}) AND s.source_fingerprint <> '' \
         AND s.state NOT IN ('removed', 'failed') \
         ORDER BY s.build_id"
    )
    .select()
    .await?;
    for r in rows {
        let key: (String, String) = (r.try_get("name")?, r.try_get("platform")?);
        if keys.contains(&key) {
            out.entry(key).or_default().push((r.try_get("build_id")?, r.try_get("version")?));
        }
    }
    Ok(out)
}

/// The snapshots of this build that look flaky, by name and platform. Only a hint for whoever reviews: nothing is
/// ignored or approved because of it. A snapshot looks flaky when either:
/// - another build of the suite at the same commit (a rerun, or the commit built on another branch) had other
///   content for it, in the same environment; or
/// - over the newest builds of its suite up to this one ([`FLAKY_WINDOW`]), on its own branch or on the default
///   branch, its content changed at least three times and came back to a version it had before (A, B, A, B).
///
/// # Errors
/// On a database error.
pub async fn flaky_in(build: &Build) -> laravel::Result<std::collections::HashSet<(String, String)>> {
    let (project_id, name, id, environment, commit) =
        (build.project_id, build.name.as_str(), build.id, build.environment.as_str(), build.commit_sha.as_str());
    let default_branch: String =
        db::query!("SELECT default_branch FROM projects WHERE id = {project_id}").scalar().await?.unwrap_or_default();
    let mut branches = vec![build.branch.clone()];
    if !default_branch.is_empty() && default_branch != build.branch {
        branches.push(default_branch);
    }
    let mut windows: Vec<Vec<i64>> = Vec::new();
    for branch in &branches {
        let ids: Vec<i64> = db::query!(
            "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND branch = {branch} \
             AND environment = {environment} AND id <= {id} ORDER BY id DESC LIMIT {FLAKY_WINDOW}"
        )
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get("id").ok())
        .collect();
        // Three changes need at least four builds.
        if ids.len() >= 4 {
            windows.push(ids);
        }
    }
    let same_commit: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE project_id = {project_id} AND name = {name} AND commit_sha = {commit} \
         AND environment = {environment} AND id <> {id} ORDER BY id DESC LIMIT {SAME_COMMIT_WINDOW}"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get("id").ok())
    .collect();

    // Only this build's changes get the hint (an unchanged snapshot has nothing to review), and only up to
    // [`FLAKY_MAX_CHANGES`] of them.
    let mine: std::collections::HashSet<(String, String)> =
        db::query!("SELECT name, platform FROM snapshots WHERE build_id = {id} AND state IN ('changed', 'added')")
            .select()
            .await?
            .iter()
            .filter_map(|r| Some((r.try_get("name").ok()?, r.try_get("platform").ok()?)))
            .collect();
    if !hints_flaky(mine.len()) {
        return Ok(std::collections::HashSet::new());
    }
    let mut all: Vec<i64> = windows.iter().flatten().copied().chain(same_commit.iter().copied()).collect();
    all.push(id);
    all.sort_unstable();
    all.dedup();
    let history = versions_in(&all, &mine).await?;

    let mut flaky = std::collections::HashSet::new();
    for (key, seen) in history {
        let mine = seen.iter().find(|(b, _)| *b == id).map(|(_, v)| v);
        let rerun_differs = mine.is_some_and(|mine| seen.iter().any(|(b, v)| same_commit.contains(b) && v != mine));
        let flipped = windows.iter().any(|window| {
            let run: Vec<String> = seen.iter().filter(|(b, _)| window.contains(b)).map(|(_, v)| v.clone()).collect();
            flips(&run)
        });
        if rerun_differs || flipped {
            flaky.insert(key);
        }
    }
    Ok(flaky)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flipping_back_and_forth_is_flaky() {
        let run = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
        assert!(flips(&run("ABAB")));
        assert!(flips(&run("AABBAAB")));
        assert!(flips(&run("ABCA")));
        assert!(!flips(&run("AAAA")));
        assert!(!flips(&run("ABCD")));
        assert!(!flips(&run("ABA")));
        assert!(!flips(&run("AABBA")));
    }

    #[test]
    fn a_build_that_changed_too_much_gets_no_flaky_hint() {
        assert!(!hints_flaky(0), "nothing changed");
        assert!(hints_flaky(1) && hints_flaky(FLAKY_MAX_CHANGES));
        assert!(!hints_flaky(FLAKY_MAX_CHANGES + 1), "3,600 changes would read 133k rows");
    }

    #[test]
    fn json_detail_lists_changes_by_path() {
        let d = text_detail(Format::Json, "{\"price\": 10, \"x\": 1}", "{\"price\": 12, \"x\": 1}", true);
        assert_eq!(d.format, "json");
        assert_eq!(
            d.json_changes.iter().map(snapshot_text::PathChange::line).collect::<Vec<_>>(),
            vec!["price: 10 → 12"]
        );
        assert!(d.unified.contains("@@"));
        let bad = text_detail(Format::Json, "", "{oops", false);
        assert_eq!(bad.format, "text");
        assert!(bad.note.unwrap().contains("not valid JSON"));
    }
}
