//! Renders: a source (a PDF) turned into page images by one renderer. Cached per project by (source fingerprint,
//! renderer), so a document that hasn't changed is never drawn twice, whichever build, branch or laptop sends it.
//! Never across projects: the fingerprint is the client's word, and another account's render under it would be
//! compared in place of the project's own PDF.

use laravel::db;
use laravel::model::update;
use serde::{Deserialize, Serialize};

use crate::models::Render;

/// A claim older than this is treated as abandoned (the renderer died) and the render is handed out again.
pub const CLAIM_TIMEOUT_SECONDS: i64 = 600;
pub const MAX_ATTEMPTS: i32 = 3;
/// A render `verifying` (its report accepted, its page images being checked by `jobs::finish_render`) that no check is
/// working on (`finishing_until` unset or past) has its check queued again by the sweep this long after its report or
/// its last re-queue (`verify_checked_at`): a lost job, or one an old worker refused during a deploy.
pub const VERIFY_RECHECK_SECONDS: i64 = 120;
/// How long a `renders.finish` run holds a render (`finishing_until`): longer than the job's 2-minute timeout.
pub const FINISH_LEASE_SECONDS: i64 = 180;
/// A render `verifying`, with no check working on it, whose check hasn't been queued for this long: the sweep isn't
/// running (`visualci_renders_overdue{state="verifying"}`).
pub const VERIFY_OVERDUE_SECONDS: i64 = 600;
/// A render still `verifying` this long after its report (`reported_at`) fails.
pub const VERIFY_GIVE_UP_SECONDS: i64 = 3600;
/// Page images [`check_images`] checks in the blob store at once.
const CHECK_CONCURRENCY: usize = 16;

/// One rendered page, as stored in `renders.pages`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderPage {
    /// SHA-256 of the page's PNG (a blob).
    pub image: String,
    /// Pixel fingerprint of the PNG.
    pub image_fingerprint: String,
    /// The page's PDF fingerprint (what it draws): the alignment key.
    pub fingerprint: String,
    pub width: u32,
    pub height: u32,
    /// SHA-256 of the page's extracted text (`texts`): what `renders.pages` stores.
    #[serde(default)]
    pub text_sha: String,
    /// The page's extracted text: sent by the renderer, and filled from `texts` by [`with_text`]. Never stored here.
    #[serde(default, skip_serializing)]
    pub text: String,
    /// SHA-256 of the page's text with its position (`texts`), for `pdf_text_patterns` ([`visualci_core::pdf_text`]):
    /// only in a render whose key has `+text`, and `""` when the page has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layout_sha: String,
    /// The page's layout as JSON: sent by the renderer, and loaded from `texts` by [`layouts`]. Never stored here.
    #[serde(default, skip_serializing)]
    pub layout: String,
}

/// A render's pages, without their text.
#[must_use]
pub fn pages(render: &Render) -> Vec<RenderPage> {
    serde_json::from_value(render.pages.clone()).unwrap_or_default()
}

/// Fill in pages' text from `texts`.
///
/// # Errors
/// On a database error.
pub async fn with_text(mut pages: Vec<RenderPage>) -> laravel::Result<Vec<RenderPage>> {
    let shas: Vec<String> = pages.iter().map(|p| p.text_sha.clone()).collect();
    let texts = crate::storage::texts::load(&shas).await?;
    for p in &mut pages {
        if let Some(t) = texts.get(&p.text_sha) {
            p.text.clone_from(t);
        }
    }
    Ok(pages)
}

/// The layouts of these pages, by `layout_sha`: pages without one, or whose layout doesn't parse, have none.
///
/// # Errors
/// On a database error.
pub async fn layouts(
    pages: &[&RenderPage],
) -> laravel::Result<std::collections::HashMap<String, visualci_core::pdf_text::Layout>> {
    let shas: Vec<String> = pages.iter().filter(|p| !p.layout_sha.is_empty()).map(|p| p.layout_sha.clone()).collect();
    if shas.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let texts = crate::storage::texts::load(&shas).await?;
    Ok(texts.into_iter().filter_map(|(sha, json)| Some((sha, serde_json::from_str(&json).ok()?))).collect())
}

/// The render for this source, queued when it doesn't exist yet (or failed before, under [`MAX_ATTEMPTS`]). A new one
/// records `made_by`, the build that pays for its pages (`None` for work no build pays for, such as the demo's).
///
/// # Errors
/// On a database error.
pub async fn find_or_queue(
    project_id: i64,
    fingerprint: &str,
    renderer: &str,
    source_blob: &str,
    made_by: Option<i64>,
) -> laravel::Result<Render> {
    find_or_queue_as(project_id, fingerprint, renderer, source_blob, made_by, false).await
}

