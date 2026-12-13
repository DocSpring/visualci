//! Comparing a snapshot with its baseline, page by page, and the "visualci.yml" item.

use laravel::db;
use laravel::model::update;
use visualci_core::align::{PageOp, align_pages};
use visualci_core::snapshot_text::{self, Format};

use super::build_settings::BuildSettings;
use super::pages::{self};
use super::renders::RenderPage;
use super::snapshots::{CONFIG_NAME, CONFIG_PLATFORM, text_format};
use crate::models::{Blob, IgnoredChange, Project, Snapshot, Variant};
use crate::storage::BlobStore;

#[path = "compare_rows.rs"]
mod rows;
use rows::page_row;

/// The exact-match passes below take a baseline row `bl` only when it's current for the snapshot's build: the same
/// suite, a CI approval on the build's base branch (`baselines::base_branch`: a merge queue's base from its branch's
/// name, its pull request's target, else the default branch) or on the default branch at a commit in the build's history, or one from the build's own branch
/// (local approvals count on their own branch only, and another branch's never count), and not superseded by a later
/// approval of the same snapshot on the same branch and environment. (Rejected approvals are deleted.)
/// The snapshot's pages: a document's rendered pages, or an image or a text as a single page.
///
/// # Errors
/// When a render or blob is missing.
pub async fn snapshot_pages(snapshot: &Snapshot, store: &BlobStore) -> laravel::Result<Vec<RenderPage>> {
    match snapshot.kind.as_str() {
        "document" => {
            let render_id = snapshot.render_id.ok_or_else(|| laravel::Error::msg("a document without a render"))?;
            let render = crate::models::Render::find_or_fail(render_id).await?;
            super::renders::with_text(super::renders::pages(&render)).await
        }
        "image" => {
            let sha = snapshot.source_blob.clone().ok_or_else(|| laravel::Error::msg("an image without a file"))?;
            let blob =
                Blob::find(sha.clone()).await?.ok_or_else(|| laravel::Error::msg("the image's file is missing"))?;
            let (fingerprint, width, height) = super::blobs::image_info(blob, store).await?;
            Ok(vec![RenderPage {
                image: sha,
                image_fingerprint: fingerprint.clone(),
                fingerprint,
                width,
                height,
                text_sha: String::new(),
                layout_sha: String::new(),
                layout: String::new(),
                text: String::new(),
            }])
        }
        _ => {
            let sha = snapshot.source_blob.clone().ok_or_else(|| laravel::Error::msg("a text without a file"))?;
            let text = String::from_utf8_lossy(&store.get(&sha).await?).into_owned();
            Ok(vec![RenderPage {
                image: String::new(),
                image_fingerprint: String::new(),
                fingerprint: snapshot.source_fingerprint.clone(),
                width: 0,
                height: 0,
                text_sha: String::new(),
                layout_sha: String::new(),
                layout: String::new(),
                text,
            }])
        }
    }
}

async fn set_state(snapshot: &mut Snapshot, state: &str, base_id: Option<i64>) -> laravel::Result<()> {
    let state = state.to_string();
    update!(snapshot { state, base_snapshot_id: base_id, error: None }).await
}

/// Mark a snapshot failed with the reason.
///
/// # Errors
/// On a database error.
pub async fn mark_failed(snapshot: &mut Snapshot, error: &str) -> laravel::Result<()> {
    let error = Some(error.to_string());
    update!(snapshot { state: "failed", error }).await
}

/// Compare with the baseline snapshot (or record it as added), storing its pages unless every one is the same as the
/// base's ([`pages::plain_unchanged`]). Sets the snapshot's state. A comparison whose writes meet another's locks
/// (a deadlock between a build's comparisons storing the same texts) runs again from the start, which replaces what
/// it stored: [`outage::retry_contended`](super::outage::retry_contended).
///
/// # Errors
/// When a page can't be loaded or diffed.
pub async fn compare(
    snapshot: &mut Snapshot,
    store: &BlobStore,
    settings: &BuildSettings<'_>,
    base: Option<&Snapshot>,
) -> laravel::Result<()> {
    let done = super::outage::retry_contended(|| {
        let mut attempt = snapshot.clone();
        async move { Box::pin(compare_once(&mut attempt, store, settings, base)).await.map(|()| attempt) }
    })
    .await?;
    *snapshot = done;
    Ok(())
}

