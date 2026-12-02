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

/// The render for this source, queued when it doesn't exist yet (or failed before, under [`MAX_ATTEMPTS`]).
///
/// # Errors
/// On a database error.
pub async fn find_or_queue(
    project_id: i64,
    fingerprint: &str,
    renderer: &str,
    source_blob: &str,
) -> laravel::Result<Render> {
    db::query!(
        "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob) \
         VALUES ({project_id}, {fingerprint}, {renderer}, {source_blob}) \
         ON CONFLICT (project_id, source_fingerprint, renderer) DO NOTHING"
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
    }
    Ok(render)
}

/// Record a render's pages: their texts go to `texts`, and the pages keep the hashes.
///
/// # Errors
/// On a database error.
pub async fn complete(mut render: Render, pages: &[RenderPage]) -> laravel::Result<Render> {
    let bodies: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
    let shas = crate::storage::texts::store(&bodies).await?;
    let stored: Vec<RenderPage> =
        pages.iter().zip(shas).map(|(p, text_sha)| RenderPage { text_sha, text: String::new(), ..p.clone() }).collect();
    let pages = serde_json::to_value(stored).unwrap_or_default();
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    update!(render { state: "done", pages, error: None, completed_at: Some(now), render_ms }).await?;
    Ok(render)
}

/// Record a failure. The render is drawn again by the next build that needs it, up to [`MAX_ATTEMPTS`].
///
/// # Errors
/// On a database error.
pub async fn fail(mut render: Render, error: &str) -> laravel::Result<Render> {
    let now = laravel::now().timestamp();
    let render_ms = render.claimed_at.map(|claimed| now.as_millisecond() - claimed.as_millisecond());
    let error = Some(error.chars().take(4000).collect::<String>());
    update!(render { state: "failed", error, completed_at: Some(now), render_ms }).await?;
    Ok(render)
}