/// [`find_or_queue`], saying whether the render it queues (or queues again) is a renderer update: a base's PDF drawn
/// again only because VisualCI's renderer version changed, whose pages `made_by` isn't charged for. A render that
/// already exists keeps what it was.
///
/// # Errors
/// On a database error.
pub async fn find_or_queue_as(
    project_id: i64,
    fingerprint: &str,
    renderer: &str,
    source_blob: &str,
    made_by: Option<i64>,
    renderer_update: bool,
) -> laravel::Result<Render> {
    let (stored, found) = stored_copy(project_id, fingerprint, source_blob).await?;
    let source_blob = stored.as_str();
    db::query!(
        "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, made_by_build_id, renderer_update) \
         VALUES ({project_id}, {fingerprint}, {renderer}, {source_blob}, {made_by}, {renderer_update}) \
         ON CONFLICT (project_id, source_fingerprint, renderer) DO UPDATE SET used_at = now() \
         WHERE renders.used_at IS NULL OR renders.used_at < now() - interval '1 hour'"
    )
    .insert()
    .await?;
    let mut render = Render::query()
        .filter(
            Render::project_id.eq(project_id)
                & Render::source_fingerprint.eq(fingerprint)
                & Render::renderer.eq(renderer),
        )
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the queued render wasn't saved"))?;
    // A render that failed reading a file the store doesn't have gets fresh attempts once a stored copy turns up (never
    // for another missing file, which would only fail again). One
    // that failed on a stored file keeps its failure: the same document as other bytes would fail the same way.
    let new_source = render.state == "failed"
        && found
        && render.source_blob != source_blob
        && !crate::models::Blob::find(render.source_blob.clone()).await?.is_some_and(|b| super::blobs::is_uploaded(&b));
    if render.state == "failed" && (render.attempts < MAX_ATTEMPTS || new_source) {
        let source_blob = source_blob.to_string();
        update!(render { state: "queued", source_blob }).await?;
        if new_source {
            let id = render.id;
            db::query!("UPDATE renders SET attempts = 0, error = NULL WHERE id = {id}").update().await?;
            render.attempts = 0;
            render.error = None;
        }
        // The build that queues it again pays for its pages: the one whose attempt failed was charged without them.
        let id = render.id;
        db::query!(
            "UPDATE renders SET made_by_build_id = {made_by}, renderer_update = {renderer_update} WHERE id = {id}"
        )
        .update()
        .await?;
        render.renderer_update = renderer_update;
    }
    Ok(render)
}

/// A stored file with this PDF's content, to draw it from: `source_blob` when it was stored, else the file an earlier
/// render of the same fingerprint was drawn from. A PDF whose fingerprint was already drawn isn't uploaded
/// (`snapshots::register`'s `needs_upload`), so its snapshot names a file the store never had: drawing that one again
/// under a new renderer version would fail (incident, 6 Dec 2026: ten base redraws failed with 404s after the pdfbox
/// renderer update). `source_blob` when no stored copy exists; the second value says whether one was found.
///
/// # Errors
/// On a database error.
async fn stored_copy(project_id: i64, fingerprint: &str, source_blob: &str) -> laravel::Result<(String, bool)> {
    let row = db::query!(
        "SELECT b.sha256 FROM blobs b \
         WHERE b.uploaded_at IS NOT NULL AND NOT b.deleting AND (b.sha256 = {source_blob} OR b.sha256 IN ( \
           SELECT r.source_blob FROM renders r WHERE r.project_id = {project_id} \
             AND r.source_fingerprint = {fingerprint})) \
         ORDER BY b.sha256 = {source_blob} DESC, b.uploaded_at DESC LIMIT 1"
    )
    .select()
    .await?;
    Ok(match row.first() {
        Some(r) => (r.try_get("sha256")?, true),
        None => (source_blob.to_string(), false),
    })
}

/// Note that a snapshot reuses this render now (at most once an hour): retention leaves its images and texts alone for
/// a day after.
///
/// # Errors
/// On a database error.
pub async fn mark_used(render_id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE renders SET used_at = now() \
         WHERE id = {render_id} AND (used_at IS NULL OR used_at < now() - interval '1 hour')"
    )
    .update()
    .await?;
    Ok(())
}