/// Why a comparison failed, as its snapshot says it. A database error is VisualCI's, never the test's, and says so. The
/// ones a retry gets past (an outage, a deadlock: `outage::out_of_reach`) never fail a snapshot, so this one would
/// fail again: no advice to retry.
#[must_use]
pub fn failure_message(e: &laravel::Error) -> String {
    let ours = e.chain().any(|c| c.is::<laravel::db::sqlx::Error>());
    if ours {
        format!("VisualCI's server failed to compare this snapshot, not your test: {e}")
    } else {
        format!("comparison failed: {e}")
    }
}

/// One try of [`compare`].
async fn compare_once(
    snapshot: &mut Snapshot,
    store: &BlobStore,
    settings: &BuildSettings<'_>,
    base: Option<&Snapshot>,
) -> laravel::Result<()> {
    let project = settings.project;
    // Text is compared in the head's format, base and head alike, after the head's ignore rules (its build's file or
    // the project's, and the test's own).
    let rules = settings.compiled_rules(snapshot);
    let format = text_format(snapshot);
    // A document's pdf_text_patterns: matched text drops out of its pages' text, and is masked on their images.
    let pdf_patterns = settings.compiled_pdf_text_patterns(snapshot);
    let normalize = |mut pages: Vec<RenderPage>| {
        for p in &mut pages {
            if let Some(format) = format {
                p.text = snapshot_text::normalize(format, &p.text, &rules).text;
            } else if !pdf_patterns.is_empty() {
                p.text = visualci_core::pdf_text::strip(&p.text, &pdf_patterns);
            }
        }
        pages
    };
    let head_pages = normalize(snapshot_pages(snapshot, store).await?);
    let mut rows = Vec::new();

    let Some(base) = base else {
        for (i, page) in head_pages.iter().enumerate() {
            rows.push(page_row(i, "inserted", "changed", Some((i, page)), None, None));
        }
        pages::store(snapshot.id, rows).await?;
        return set_state(snapshot, "added", None).await;
    };

    let base_pages = if base.kind == snapshot.kind {
        normalize(snapshot_pages(base, store).await?)
    } else {
        snapshot_pages(base, store).await?
    };
    let fp = |pages: &[RenderPage]| pages.iter().map(|p| p.fingerprint.clone()).collect::<Vec<_>>();
    let text = |pages: &[RenderPage]| pages.iter().map(|p| p.text.clone()).collect::<Vec<_>>();
    let (base_text, head_text) = (text(&base_pages), text(&head_pages));
    let has_text = base_text.iter().chain(&head_text).any(|t| !t.is_empty());
    let ops = align_pages(
        &fp(&base_pages),
        &fp(&head_pages),
        has_text.then_some(base_text.as_slice()),
        has_text.then_some(head_text.as_slice()),
    );

    let selection = settings.pages(snapshot);
    let options = settings.diff_options(snapshot);
    let mask = settings.image_mask(snapshot);
    let max_changed = settings.max_changed(snapshot);
    let (mut changed, mut ignored) = (false, false);
    let mut matched_environment: Option<String> = None;
    for (position, op) in ops.iter().enumerate() {
        if let Some(row) = rows::left_out(selection.as_ref(), position, *op, &base_pages, &head_pages) {
            rows.push(row);
            continue;
        }
        let row = match *op {
            PageOp::Unchanged { base: b, head: h } => {
                page_row(position, "unchanged", "unchanged", Some((h, &head_pages[h])), Some((b, &base_pages[b])), None)
            }
            PageOp::Inserted { head: h } => {
                changed = true;
                page_row(position, "inserted", "changed", Some((h, &head_pages[h])), None, None)
            }
            PageOp::Removed { base: b } => {
                changed = true;
                page_row(position, "removed", "changed", None, Some((b, &base_pages[b])), None)
            }
            PageOp::Changed { base: b, head: h } => {
                let (bp, hp) = (&base_pages[b], &head_pages[h]);
                // Only a changed pair's layouts, two at a time: a long document's would take a lot of memory at once.
                let layouts = if pdf_patterns.is_empty() {
                    std::collections::HashMap::new()
                } else {
                    super::renders::layouts(&[bp, hp]).await?
                };
                let (bl, hl) = (layouts.get(&bp.layout_sha), layouts.get(&hp.layout_sha));
                let mask = with_text_masks(&mask, &pdf_patterns, bl, hl);
                let (state, diff_id, matched) =
                    page_state(snapshot, store, project, h, bp, hp, options, &mask, max_changed).await?;
                if matched.is_some() {
                    matched_environment = matched;
                }
                match state {
                    "changed" => changed = true,
                    "ignored" => ignored = true,
                    _ => {}
                }
                // A pair whose PDFs differ but draw the same pixels and text (LibreOffice writes a new PDF on every
                // conversion) is an unchanged page: its row says so, as `get_snapshot`'s other views do. Only an
                // unchanged one: a text snapshot's pages have no images, so their empty images always match.
                let identical = state == "unchanged" && same_pixels(bp, hp) && !text_changed(bp, hp);
                let op = if identical { "unchanged" } else { "changed" };
                page_row(position, op, state, Some((h, hp)), Some((b, bp)), diff_id)
            }
        };
        rows.push(row);
    }
    // Neither side has pages: PDFs the renderer couldn't open (encrypted, sc-10424), whose source fingerprints tell them
    // apart (by structure where it can be read, sc-10569, else by bytes); or PDFs with no pages at all, the same
    // whatever their bytes (a producer's dates and IDs) unless only one of them is empty.
    if head_pages.is_empty()
        && base_pages.is_empty()
        && snapshot.source_fingerprint != base.source_fingerprint
        && !(no_pages_at_all(snapshot.render_id).await? && no_pages_at_all(base.render_id).await?)
    {
        changed = true;
    }
    if pages::plain_unchanged(&rows) {
        pages::store(snapshot.id, Vec::new()).await?;
    } else {
        pages::store(snapshot.id, rows).await?;
    }
    let state = if changed {
        "changed"
    } else if ignored {
        "ignored"
    } else {
        "unchanged"
    };
    // "matched local-mac": it passed on another environment's approved image, not its own baseline.
    let matched_environment = if changed { None } else { matched_environment };
    if snapshot.matched_environment != matched_environment {
        update!(snapshot { matched_environment }).await?;
    }
    set_state(snapshot, state, Some(base.id)).await
}

