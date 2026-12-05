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
/// A render `verifying` this long (its report accepted, its page images being checked by `jobs::finish_render`) has
/// lost its job: the sweep queues the check again.
pub const VERIFY_TIMEOUT_SECONDS: i64 = 600;
/// A render still `verifying` this long after its report fails ([`UNVERIFIED`]).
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
    db::query!(
        "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, made_by_build_id) \
         VALUES ({project_id}, {fingerprint}, {renderer}, {source_blob}, {made_by}) \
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
    if render.state == "failed" && render.attempts < MAX_ATTEMPTS {
        let source_blob = source_blob.to_string();
        update!(render { state: "queued", source_blob }).await?;
        // The build that queues it again pays for its pages: the one whose attempt failed was charged without them.
        let id = render.id;
        db::query!("UPDATE renders SET made_by_build_id = {made_by} WHERE id = {id}").update().await?;
    }
    Ok(render)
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
) -> laravel::Result<Render> {
    let stored = store_texts(pages).await?;
    record(render, stored, document_fingerprint).await
}

/// Store the pages' texts in `texts` (a statement per 10,000), and return the pages with their texts' hashes in place
/// of the texts.
async fn store_texts(pages: &[RenderPage]) -> laravel::Result<Vec<RenderPage>> {
    let bodies: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
    let shas = crate::storage::texts::store(&bodies).await?;
    Ok(pages.iter().zip(shas).map(|(p, text_sha)| RenderPage { text_sha, text: String::new(), ..p.clone() }).collect())
}

/// The render is done: its pages (their texts already stored), and each page image's size.
async fn record(
    mut render: Render,
    stored: Vec<RenderPage>,
    document_fingerprint: Option<&str>,
) -> laravel::Result<Render> {
    if let Some(fingerprint) = document_fingerprint {
        record_document_fingerprint(&mut render, fingerprint).await?;
    }
    record_image_sizes(&stored).await?;
    let pages = serde_json::to_value(stored).unwrap_or_default();
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let report: Option<serde_json::Value> = None;
    update!(render { state: "done", pages, error: None, completed_at: Some(now), render_ms, report }).await?;
    Ok(render)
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
}

