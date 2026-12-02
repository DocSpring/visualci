//! Renders: a source (a PDF) turned into page images by one renderer. Cached per project by `(source fingerprint,
//! renderer)`, so a document that hasn't changed is never rendered twice, whichever build, branch or laptop sends it.
//! Never across projects: the fingerprint is the client's word, and another account's render under it would be
//! compared in place of the project's own PDF.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement, sea_query::OnConflict};
use serde::{Deserialize, Serialize};

pub use super::_entities::renders::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

/// A claim older than this is treated as abandoned (the renderer died) and the render is handed out again.
const CLAIM_TIMEOUT_SECONDS: i64 = 600;
const MAX_ATTEMPTS: i32 = 3;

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

/// Fill in pages' text from `texts`.
///
/// # Errors
/// On a database error.
pub async fn with_text(db: &impl ConnectionTrait, mut pages: Vec<RenderPage>) -> ModelResult<Vec<RenderPage>> {
    let shas: Vec<String> = pages.iter().map(|p| p.text_sha.clone()).collect();
    let texts = super::texts::load(db, &shas).await?;
    for p in &mut pages {
        if let Some(t) = texts.get(&p.text_sha) {
            p.text.clone_from(t);
        }
    }
    Ok(pages)
}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such render.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// A usable render for this source, if one exists (done, or queued or rendering).
    ///
    /// # Errors
    /// On a database error.
    pub async fn find_usable(
        db: &impl ConnectionTrait,
        project_id: i64,
        fingerprint: &str,
        renderer: &str,
    ) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(renders::Column::ProjectId.eq(project_id))
            .filter(renders::Column::SourceFingerprint.eq(fingerprint))
            .filter(renders::Column::Renderer.eq(renderer))
            .filter(renders::Column::State.ne("failed"))
            .one(db)
            .await?)
    }

    /// The render for this source, queued if it doesn't exist yet (or failed before).
    ///
    /// # Errors
    /// On a database error.
    pub async fn find_or_queue(
        db: &DatabaseConnection,
        project_id: i64,
        fingerprint: &str,
        renderer: &str,
        source_blob: &str,
    ) -> ModelResult<Self> {
        Entity::insert(ActiveModel {
            project_id: Set(Some(project_id)),
            source_fingerprint: Set(fingerprint.to_string()),
            renderer: Set(renderer.to_string()),
            source_blob: Set(source_blob.to_string()),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::columns([
                renders::Column::ProjectId,
                renders::Column::SourceFingerprint,
                renders::Column::Renderer,
            ])
            .do_nothing()
            .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
        let render = Entity::find()
            .filter(renders::Column::ProjectId.eq(project_id))
            .filter(renders::Column::SourceFingerprint.eq(fingerprint))
            .filter(renders::Column::Renderer.eq(renderer))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        if render.state == "failed" && render.attempts < MAX_ATTEMPTS {
            let mut active = render.into_active_model();
            active.state = Set("queued".to_string());
            active.source_blob = Set(source_blob.to_string());
            return Ok(active.update(db).await?);
        }
        Ok(render)
    }

    /// Hand the oldest waiting render for `renderer_version` to a renderer, or `None` when there's nothing to do.
    ///
    /// # Errors
    /// On a database error.
    /// With the token for this claim: the renderer needs it to upload the render's pages and complete it.
    /// Projects take turns: the next render is the oldest from the project with the fewest being drawn now, so one
    /// account's flood of PDFs can't hold the renderers from everyone else.
    pub async fn claim(db: &DatabaseConnection, renderer_version: &str) -> ModelResult<Option<(Self, String)>> {
        use rand::Rng;
        let token: String = rand::rng().sample_iter(&rand::distr::Alphanumeric).take(40).map(char::from).collect();
        let hash = visualci_core::sha256_hex(token.as_bytes());
        let sql = format!(
            "UPDATE renders SET state = 'rendering', claimed_at = now(), attempts = attempts + 1, updated_at = now(), \
               claim_token_hash = $2, \
               wait_ms = COALESCE(wait_ms, (EXTRACT(EPOCH FROM (now() - created_at)) * 1000)::BIGINT) \
             WHERE id = (SELECT r.id FROM renders r \
               WHERE r.renderer LIKE '%/' || $1 \
                 AND (r.state = 'queued' OR (r.state = 'rendering' AND r.claimed_at < now() - interval '{CLAIM_TIMEOUT_SECONDS} seconds')) \
                 AND r.attempts < {MAX_ATTEMPTS} \
               ORDER BY (SELECT COUNT(*) FROM renders o WHERE o.project_id IS NOT DISTINCT FROM r.project_id \
                          AND o.state = 'rendering'), r.id \
               LIMIT 1 FOR UPDATE SKIP LOCKED) \
             RETURNING *"
        );
        Ok(Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                [renderer_version.into(), hash.into()],
            ))
            .one(db)
            .await?
            .map(|r| (r, token)))
    }

    /// Whether `token` is this render's current claim's.
    #[must_use]
    pub fn claimed_with(&self, token: &str) -> bool {
        self.state == "rendering"
            && self.claim_token_hash.as_deref().is_some_and(|h| h == visualci_core::sha256_hex(token.as_bytes()))
    }

    pub fn pages(&self) -> Vec<RenderPage> {
        serde_json::from_value(self.pages.clone()).unwrap_or_default()
    }

    /// The engine and DPI from the renderer key (`pdfbox/140dpi/<version>`).
    pub fn engine_and_dpi(&self) -> (String, u32) {
        let mut parts = self.renderer.split('/');
        let engine = parts.next().unwrap_or("pdfbox").to_string();
        let dpi = parts.next().and_then(|d| d.trim_end_matches("dpi").parse().ok()).unwrap_or(140);
        (engine, dpi)
    }

    pub fn is_finished(&self) -> bool {
        self.state == "done" || self.state == "failed"
    }
}

impl ActiveModel {
    /// # Errors
    /// On a database error.
    pub async fn complete(mut self, db: &DatabaseConnection, pages: &[RenderPage]) -> ModelResult<Model> {
        let bodies: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
        let shas = super::texts::store(db, &bodies).await?;
        let pages: Vec<RenderPage> =
            pages.iter().zip(shas).map(|(p, text_sha)| RenderPage { text_sha, text: String::new(), ..p.clone() }).collect();
        self.state = Set("done".to_string());
        self.pages = Set(serde_json::to_value(pages).unwrap_or_default());
        self.error = Set(None);
        self.finished();
        Ok(self.update(db).await?)
    }

    /// Record a failure. The render is retried by the next build that needs it, up to `MAX_ATTEMPTS`.
    ///
    /// # Errors
    /// On a database error.
    pub async fn fail(mut self, db: &DatabaseConnection, error: &str) -> ModelResult<Model> {
        self.state = Set("failed".to_string());
        self.error = Set(Some(error.chars().take(4000).collect()));
        self.finished();
        Ok(self.update(db).await?)
    }

    /// Record when it finished and how long it took from its claim.
    fn finished(&mut self) {
        let now = chrono::Utc::now();
        self.completed_at = Set(Some(now.into()));
        if let sea_orm::ActiveValue::Unchanged(Some(claimed)) | sea_orm::ActiveValue::Set(Some(claimed)) =
            &self.claimed_at
        {
            self.render_ms = Set(Some((now - claimed.with_timezone(&chrono::Utc)).num_milliseconds().max(0)));
        }
    }
}