/// Whether a render drew a PDF with no pages at all (the renderer's `empty` report, its warning
/// [`super::renders::EMPTY_WARNING`]'s), not one it couldn't open.
///
/// # Errors
/// On a database error.
async fn no_pages_at_all(render_id: Option<i64>) -> laravel::Result<bool> {
    let Some(id) = render_id else { return Ok(false) };
    let render = crate::models::Render::find(id).await?;
    Ok(render.and_then(|r| r.warning).is_some_and(|w| w.starts_with(super::renders::EMPTY_WARNING)))
}

/// A document snapshot's pages from its render (their layouts' hashes, no text), for `pdf_text_patterns`: none when
/// `patterns` is empty or the snapshot has no render.
///
/// # Errors
/// On a database error.
pub async fn render_pages(
    snapshot: &Snapshot,
    patterns: &[(String, regex::Regex)],
) -> laravel::Result<Vec<RenderPage>> {
    let Some(render_id) = snapshot.render_id.filter(|_| !patterns.is_empty()) else { return Ok(Vec::new()) };
    Ok(crate::models::Render::find(render_id).await?.map(|r| super::renders::pages(&r)).unwrap_or_default())
}

/// `mask` with the areas where `patterns` match the base and head pages' text ([`visualci_core::pdf_text`]).
pub fn with_text_masks(
    mask: &visualci_core::config::ImageMask,
    patterns: &[(String, regex::Regex)],
    base: Option<&visualci_core::pdf_text::Layout>,
    head: Option<&visualci_core::pdf_text::Layout>,
) -> visualci_core::config::ImageMask {
    let mut out = mask.clone();
    if !patterns.is_empty() {
        out.text = visualci_core::pdf_text::masks_for_pages(base, head, patterns);
    }
    out
}