/// Accept a renderer's report (its pages already checked by [`validate_pages`]): the texts go to `texts` and the pages
/// to `renders.report`, the render moves to `verifying`, and `jobs::finish_render` checks the page images and finishes
/// it ([`finish`]). A few statements whatever the page count, and nothing from the blob store, so the renderer's request
/// answers at once (5 Dec 2026: checking a 144-page render's images in the request ran past the web server's 30 s
/// limit). `None` when the render is no longer this claim's (claimed again meanwhile).
///
/// # Errors
/// On a database or queue error.
pub async fn accept(
    render: &Render,
    pages: &[RenderPage],
    document_fingerprint: Option<&str>,
) -> laravel::Result<Option<Render>> {
    let stored = store_texts(pages).await?;
    let report =
        serde_json::to_value(Report { pages: stored, document_fingerprint: document_fingerprint.map(str::to_string) })
            .map_err(|e| laravel::Error::msg(format!("the report couldn't be stored: {e}")))?;
    let (id, hash) = (render.id, render.claim_token_hash.clone());
    let accepted: Option<Render> = db::query!(
        "UPDATE renders SET state = 'verifying', report = {report}, updated_at = now() \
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
/// it. Nothing for a render that isn't `verifying` (already finished). Returns the render it finished.
///
/// # Errors
/// On a database, storage or queue error (the job tries again).
pub async fn finish(render_id: i64, store: &crate::storage::BlobStore) -> laravel::Result<Option<Render>> {
    let Some(render) = Render::find(render_id).await? else { return Ok(None) };
    if render.state != "verifying" {
        return Ok(None);
    }
    let report: Option<Report> = render.report.clone().and_then(|r| serde_json::from_value(r).ok());
    let finished = match report {
        None => fail(render, "the renderer's report couldn't be read").await?,
        Some(report) => match check_images(store, &render, &report.pages).await? {
            Some(problem) => fail(render, &problem).await?,
            None => record(render, report.pages, report.document_fingerprint.as_deref()).await?,
        },
    };
    wake_waiting(&finished).await?;
    Ok(Some(finished))
}

/// Fail a render still `verifying` whose check couldn't finish (the blob store kept failing), and process again the
/// builds waiting on it.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_unverified(render_id: i64, why: &str) -> laravel::Result<()> {
    if let Some(render) = Render::find(render_id).await?
        && render.state == "verifying"
    {
        let failed = fail(render, &format!("the page images couldn't be checked: {why}")).await?;
        wake_waiting(&failed).await?;
    }
    Ok(())
}

/// Check that every page image is a PNG this render uploaded: a blob it uploaded (confirmed against its hash), or a
/// proof of one already stored (its bytes hash to it; the proof object is deleted). [`CHECK_CONCURRENCY`] objects at a
/// time and a few statements whatever the page count. Returns what's wrong, if anything.
///
/// # Errors
/// On a database or storage error.
pub async fn check_images(
    store: &crate::storage::BlobStore,
    render: &Render,
    pages: &[RenderPage],
) -> laravel::Result<Option<String>> {
    use futures_util::stream::{self, StreamExt};
    let kinds = render.uploads.as_object().cloned().unwrap_or_default();
    let mut blobs = Vec::new();
    let mut proofs = Vec::new();
    for p in pages {
        match kinds.get(&p.image).and_then(|k| k.as_str()) {
            Some("proof") => proofs.push(p.image.clone()),
            _ => blobs.push(p.image.clone()),
        }
    }
    blobs.sort();
    blobs.dedup();
    proofs.sort();
    proofs.dedup();
    let missing = crate::domain::blobs::confirm_uploads(store, &blobs).await?;
    if !missing.is_empty() {
        return Ok(Some(format!("page images not uploaded: {}", missing.join(", "))));
    }
    let id = render.id;
    let proven: Vec<_> = stream::iter(proofs.clone())
        .map(|sha| async move {
            let key = proof_key(id, &sha);
            let proven = store.verify_object(&key, &sha).await;
            let deleted = store.delete_object(&key).await;
            (sha, proven, deleted)
        })
        .buffer_unordered(CHECK_CONCURRENCY)
        .collect()
        .await;
    let mut unproven = Vec::new();
    for (sha, proven, deleted) in proven {
        deleted?;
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

/// Record a failure. The render is drawn again by the next build that needs it, up to [`MAX_ATTEMPTS`].
///
/// # Errors
/// On a database error.
pub async fn fail(mut render: Render, error: &str) -> laravel::Result<Render> {
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let error = Some(error.chars().take(4000).collect::<String>());
    let report: Option<serde_json::Value> = None;
    update!(render { state: "failed", error, completed_at: Some(now), render_ms, report }).await?;
    Ok(render)
}

/// The error a render gets when its claims ran out: every attempt was claimed and none finished.
pub const CLAIMS_RAN_OUT: &str = "the renderer stopped before finishing this PDF, on every attempt";

/// Renders whose last claim expired with no attempts left: they'd stay `rendering` forever. They fail, and the builds
/// waiting on them are processed again (their snapshots fail with the render). Run before each claim. Returns them.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_exhausted_claims() -> laravel::Result<Vec<Render>> {
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let failed: Vec<Render> = db::query!(
        "UPDATE renders SET state = 'failed', error = {CLAIMS_RAN_OUT}, completed_at = now(), updated_at = now(), \
           render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL \
         WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
           AND attempts >= {attempts} \
         RETURNING *"
    )
    .select_as()
    .await?;
    for render in &failed {
        wake_waiting(render).await?;
    }
    Ok(failed)
}

/// The error a render of a deleted project gets: nothing will look at its pages. Not counted as a renderer failure in
/// the metrics.
pub const PROJECT_DELETED: &str = "its project was deleted";

/// Fail a deleted project's renders still queued, being drawn or checked ([`PROJECT_DELETED`]), and process again the
/// builds waiting on them. Run before each claim and by [`sweep`]. Returns how many.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_deleted_projects() -> laravel::Result<usize> {
    let deleted: Vec<Render> = db::query!(
        "UPDATE renders r SET state = 'failed', error = {PROJECT_DELETED}, completed_at = now(), updated_at = now(), \
           render_ms = (EXTRACT(EPOCH FROM (now() - r.claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL, \
           report = NULL \
         FROM projects p \
         WHERE p.id = r.project_id AND p.deleted_at IS NOT NULL AND r.state IN ('queued', 'rendering', 'verifying') \
         RETURNING r.*"
    )
    .select_as()
    .await?;
    for render in &deleted {
        wake_waiting(render).await?;
    }
    Ok(deleted.len())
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
    /// Renders `verifying` past [`VERIFY_TIMEOUT_SECONDS`] (their job lost), checked again.
    pub rechecked: usize,
    /// Renders still `verifying` past [`VERIFY_GIVE_UP_SECONDS`], failed.
    pub unverified: usize,
}

/// Recover renders a renderer or a job left behind, every minute from the scheduler's builds sweep, whether or not any
/// renderer is claiming (5 Dec 2026: render 798's renderer was restarted while reporting, and the render stayed
/// `rendering`):
/// - a deleted project's renders still queued, being drawn or checked fail ([`fail_deleted_projects`]);
/// - a claim older than [`CLAIM_TIMEOUT_SECONDS`] is dropped: the render is queued again while it has attempts left
///   (its old claim's token no longer works), else it fails ([`fail_exhausted_claims`]);
/// - a render `verifying` past [`VERIFY_TIMEOUT_SECONDS`] has its check queued again, and one past
///   [`VERIFY_GIVE_UP_SECONDS`] fails.
///
/// The builds waiting on a render that failed are processed again.
///
/// # Errors
/// On a database or queue error.
pub async fn sweep() -> laravel::Result<Swept> {
    let project_deleted = fail_deleted_projects().await?;
    let out_of_attempts = fail_exhausted_claims().await?.len();
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let requeued = db::query!(
        "UPDATE renders SET state = 'queued', claim_token_hash = NULL, updated_at = now() \
         WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
           AND attempts < {attempts}"
    )
    .update()
    .await?;
    let give_up = VERIFY_GIVE_UP_SECONDS;
    let stale: Vec<i64> = db::query!(
        "SELECT id FROM renders WHERE state = 'verifying' AND updated_at < now() - make_interval(secs => {give_up}) \
         ORDER BY id"
    )
    .select_as()
    .await?;
    for id in &stale {
        fail_unverified(*id, "the check didn't finish within an hour").await?;
    }
    let verify = VERIFY_TIMEOUT_SECONDS;
    let lost: Vec<i64> = db::query!(
        "SELECT id FROM renders WHERE state = 'verifying' AND updated_at < now() - make_interval(secs => {verify}) \
         ORDER BY id"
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
        unverified: stale.len(),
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
    let (render_id, project_id, blob) = (render.id, render.project_id, render.source_blob.as_str());
    let rows = db::query!(
        "SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
         WHERE b.state = 'processing' AND s.render_id = {render_id} \
         UNION \
         SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
         WHERE b.state = 'processing' AND b.project_id = {project_id} AND s.kind = 'document' \
           AND (s.name, s.platform) IN ( \
             SELECT o.name, o.platform FROM snapshots o WHERE o.source_blob = {blob} AND o.kind = 'document')"
    )
    .select()
    .await?;
    for build_id in rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()) {
        crate::jobs::process_build::ProcessBuild { build_id }.dispatch().await?;
    }
    Ok(())
}

/// Hand the oldest waiting render for `renderer_version` to a renderer, with the token its claim gets (the renderer
/// needs it to upload the render's pages and complete it), or `None` when there's nothing to do. Projects take turns:
/// the next render is the oldest from the project with the fewest being drawn now, so one account's flood of PDFs can't
/// hold the renderers from everyone else. A claim older than [`CLAIM_TIMEOUT_SECONDS`] is handed out again, until
/// [`MAX_ATTEMPTS`]; past that the render fails ([`fail_exhausted_claims`]). A deleted project's render is never handed
/// out: it fails first ([`fail_deleted_projects`]). The version must match the render's exactly (the last part of
/// `engine/dpi/version`).
///
/// # Errors
/// On a database error.
pub async fn claim(renderer_version: &str) -> laravel::Result<Option<(Render, String)>> {
    fail_deleted_projects().await?;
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
        if p.width == 0
            || p.height == 0
            || p.width > visualci_core::image_hash::MAX_WIDTH
            || p.height > visualci_core::image_hash::MAX_HEIGHT
        {
            return Err(format!("page {n}: {}x{} isn't a page size", p.width, p.height));
        }
        if !is_hex_sha256(&p.fingerprint) || !is_hex_sha256(&p.image_fingerprint) {
            return Err(format!("page {n}: fingerprints are 64 lowercase hex characters"));
        }
        if p.text.len() > MAX_PAGE_TEXT_BYTES {
            return Err(format!("page {n}: more than {MAX_PAGE_TEXT_BYTES} bytes of text"));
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
    let dpi = parts.next().and_then(|d| d.trim_end_matches("dpi").parse().ok()).unwrap_or(140);
    (engine, dpi)
}
