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
    if render.state == "failed" && render.attempts < MAX_ATTEMPTS {
        let source_blob = source_blob.to_string();
        update!(render { state: "queued", source_blob }).await?;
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
/// the renderer reports it ([`record_document_fingerprint`]).
///
/// # Errors
/// On a database error.
pub async fn complete(
    mut render: Render,
    pages: &[RenderPage],
    document_fingerprint: Option<&str>,
    warnings: &[String],
) -> laravel::Result<Render> {
    if let Some(fingerprint) = document_fingerprint {
        record_document_fingerprint(&mut render, fingerprint).await?;
    }
    let bodies: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
    let shas = crate::storage::texts::store(&bodies).await?;
    // Each page image's size, as the renderer measured it, where its blob doesn't have one yet: get_snapshot and the
    // build page show each side's size, and a page image never goes through image_info otherwise.
    for p in pages.iter().filter(|p| !p.image.is_empty()) {
        let (sha, width, height) = (p.image.as_str(), i32::try_from(p.width).ok(), i32::try_from(p.height).ok());
        db::query!(
            "UPDATE blobs SET width = COALESCE(width, {width}), height = COALESCE(height, {height}) \
             WHERE sha256 = {sha} AND (width IS NULL OR height IS NULL)"
        )
        .update()
        .await?;
    }
    let stored: Vec<RenderPage> =
        pages.iter().zip(shas).map(|(p, text_sha)| RenderPage { text_sha, text: String::new(), ..p.clone() }).collect();
    let pages = serde_json::to_value(stored).unwrap_or_default();
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let warning = warning_of(warnings);
    update!(render { state: "done", pages, error: None, completed_at: Some(now), render_ms, warning }).await?;
    Ok(render)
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

/// Record a failure. The render is drawn again by the next build that needs it, up to [`MAX_ATTEMPTS`].
///
/// # Errors
/// On a database error.
pub async fn fail(render: Render, error: &str) -> laravel::Result<Render> {
    let attempts = render.attempts;
    fail_with_attempts(render, error, attempts).await
}

/// Fail the render and set its attempts, in one update.
async fn fail_with_attempts(mut render: Render, error: &str, attempts: i32) -> laravel::Result<Render> {
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let error = Some(error.chars().take(4000).collect::<String>());
    update!(render { state: "failed", error, completed_at: Some(now), render_ms, attempts }).await?;
    Ok(render)
}

/// Record a failure no other attempt would get past (the renderer found the PDF itself can't be read or drawn): its
/// attempts are used up, so later builds needing the PDF fail at once instead of drawing it again. A new renderer
/// version draws it afresh (its own render).
///
/// # Errors
/// On a database error.
pub async fn fail_permanently(render: Render, error: &str) -> laravel::Result<Render> {
    let attempts = render.attempts.max(MAX_ATTEMPTS);
    fail_with_attempts(render, error, attempts).await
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
/// [`MAX_ATTEMPTS`]; past that the render fails ([`fail_exhausted_claims`]). The version must match the render's
/// exactly (the last part of `engine/dpi/version`).
///
/// # Errors
/// On a database error.
pub async fn claim(renderer_version: &str) -> laravel::Result<Option<(Render, String)>> {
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