/// The state of a page whose fingerprint changed: identical pixels (a change when its text differs), an accepted
/// variant, an image approved before, within the threshold, different only inside the masked areas, within
/// `max_changed`, an ignored change, or a change. With the diff, and the
/// other environment it matched.
/// Whether two drawn pages are the same image: the same PNG, or the same pixels in another encoding.
fn same_pixels(base: &RenderPage, head: &RenderPage) -> bool {
    base.image == head.image || (!head.image_fingerprint.is_empty() && base.image_fingerprint == head.image_fingerprint)
}

/// Whether two pages' text differs. Both sides need their text: a render from before text extraction has none.
fn text_changed(base: &RenderPage, head: &RenderPage) -> bool {
    !base.text_sha.is_empty() && !head.text_sha.is_empty() && base.text_sha != head.text_sha
}

#[allow(clippy::too_many_arguments)]
async fn page_state(
    snapshot: &Snapshot,
    store: &BlobStore,
    project: &Project,
    head_index: usize,
    base: &RenderPage,
    head: &RenderPage,
    options: visualci_core::diff::DiffOptions,
    mask: &visualci_core::config::ImageMask,
    max_changed: Option<visualci_core::tolerance::MaxChanged>,
) -> laravel::Result<(&'static str, Option<i64>, Option<String>)> {
    let (project_id, build_id) = (project.id, snapshot.build_id);
    let (name, platform) = (snapshot.name.as_str(), snapshot.platform.as_str());
    // A pull request's own approvals in its own environment carry instead (see "Approved before" below)
    let own_env = snapshot.environment.as_str();
    if snapshot.kind == "text" {
        if base.text == head.text {
            return Ok(("unchanged", None, None));
        }
        // Exactly this text was approved for this snapshot on the build's own or base branch (in
        // another environment, or before a change since): it passes, as an image would.
        let fingerprint = snapshot.source_fingerprint.as_str();
        let approved: Option<i32> = db::query!(
            "SELECT 1 FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id \
             WHERE bl.project_id = {project_id} AND bl.name = {name} AND bl.platform = {platform} AND bl.approval <> 'merged' \
               AND s.source_fingerprint = {fingerprint} AND bl.build_name = (SELECT name FROM builds WHERE id = {build_id}) \
               AND EXISTS (SELECT 1 FROM builds b JOIN projects pr ON pr.id = b.project_id WHERE b.id = {build_id} \
                 AND ((bl.branch = b.branch AND (b.mode <> 'ci' OR b.pr_number IS NULL OR s.environment <> {own_env})) \
                   OR (bl.mode = 'ci' AND ( \
                   bl.branch = CASE WHEN b.pr_number IS NULL AND b.branch ~ '^gh-readonly-queue/.+/pr-[0-9]+-[0-9a-fA-F]{{40}}$' \
                       THEN substring(b.branch from '^gh-readonly-queue/(.+)/pr-[0-9]+-[0-9a-fA-F]{{40}}$') \
                     WHEN b.pr_number IS NOT NULL AND COALESCE(b.base_branch, '') NOT IN ('', b.branch) \
                       AND b.branch <> pr.default_branch THEN b.base_branch ELSE pr.default_branch END \
                     OR (bl.branch = pr.default_branch AND (bl.commit_sha = b.commit_sha \
                       OR b.parent_commits @> jsonb_build_array(bl.commit_sha))))))) \
               AND NOT EXISTS (SELECT 1 FROM baselines b2 WHERE b2.project_id = bl.project_id \
                 AND b2.build_name = bl.build_name AND b2.name = bl.name AND b2.platform = bl.platform \
                 AND b2.environment = bl.environment AND b2.branch = bl.branch AND b2.id > bl.id) LIMIT 1"
        )
        .scalar()
        .await?;
        return Ok((if approved.is_some() { "variant" } else { "changed" }, None, None));
    }
    if same_pixels(base, head) {
        // The same pixels with other text (an invisible OCR layer redone, DocSpring/visualci#474) is a change to review,
        // shown by its text diff.
        return Ok((if text_changed(base, head) { "changed" } else { "unchanged" }, None, None));
    }
    let page_index = i32::try_from(head_index).unwrap_or(i32::MAX);
    let is_variant = Variant::query()
        .filter(
            Variant::project_id.eq(project_id)
                & Variant::name.eq(name)
                & Variant::platform.eq(platform)
                & Variant::page_index.eq(page_index)
                & Variant::image.eq(head.image.as_str()),
        )
        .exists()
        .await?;
    if is_variant {
        return Ok(("variant", None, None));
    }
    // Approved before: a current baseline, in any environment, on the build's own branch or the default branch, with
    // exactly this image as this page (the same page of a document: a page swapped with another isn't approved): its
    // own environment's first, then CI's. Covers other environments (a Linux agent's screenshot that matches the
    // approved Mac one passes). The build's base branch (its pull request's target, else the default branch) counts,
    // and the default branch through the build's history. Another branch's approvals never count: a pull request's
    // reach its base branch only at its merge (`baselines::record_merge`). A pull request's CI build doesn't count its
    // own branch's in its own environment either: the page stays changed, so its check and comment still list what
    // the pull request changes, and the approval carries (`carried_approvals`, "approved earlier on this branch").
    // Nor does a merged pull request's approval: it counts only as the baseline, where it still stands
    // (`baselines::merges::standing`), or a pull request branched before another merge would pass its old version.
    let image = head.image.as_str();
    let environment = snapshot.environment.as_str();
    let approved: Option<String> = db::query!(
        "SELECT s.environment FROM baselines bl \
         JOIN snapshots s ON s.id = bl.snapshot_id JOIN snapshot_pages p ON p.snapshot_id = s.id \
         WHERE bl.project_id = {project_id} AND bl.name = {name} AND bl.platform = {platform} AND p.head_image = {image} \
           AND bl.approval <> 'merged' \
           AND p.head_index = {page_index} \
           AND bl.build_name = (SELECT name FROM builds WHERE id = {build_id}) \
               AND EXISTS (SELECT 1 FROM builds b JOIN projects pr ON pr.id = b.project_id WHERE b.id = {build_id} \
                 AND ((bl.branch = b.branch AND (b.mode <> 'ci' OR b.pr_number IS NULL OR s.environment <> {own_env})) \
                   OR (bl.mode = 'ci' AND ( \
                   bl.branch = CASE WHEN b.pr_number IS NULL AND b.branch ~ '^gh-readonly-queue/.+/pr-[0-9]+-[0-9a-fA-F]{{40}}$' \
                       THEN substring(b.branch from '^gh-readonly-queue/(.+)/pr-[0-9]+-[0-9a-fA-F]{{40}}$') \
                     WHEN b.pr_number IS NOT NULL AND COALESCE(b.base_branch, '') NOT IN ('', b.branch) \
                       AND b.branch <> pr.default_branch THEN b.base_branch ELSE pr.default_branch END \
                     OR (bl.branch = pr.default_branch AND (bl.commit_sha = b.commit_sha \
                       OR b.parent_commits @> jsonb_build_array(bl.commit_sha))))))) \
               AND NOT EXISTS (SELECT 1 FROM baselines b2 WHERE b2.project_id = bl.project_id \
                 AND b2.build_name = bl.build_name AND b2.name = bl.name AND b2.platform = bl.platform \
                 AND b2.environment = bl.environment AND b2.branch = bl.branch AND b2.id > bl.id) \
         ORDER BY (s.environment = {environment}) DESC, (s.environment = 'ci') DESC, bl.id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    if let Some(env) = approved {
        let other = (env != snapshot.environment).then_some(env);
        return Ok(("variant", None, other));
    }
    let diff =
        super::diffs::find_or_compute(store, &base.image, &head.image, options, mask, Some(snapshot.build_id)).await?;
    let state = super::diffs::state_of(&diff, max_changed);
    if state != "changed" {
        return Ok((state, Some(diff.id), None));
    }
    if let Some(fingerprint) = &diff.fingerprint {
        let is_ignored = IgnoredChange::query()
            .filter(
                IgnoredChange::project_id.eq(project_id)
                    & IgnoredChange::name.eq(name)
                    & IgnoredChange::platform.eq(platform)
                    & IgnoredChange::page_index.eq(page_index)
                    & IgnoredChange::fingerprint.eq(fingerprint.as_str()),
            )
            .exists()
            .await?;
        if is_ignored {
            return Ok(("ignored", Some(diff.id), None));
        }
    }
    Ok(("changed", Some(diff.id), None))
}