/// [`mark_used`] for many renders, in one statement.
///
/// # Errors
/// On a database error.
pub async fn mark_all_used(ids: &[i64]) -> laravel::Result<()> {
    for chunk in ids.chunks(10_000) {
        db::query!(
            "UPDATE renders SET used_at = now() \
             WHERE id IN ({...chunk}) AND (used_at IS NULL OR used_at < now() - interval '1 hour')"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// The PDF's fingerprint, as the renderer computed it from the file it drew (sc-8999): kept on the source blob, where
/// it has none yet, so a later run naming the file only by its hash is matched with no upload. A render queued under
/// the file's hash (a snapshot sent without a fingerprint, [`super::processing`]) moves to its fingerprint, unless the
/// project already has a render under it, so later runs that send the fingerprint find it.
///
/// # Errors
/// On a database error.
async fn record_document_fingerprint(render: &mut Render, fingerprint: &str) -> laravel::Result<()> {
    if !is_hex_sha256(fingerprint) {
        return Ok(());
    }
    let (id, blob) = (render.id, render.source_blob.as_str());
    db::query!("UPDATE blobs SET pdf_fingerprint = {fingerprint} WHERE sha256 = {blob} AND pdf_fingerprint IS NULL")
        .update()
        .await?;
    if render.source_fingerprint != render.source_blob || render.source_fingerprint == fingerprint {
        return Ok(());
    }
    let moved = db::query!(
        "UPDATE renders SET source_fingerprint = {fingerprint}, updated_at = now() WHERE id = {id} \
           AND NOT EXISTS (SELECT 1 FROM renders o WHERE o.project_id IS NOT DISTINCT FROM renders.project_id \
             AND o.source_fingerprint = {fingerprint} AND o.renderer = renders.renderer)"
    )
    .update()
    .await;
    match moved {
        Ok(n) if n > 0 => render.source_fingerprint = fingerprint.to_string(),
        Ok(_) => {}
        // Another render took the fingerprint meanwhile: this one stays under the file's hash.
        Err(e) if db::is_unique_violation(&e) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Which render a final write may change. A write whose guard no longer holds changes nothing: a check that finished
/// after the sweep failed the render (its project deleted), or an error report racing a new claim, never overwrites it.
#[derive(Clone, Copy, Debug)]
pub enum Guard<'a> {
    /// Whatever its state: pages the server drew itself (the demo's).
    Any,
    /// Only while its report is being checked (`verifying`).
    Verifying,
    /// Only while this claim still holds it (`rendering`, under this claim token's hash).
    Claim(&'a str),
}

/// The render's final state, written only while `guard` holds: with its warnings (`None` for a failure), and its
/// attempts raised to `min_attempts` (a failure no other attempt would get past). Returns it, or `None` when the render
/// moved on.
async fn finalize(
    render: &Render,
    guard: Guard<'_>,
    state: &str,
    pages: Option<serde_json::Value>,
    error: Option<String>,
    warning: Option<String>,
    min_attempts: i32,
) -> laravel::Result<Option<Render>> {
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let id = render.id;
    let (any, verifying, claim) = match guard {
        Guard::Any => (true, false, None),
        Guard::Verifying => (false, true, None),
        Guard::Claim(hash) => (false, false, Some(hash.to_string())),
    };
    db::query!(
        "UPDATE renders SET state = {state}, pages = COALESCE({pages}, pages), error = {error}, completed_at = {now}, \
           render_ms = {render_ms}, warning = {warning}, attempts = GREATEST(attempts, {min_attempts}), report = NULL, \
           finishing_until = NULL, updated_at = {now} \
         WHERE id = {id} AND ({any} OR ({verifying} AND state = 'verifying') \
           OR (state = 'rendering' AND claim_token_hash = {claim})) \
         RETURNING *"
    )
    .select_one_as()
    .await
}

/// Record a render's pages: their texts go to `texts`, and the pages keep the hashes. With the PDF's fingerprint, when
/// the renderer reports it ([`record_document_fingerprint`]). For pages the server drew itself (the demo's): a renderer's
/// report goes through [`accept`] and [`finish`], which check its page images first.
///
/// # Errors
/// On a database error.
pub async fn complete(
    render: Render,
    pages: &[RenderPage],
    document_fingerprint: Option<&str>,
    warnings: &[String],
) -> laravel::Result<Render> {
    let stored = store_texts(pages).await?;
    record(render, Guard::Any, stored, document_fingerprint, warning_of(warnings))
        .await?
        .ok_or_else(|| laravel::Error::msg("the render wasn't saved"))
}

/// Store the pages' texts and layouts in `texts` (a statement per 10,000), and return the pages with their hashes in
/// place of them.
async fn store_texts(pages: &[RenderPage]) -> laravel::Result<Vec<RenderPage>> {
    let bodies: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
    let shas = crate::storage::texts::store(&bodies).await?;
    let layouts: Vec<&str> = pages.iter().map(|p| p.layout.as_str()).filter(|l| !l.is_empty()).collect();
    let mut layout_shas = crate::storage::texts::store(&layouts).await?.into_iter();
    Ok(pages
        .iter()
        .zip(shas)
        .map(|(p, text_sha)| {
            let layout_sha = if p.layout.is_empty() { String::new() } else { layout_shas.next().unwrap_or_default() };
            RenderPage { text_sha, text: String::new(), layout_sha, layout: String::new(), ..p.clone() }
        })
        .collect())
}

/// The render is done, while `guard` holds: its pages (their texts already stored), its warnings, and each page image's
/// size.
async fn record(
    mut render: Render,
    guard: Guard<'_>,
    stored: Vec<RenderPage>,
    document_fingerprint: Option<&str>,
    warning: Option<String>,
) -> laravel::Result<Option<Render>> {
    if let Some(fingerprint) = document_fingerprint {
        record_document_fingerprint(&mut render, fingerprint).await?;
    }
    record_image_sizes(&stored).await?;
    let pages = serde_json::to_value(stored).unwrap_or_default();
    finalize(&render, guard, "done", Some(pages), None, warning, 0).await
}

/// Each page image's size, as the renderer measured it, where its blob doesn't have one yet: get_snapshot and the build
/// page show each side's size, and a page image never goes through image_info otherwise. A statement per 5,000 images,
/// never one per page.
async fn record_image_sizes(pages: &[RenderPage]) -> laravel::Result<()> {
    let mut sizes: std::collections::BTreeMap<String, (i32, i32)> = std::collections::BTreeMap::new();
    for p in pages.iter().filter(|p| !p.image.is_empty()) {
        if let (Ok(w), Ok(h)) = (i32::try_from(p.width), i32::try_from(p.height)) {
            sizes.entry(p.image.clone()).or_insert((w, h));
        }
    }
    let rows: Vec<(String, i32, i32)> = sizes.into_iter().map(|(sha, (w, h))| (sha, w, h)).collect();
    for chunk in rows.chunks(5_000) {
        db::query!(
            "UPDATE blobs b SET width = COALESCE(b.width, v.width), height = COALESCE(b.height, v.height) \
             FROM (VALUES {...chunk(0, 1, 2)}) AS v (sha256, width, height) \
             WHERE b.sha256 = v.sha256 AND (b.width IS NULL OR b.height IS NULL)"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// What a renderer reported for a render, kept in `renders.report` while its page images are checked.
#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    /// The pages, their texts already in `texts` (`text_sha`).
    pub pages: Vec<RenderPage>,
    pub document_fingerprint: Option<String>,
    /// What the renderer drew differently from the PDF as written, as `renders.warning` keeps them (sc-10019).
    #[serde(default)]
    pub warning: Option<String>,
    /// An encrypted PDF's structure (`visualci_core::pdf::Structure`), kept in `renders.structure` (sc-10569).
    #[serde(default)]
    pub structure: Option<serde_json::Value>,
}

/// Accept a renderer's report (its pages already checked by [`validate_pages`]): the texts go to `texts` and the pages
/// and warnings to `renders.report`, the render moves to `verifying` (`reported_at`), and `jobs::finish_render` checks the page
/// images and finishes it ([`finish`]). A few statements whatever the page count, and nothing from the blob store, so the
/// renderer's request answers at once (5 Dec 2026: checking a 144-page render's images in the request ran past the web
/// server's 30 s limit). `None` when the render is no longer this claim's (claimed again meanwhile).
///
/// # Errors
/// On a database or queue error.
pub async fn accept(
    render: &Render,
    pages: &[RenderPage],
    document_fingerprint: Option<&str>,
    warnings: &[String],
    structure: Option<&visualci_core::pdf::Structure>,
) -> laravel::Result<Option<Render>> {
    let stored = store_texts(pages).await?;
    let report = Report {
        pages: stored,
        document_fingerprint: document_fingerprint.map(str::to_string),
        warning: warning_of(warnings),
        structure: structure.and_then(|s| serde_json::to_value(s).ok()),
    };
    let report =
        serde_json::to_value(report).map_err(|e| laravel::Error::msg(format!("the report couldn't be stored: {e}")))?;
    let (id, hash) = (render.id, render.claim_token_hash.clone());
    let accepted: Option<Render> = db::query!(
        "UPDATE renders SET state = 'verifying', report = {report}, reported_at = now(), verify_checked_at = NULL, \
           finishing_until = NULL, updated_at = now() \
         WHERE id = {id} AND state = 'rendering' AND claim_token_hash IS NOT DISTINCT FROM {hash} \
         RETURNING *"
    )
    .select_one_as()
    .await?;
    if accepted.is_some() {
        crate::jobs::finish_render::FinishRender { render_id: id }.dispatch().await?;
    }
    Ok(accepted)
}

/// Finish a render whose report was accepted ([`accept`]): check its page images are PNGs it uploaded
/// ([`check_images`]), then record its pages, or fail it saying what's wrong, and process again the builds waiting on
/// it. The run holds the render first (`finishing_until`, [`FINISH_LEASE_SECONDS`]): a second run (the sweep's, a
/// retry) while one is working does nothing, and a run that fails lets go so the retry can start at once. For a render
/// already `done` or `failed` it only wakes the builds waiting on it (a run that wrote the outcome may have failed
/// before it woke them). Returns the render it finished.
///
/// # Errors
/// On a database, storage or queue error (the job tries again).
pub async fn finish(render_id: i64, store: &crate::storage::BlobStore) -> laravel::Result<Option<Render>> {
    let lease = FINISH_LEASE_SECONDS;
    let held: Option<Render> = db::query!(
        "UPDATE renders SET finishing_until = now() + make_interval(secs => {lease}) \
         WHERE id = {render_id} AND state = 'verifying' AND (finishing_until IS NULL OR finishing_until < now()) \
         RETURNING *"
    )
    .select_one_as()
    .await?;
    let Some(render) = held else {
        // Finished already: a run that wrote the outcome may have stopped before waking the builds waiting on it, so
        // this one wakes them (processing a build that isn't waiting does nothing).
        if let Some(render) = Render::find(render_id).await?
            && matches!(render.state.as_str(), "done" | "failed")
        {
            wake_waiting(&render).await?;
        }
        return Ok(None);
    };
    let outcome = finish_held(render, store).await;
    if outcome.is_err() {
        // Best effort: the lease runs out by itself.
        let released =
            db::query!("UPDATE renders SET finishing_until = NULL WHERE id = {render_id} AND state = 'verifying'")
                .update()
                .await;
        if let Err(e) = released {
            tracing::warn!(render = render_id, error = %e, "letting go of a render's check failed");
        }
    }
    outcome
}

async fn finish_held(render: Render, store: &crate::storage::BlobStore) -> laravel::Result<Option<Render>> {
    let report: Option<Report> = render.report.clone().and_then(|r| serde_json::from_value(r).ok());
    let (finished, proofs) = match report {
        None => (fail(&render, Guard::Verifying, "the renderer's report couldn't be read").await?, Vec::new()),
        Some(report) => {
            let proofs = proof_images(&render, &report.pages);
            match check_images(store, &render, &report.pages).await? {
                Some(problem) => (fail(&render, Guard::Verifying, &problem).await?, proofs),
                None => {
                    let fingerprint = report.document_fingerprint.clone();
                    if let Some(structure) = &report.structure {
                        let id = render.id;
                        db::query!("UPDATE renders SET structure = {structure} WHERE id = {id}").update().await?;
                    }
                    let recorded =
                        record(render.clone(), Guard::Verifying, report.pages, fingerprint.as_deref(), report.warning);
                    (recorded.await?, proofs)
                }
            }
        }
    };
    let Some(finished) = finished else { return Ok(None) };
    // The proofs go only once the render's outcome is written: a run that stopped part-way leaves them for the next.
    delete_proofs(store, render.id, &proofs).await;
    wake_waiting(&finished).await?;
    Ok(Some(finished))
}

/// Fail a render still `verifying` whose check couldn't finish (the blob store kept failing), and process again the
/// builds waiting on it.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_unverified(render_id: i64, why: &str) -> laravel::Result<()> {
    if let Some(failed) = fail_unverified_quietly(render_id, why).await? {
        wake_waiting(&failed).await?;
    }
    Ok(())
}

async fn fail_unverified_quietly(render_id: i64, why: &str) -> laravel::Result<Option<Render>> {
    let Some(render) = Render::find(render_id).await? else { return Ok(None) };
    fail(&render, Guard::Verifying, &format!("the page images couldn't be checked: {why}")).await
}

/// Fail a render still `verifying` [`VERIFY_GIVE_UP_SECONDS`] after its report, unless a run holds it now: the hold is
/// part of the write's condition, so a run that took it meanwhile finishes it instead.
async fn give_up_unverified(render_id: i64) -> laravel::Result<Option<Render>> {
    let give_up = VERIFY_GIVE_UP_SECONDS;
    let error = "the page images couldn't be checked: the check didn't finish within an hour";
    db::query!(
        "UPDATE renders SET state = 'failed', error = {error}, completed_at = now(), updated_at = now(), \
           render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, report = NULL, finishing_until = NULL \
         WHERE id = {render_id} AND state = 'verifying' \
           AND COALESCE(reported_at, updated_at) < now() - make_interval(secs => {give_up}) \
           AND (finishing_until IS NULL OR finishing_until < now()) \
         RETURNING *"
    )
    .select_one_as()
    .await
}

/// The report's page images this render uploaded to proof keys (already stored, perhaps by another tenant).
fn proof_images(render: &Render, pages: &[RenderPage]) -> Vec<String> {
    let kinds = render.uploads.as_object();
    let mut proofs: Vec<String> = pages
        .iter()
        .filter(|p| kinds.and_then(|k| k.get(&p.image)).and_then(|k| k.as_str()) == Some("proof"))
        .map(|p| p.image.clone())
        .collect();
    proofs.sort();
    proofs.dedup();
    proofs
}

/// Delete a render's proof objects, [`CHECK_CONCURRENCY`] at a time. Best effort: one left behind is only a small object.
async fn delete_proofs(store: &crate::storage::BlobStore, render_id: i64, proofs: &[String]) {
    use futures_util::stream::{self, StreamExt};
    let results: Vec<_> = stream::iter(proofs.iter().cloned())
        .map(|sha| async move { (store.delete_object(&proof_key(render_id, &sha)).await, sha) })
        .buffer_unordered(CHECK_CONCURRENCY)
        .collect()
        .await;
    for (result, sha) in results {
        if let Err(e) = result {
            tracing::warn!(render = render_id, image = %sha, error = %e, "deleting a render's proof failed");
        }
    }
}

/// Check that every page image is a PNG this render uploaded: a blob it uploaded (confirmed against its hash), or a
/// proof of one already stored (its bytes hash to it). Reads only: the proofs stay until the render's outcome is written
/// ([`finish`]), so a run that stops part-way and is tried again finds them. [`CHECK_CONCURRENCY`] objects at a time and
/// a few statements whatever the page count. Returns what's wrong, if anything.
///
/// # Errors
/// On a database or storage error.
pub async fn check_images(
    store: &crate::storage::BlobStore,
    render: &Render,
    pages: &[RenderPage],
) -> laravel::Result<Option<String>> {
    use futures_util::stream::{self, StreamExt};
    let proofs = proof_images(render, pages);
    let mut blobs: Vec<String> =
        pages.iter().map(|p| p.image.clone()).filter(|sha| proofs.binary_search(sha).is_err()).collect();
    blobs.sort();
    blobs.dedup();
    let missing = crate::domain::blobs::confirm_uploads(store, &blobs).await?;
    if !missing.is_empty() {
        return Ok(Some(format!("page images not uploaded: {}", missing.join(", "))));
    }
    let id = render.id;
    let proven: Vec<_> = stream::iter(proofs.clone())
        .map(|sha| async move {
            let proven = store.verify_object(&proof_key(id, &sha), &sha).await;
            (sha, proven)
        })
        .buffer_unordered(CHECK_CONCURRENCY)
        .collect()
        .await;
    let mut unproven = Vec::new();
    for (sha, proven) in proven {
        if proven?.is_none() {
            unproven.push(sha);
        }
    }
    if let Some(sha) = unproven.iter().min() {
        return Ok(Some(format!("page image {sha} wasn't uploaded for this render")));
    }
    let all: Vec<String> = blobs.iter().chain(&proofs).cloned().collect();
    for chunk in all.chunks(1000) {
        let wrong = crate::models::Blob::query()
            .filter(
                crate::models::Blob::sha256.is_in(chunk.to_vec()) & crate::models::Blob::content_type.ne("image/png"),
            )
            .first()
            .await?;
        if let Some(b) = wrong {
            return Ok(Some(format!("page image {} isn't a PNG", b.sha256)));
        }
    }
    Ok(None)
}

/// The most warnings a render keeps, and the most characters each may have.
const MAX_WARNINGS: usize = 20;
const MAX_WARNING_CHARS: usize = 500;

/// Warnings as `renders.warning` keeps them: one a line, each trimmed to one line and a length, `None` for none.
fn warning_of(warnings: &[String]) -> Option<String> {
    let lines: Vec<String> = warnings
        .iter()
        .map(|w| w.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_WARNING_CHARS).collect::<String>())
        .filter(|w| !w.is_empty())
        .take(MAX_WARNINGS)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The warnings of the renders among `render_ids` that have one, by render id: shown with the snapshots they drew.
///
/// # Errors
/// On a database error.
pub async fn warnings(render_ids: &[i64]) -> laravel::Result<std::collections::HashMap<i64, String>> {
    let mut out = std::collections::HashMap::new();
    for chunk in render_ids.chunks(10_000) {
        let rows = db::query!("SELECT id, warning FROM renders WHERE id IN ({...chunk}) AND warning IS NOT NULL")
            .select()
            .await?;
        for row in rows {
            if let (Ok(id), Ok(warning)) = (row.try_get::<i64>("id"), row.try_get::<String>("warning")) {
                out.insert(id, warning);
            }
        }
    }
    Ok(out)
}

/// Record a failure, while `guard` holds. The render is drawn again by the next build that needs it, up to
/// [`MAX_ATTEMPTS`]. `None` when the render moved on (and nothing changed).
///
/// # Errors
/// On a database error.
pub async fn fail(render: &Render, guard: Guard<'_>, error: &str) -> laravel::Result<Option<Render>> {
    let error = Some(error.chars().take(4000).collect::<String>());
    finalize(render, guard, "failed", None, error, None, 0).await
}

/// Record a failure no other attempt would get past (the renderer found the PDF itself can't be read or drawn): its
/// attempts are used up, so later builds needing the PDF fail at once instead of drawing it again. A new renderer
/// version draws it afresh (its own render).
///
/// # Errors
/// On a database error.
pub async fn fail_permanently(render: &Render, guard: Guard<'_>, error: &str) -> laravel::Result<Option<Render>> {
    let error = Some(error.chars().take(4000).collect::<String>());
    finalize(render, guard, "failed", None, error, None, MAX_ATTEMPTS).await
}

/// The error a render gets when its claims ran out: every attempt was claimed and none finished.
pub const CLAIMS_RAN_OUT: &str = "the renderer stopped before finishing this PDF, on every attempt";

/// How many renders one statement of the sweep (or a claim) changes at most.
const BATCH: i64 = 500;

/// Renders whose last claim expired with no attempts left: they'd stay `rendering` forever. They fail, and the builds
/// waiting on them are processed again (their snapshots fail with the render). Run before each claim and by [`sweep`],
/// [`BATCH`] at a time. Returns them.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_exhausted_claims() -> laravel::Result<Vec<Render>> {
    let (timeout, attempts, batch) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS, BATCH);
    let failed: Vec<Render> = db::query!(
        "UPDATE renders SET state = 'failed', error = {CLAIMS_RAN_OUT}, completed_at = now(), updated_at = now(), \
           render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL \
         WHERE id IN (SELECT id FROM renders \
           WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
             AND attempts >= {attempts} \
           ORDER BY id LIMIT {batch} FOR UPDATE SKIP LOCKED) \
         RETURNING *"
    )
    .select_as()
    .await?;
    wake_all(&failed).await?;
    Ok(failed)
}

/// The error a render of a deleted project gets: nothing will look at its pages. Not counted as a renderer failure in
/// the metrics.
pub const PROJECT_DELETED: &str = "its project was deleted";

/// Fail a deleted project's renders still queued, being drawn or checked ([`PROJECT_DELETED`]), [`BATCH`] at a time,
/// and process again the builds waiting on them, each once. Run by [`sweep`]; [`claim`] skips them. Returns how many.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_deleted_projects() -> laravel::Result<usize> {
    let batch = BATCH;
    let mut total = 0;
    loop {
        let deleted: Vec<Render> = db::query!(
            "UPDATE renders SET state = 'failed', error = {PROJECT_DELETED}, completed_at = now(), updated_at = now(), \
               render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL, \
               report = NULL, finishing_until = NULL \
             WHERE id IN (SELECT r.id FROM renders r JOIN projects p ON p.id = r.project_id \
               WHERE p.deleted_at IS NOT NULL AND r.state IN ('queued', 'rendering', 'verifying') \
               ORDER BY r.id LIMIT {batch} FOR UPDATE OF r SKIP LOCKED) \
             RETURNING *"
        )
        .select_as()
        .await?;
        wake_all(&deleted).await?;
        total += deleted.len();
        if deleted.len() < usize::try_from(batch).unwrap_or(usize::MAX) {
            return Ok(total);
        }
    }
}

/// What [`sweep`] did.
#[derive(Debug, Default)]
pub struct Swept {
    /// Renders whose claim expired (the renderer went away), queued again for the next renderer.
    pub requeued: usize,
    /// Renders whose claim expired with no attempts left, failed ([`CLAIMS_RAN_OUT`]).
    pub out_of_attempts: usize,
    /// Renders of a deleted project still waiting or being drawn, failed ([`PROJECT_DELETED`]).
    pub project_deleted: usize,
    /// Renders `verifying` with no check working on them ([`VERIFY_RECHECK_SECONDS`]), checked again.
    pub rechecked: usize,
    /// Renders still `verifying` [`VERIFY_GIVE_UP_SECONDS`] after their report, failed.
    pub unverified: usize,
}

/// Recover renders a renderer or a job left behind, every minute from the scheduler's builds sweep, whether or not any
/// renderer is claiming (5 Dec 2026: render 798's renderer was restarted while reporting, and the render stayed
/// `rendering`):
/// - a deleted project's renders still queued, being drawn or checked fail ([`fail_deleted_projects`]);
/// - a claim older than [`CLAIM_TIMEOUT_SECONDS`] is dropped: the render is queued again while it has attempts left
///   (its old claim's token no longer works), else it fails ([`fail_exhausted_claims`]);
/// - a render `verifying` that no check is working on has its check queued again, at most once per
///   [`VERIFY_RECHECK_SECONDS`] (`verify_checked_at`): a lost job, or one an old worker refused during a deploy;
/// - a render still `verifying` [`VERIFY_GIVE_UP_SECONDS`] after its report (`reported_at`) fails.
///
/// The builds waiting on a render that failed are processed again, each once.
///
/// # Errors
/// On a database or queue error.
pub async fn sweep() -> laravel::Result<Swept> {
    let project_deleted = fail_deleted_projects().await?;
    let mut out_of_attempts = 0;
    loop {
        let n = fail_exhausted_claims().await?.len();
        out_of_attempts += n;
        if n < usize::try_from(BATCH).unwrap_or(usize::MAX) {
            break;
        }
    }
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let requeued = db::query!(
        "UPDATE renders SET state = 'queued', claim_token_hash = NULL, updated_at = now() \
         WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
           AND attempts < {attempts}"
    )
    .update()
    .await?;
    let (give_up, batch) = (VERIFY_GIVE_UP_SECONDS, BATCH);
    let stale: Vec<i64> = db::query!(
        "SELECT id FROM renders WHERE state = 'verifying' \
           AND COALESCE(reported_at, updated_at) < now() - make_interval(secs => {give_up}) \
           AND (finishing_until IS NULL OR finishing_until < now()) \
         ORDER BY id LIMIT {batch}"
    )
    .select_as()
    .await?;
    let mut unverified = Vec::new();
    for id in &stale {
        if let Some(failed) = give_up_unverified(*id).await? {
            unverified.push(failed);
        }
    }
    wake_all(&unverified).await?;
    let recheck = VERIFY_RECHECK_SECONDS;
    let lost: Vec<i64> = db::query!(
        "UPDATE renders SET verify_checked_at = now() \
         WHERE id IN (SELECT id FROM renders WHERE state = 'verifying' \
           AND (finishing_until IS NULL OR finishing_until < now()) \
           AND COALESCE(verify_checked_at, reported_at, updated_at) < now() - make_interval(secs => {recheck}) \
           ORDER BY id LIMIT {batch} FOR UPDATE SKIP LOCKED) \
         RETURNING id"
    )
    .select_as()
    .await?;
    for id in &lost {
        crate::jobs::finish_render::FinishRender { render_id: *id }.dispatch().await?;
    }
    Ok(Swept {
        requeued: usize::try_from(requeued).unwrap_or(usize::MAX),
        out_of_attempts,
        project_deleted,
        rechecked: lost.len(),
        unverified: unverified.len(),
    })
}

/// Process again every build waiting on this render: the processing builds with a snapshot drawn by it, and, for a
/// render drawing a base's PDF again with a head's renderer settings (`redraw_base` in processing), the project's
/// processing builds with a document of the same name and platform as a snapshot of that file. Not every processing
/// build in the project: on 4 Dec 2026 that queued `ProcessBuild` for each of them about three times a second.
/// Processing a build that's still waiting does nothing.
///
/// # Errors
/// On a database or queue error.
pub async fn wake_waiting(render: &Render) -> laravel::Result<()> {
    wake_all(std::slice::from_ref(render)).await
}

/// [`wake_waiting`] for many renders: each build waiting on any of them is processed again once.
///
/// # Errors
/// On a database or queue error.
pub async fn wake_all(renders: &[Render]) -> laravel::Result<()> {
    let mut builds = std::collections::BTreeSet::new();
    for render in renders {
        let (render_id, project_id, blob) = (render.id, render.project_id, render.source_blob.as_str());
        let fingerprint = render.source_fingerprint.as_str();
        // A base redraw's build waits on the snapshots of that name: those holding its file, and those whose PDF was
        // never uploaded (drawn from a stored copy, [`stored_copy`]), found through their render of the same content.
        let rows = db::query!(
            "SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
             WHERE b.state = 'processing' AND s.render_id = {render_id} \
             UNION \
             SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
             WHERE b.state = 'processing' AND b.project_id = {project_id} AND s.kind = 'document' \
               AND (s.name, s.platform) IN ( \
                 SELECT o.name, o.platform FROM snapshots o WHERE o.source_blob = {blob} AND o.kind = 'document' \
                 UNION SELECT o.name, o.platform FROM snapshots o JOIN renders r ON r.id = o.render_id \
                 WHERE r.project_id = {project_id} AND r.source_fingerprint = {fingerprint} AND o.kind = 'document')"
        )
        .select()
        .await?;
        builds.extend(rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()));
    }
    for build_id in builds {
        crate::jobs::process_build::ProcessBuild { build_id }.dispatch().await?;
    }
    Ok(())
}

/// Hand the oldest waiting render for `renderer_version` to a renderer, with the token its claim gets (the renderer
/// needs it to upload the render's pages and complete it), or `None` when there's nothing to do. Projects take turns:
/// the next render is the oldest from the project with the fewest being drawn now, so one account's flood of PDFs can't
/// hold the renderers from everyone else. A claim older than [`CLAIM_TIMEOUT_SECONDS`] is handed out again, until
/// [`MAX_ATTEMPTS`]; past that the render fails ([`fail_exhausted_claims`]). A deleted project's render is never handed
/// out (the sweep fails it, [`fail_deleted_projects`]). The version must match the render's exactly (the last part of
/// `engine/dpi/version`), and a render keyed `+text` goes only to a renderer that reads layouts (`text_layout`).
///
/// # Errors
/// On a database error.
pub async fn claim(renderer_version: &str, text_layout: bool) -> laravel::Result<Option<(Render, String)>> {
    fail_exhausted_claims().await?;
    let token = laravel::str::random(40);
    let hash = visualci_core::sha256_hex(token.as_bytes());
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let render: Option<Render> = db::query!(
        "UPDATE renders SET state = 'rendering', claimed_at = now(), attempts = attempts + 1, updated_at = now(), \
           claim_token_hash = {hash}, \
           wait_ms = COALESCE(wait_ms, (EXTRACT(EPOCH FROM (now() - created_at)) * 1000)::BIGINT) \
         WHERE id = (SELECT r.id FROM renders r \
           WHERE substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
             AND (r.state = 'queued' OR (r.state = 'rendering' AND r.claimed_at < now() - make_interval(secs => {timeout}))) \
             AND r.attempts < {attempts} \
             AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') \
             AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = r.project_id AND p.deleted_at IS NOT NULL) \
           ORDER BY (SELECT COUNT(*) FROM renders o WHERE o.project_id IS NOT DISTINCT FROM r.project_id \
                      AND o.state = 'rendering'), r.id \
           LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING *"
    )
    .select_one_as()
    .await?;
    Ok(render.map(|r| (r, token)))
}

/// The most pages a render may report.
pub const MAX_PAGES: usize = 2000;
/// The most text one page may carry, in bytes.
pub const MAX_PAGE_TEXT_BYTES: usize = 256 * 1024;
/// The most entries one uploads request, and one render, may name.
pub const MAX_UPLOADS: usize = 5000;

fn is_hex_sha256(s: &str) -> bool {
    crate::storage::blobs::valid_sha256(s)
}

/// Check a completed render's pages before anything is stored: a renderer runs untrusted PDFs, so a hostile one may
/// have taken it over. At most [`MAX_PAGES`] pages, each within the decoder's size limits, with hex fingerprints and at
/// most [`MAX_PAGE_TEXT_BYTES`] of text, and every image one of the PNGs this render uploaded itself (its `uploads`),
/// never another tenant's file named by its hash.
///
/// # Errors
/// A message saying what's wrong.
pub fn validate_pages(render: &Render, pages: &[RenderPage]) -> Result<(), String> {
    if pages.len() > MAX_PAGES {
        return Err(format!("{} pages: a render has at most {MAX_PAGES}", pages.len()));
    }
    let uploads = render.uploads.as_object();
    for (i, p) in pages.iter().enumerate() {
        let n = i + 1;
        if p.width == 0 || p.height == 0 || !visualci_core::image_hash::size_allowed(p.width, p.height) {
            return Err(format!("page {n}: {}x{} isn't a page size", p.width, p.height));
        }
        if !is_hex_sha256(&p.fingerprint) || !is_hex_sha256(&p.image_fingerprint) {
            return Err(format!("page {n}: fingerprints are 64 lowercase hex characters"));
        }
        if p.text.len() > MAX_PAGE_TEXT_BYTES {
            return Err(format!("page {n}: more than {MAX_PAGE_TEXT_BYTES} bytes of text"));
        }
        if p.layout.len() > visualci_core::pdf_text::MAX_LAYOUT_BYTES {
            return Err(format!("page {n}: a layout of more than {} bytes", visualci_core::pdf_text::MAX_LAYOUT_BYTES));
        }
        if !p.layout.is_empty() && serde_json::from_str::<visualci_core::pdf_text::Layout>(&p.layout).is_err() {
            return Err(format!("page {n}: its layout isn't one"));
        }
        if !uploads.is_some_and(|u| u.contains_key(&p.image)) {
            return Err(format!("page {n}: image {:?} wasn't uploaded for this render", p.image));
        }
    }
    Ok(())
}

/// Record the PNGs a render's uploads named (`"blob"` or `"proof"`, see the migration), refusing past [`MAX_UPLOADS`].
///
/// # Errors
/// `Ok(Err(message))` past the limit; `Err` on a database error.
pub async fn record_uploads(
    render_id: i64,
    entries: &serde_json::Map<String, serde_json::Value>,
) -> laravel::Result<Result<(), String>> {
    let added = serde_json::Value::Object(entries.clone());
    let max = i64::try_from(MAX_UPLOADS).unwrap_or(i64::MAX);
    let updated = db::query!(
        "UPDATE renders SET uploads = uploads || {added}, updated_at = now() \
         WHERE id = {render_id} \
           AND (SELECT COUNT(*) FROM jsonb_object_keys(uploads || {added})) <= {max}"
    )
    .update()
    .await?;
    Ok(if updated == 1 { Ok(()) } else { Err(format!("a render uploads at most {MAX_UPLOADS} images")) })
}

/// The proof key a render uploads an already stored PNG to: its bytes show the renderer drew it.
#[must_use]
pub fn proof_key(render_id: i64, sha256: &str) -> String {
    format!("proofs/{render_id}/{sha256}")
}

/// Whether `token` is the claim whose report this render already took (it's `verifying`, `done` or `failed` under that
/// claim): a renderer that sends its report again, its first answer lost (a 503 after the report went through), is
/// told the render's state, and nothing changes.
#[must_use]
pub fn reported_with(render: &Render, token: &str) -> bool {
    matches!(render.state.as_str(), "verifying" | "done" | "failed")
        && render.claim_token_hash.as_deref().is_some_and(|h| h == visualci_core::sha256_hex(token.as_bytes()))
}

/// Whether `token` is this render's current claim's.
#[must_use]
pub fn claimed_with(render: &Render, token: &str) -> bool {
    render.state == "rendering"
        && render.claim_token_hash.as_deref().is_some_and(|h| h == visualci_core::sha256_hex(token.as_bytes()))
}

/// The engine and DPI from the renderer key (`pdfbox/140dpi/<version>`).
#[must_use]
pub fn engine_and_dpi(render: &Render) -> (String, u32) {
    let mut parts = render.renderer.split('/');
    let engine = parts.next().unwrap_or("pdfbox").to_string();
    let dpi = parts
        .next()
        .and_then(|d| d.trim_end_matches(super::projects::TEXT_LAYOUT).trim_end_matches("dpi").parse().ok())
        .unwrap_or(140);
    (engine, dpi)
}