/// The "visualci.yml" item's text for these review settings (`BuildSettings::review_settings`): normalized JSON.
fn config_text(settings: &serde_json::Value) -> String {
    snapshot_text::normalize(Format::Json, &settings.to_string(), &Default::default()).text
}

/// The `source_fingerprint` a build with these review settings gives its "visualci.yml" item, had it one.
#[must_use]
pub fn config_fingerprint(settings: &serde_json::Value) -> String {
    visualci_core::sha256_hex(config_text(settings).as_bytes())
}

/// Add the "visualci.yml" item to a build: a changed text snapshot whose diff is the settings that decide what counts
/// as a change, base against head. It's reviewed like any change, so loosened rules can't pass unseen.
///
/// # Errors
/// On a database error.
pub async fn record_config_change(
    build_id: i64,
    base_build_id: i64,
    base_id: Option<i64>,
    base: &serde_json::Value,
    head: &serde_json::Value,
) -> laravel::Result<Snapshot> {
    let (base_text, head_text) = (config_text(base), config_text(head));
    let page = |t: &str| RenderPage {
        image: String::new(),
        image_fingerprint: String::new(),
        fingerprint: visualci_core::sha256_hex(t.as_bytes()),
        width: 0,
        height: 0,
        text_sha: String::new(),
        layout_sha: String::new(),
        layout: String::new(),
        text: t.to_string(),
    };
    let source_fingerprint = config_fingerprint(head);
    // Reviewed before a retry ([`super::retries`]): the same settings keep that review.
    let kept =
        laravel::cache::get::<(String, String)>(&super::retries::config_review_key(build_id)).await.ok().flatten();
    let review = kept.filter(|(fingerprint, _)| *fingerprint == source_fingerprint).map(|(_, review)| review);
    let snapshot = laravel::model::create!(Snapshot {
        pid: laravel::str::uuid7(),
        build_id: build_id,
        name: CONFIG_NAME,
        platform: CONFIG_PLATFORM,
        kind: "text",
        format: Some("json".to_string()),
        source_fingerprint: source_fingerprint,
        source_blob: None,
        render_id: None,
        engine: None,
        threshold: None,
        ignore_anti_aliasing: None,
        meta: serde_json::json!({ "config": true, "base_build_id": base_build_id }),
        state: "changed",
        base_snapshot_id: base_id,
        review: review,
        error: None,
        matched_environment: None,
        baseline_id: None,
        matches_build_id: None,
    })
    .await?;
    let (b, h) = (page(&base_text), page(&head_text));
    pages::store(snapshot.id, vec![page_row(0, "changed", "changed", Some((0, &h)), Some((0, &b)), None)]).await?;
    Ok(snapshot)
}
