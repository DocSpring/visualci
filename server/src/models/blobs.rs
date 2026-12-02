use loco_rs::prelude::*;
use sea_orm::sea_query::OnConflict;

pub use super::_entities::blobs::{self, ActiveModel, Entity, Model};
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

impl Model {
    /// # Errors
    /// On a database error.
    pub async fn find(db: &impl ConnectionTrait, sha256: &str) -> ModelResult<Option<Self>> {
        Ok(Entity::find_by_id(sha256.to_string()).one(db).await?)
    }

    /// Which of these blobs exist (retention deletes old ones).
    ///
    /// # Errors
    /// On a database error.
    pub async fn existing(
        db: &impl ConnectionTrait,
        shas: &[String],
    ) -> ModelResult<std::collections::HashSet<String>> {
        let mut out = std::collections::HashSet::new();
        for chunk in shas.chunks(1000) {
            let found: Vec<String> = Entity::find()
                .select_only()
                .column(blobs::Column::Sha256)
                .filter(blobs::Column::Sha256.is_in(chunk.to_vec()))
                .into_tuple()
                .all(db)
                .await?;
            out.extend(found);
        }
        Ok(out)
    }

    /// Record a blob a client or renderer is about to upload (or already has). Returns it.
    ///
    /// # Errors
    /// On a database error.
    pub async fn register(db: &impl ConnectionTrait, sha256: &str, size: i64, content_type: &str) -> ModelResult<Self> {
        Entity::insert(ActiveModel {
            sha256: Set(sha256.to_string()),
            size: Set(size),
            content_type: Set(content_type.to_string()),
            ..Default::default()
        })
        .on_conflict(OnConflict::column(blobs::Column::Sha256).do_nothing().to_owned())
        .exec_without_returning(db)
        .await?;
        Self::find(db, sha256).await?.ok_or(ModelError::EntityNotFound)
    }

    pub fn is_uploaded(&self) -> bool {
        self.uploaded_at.is_some()
    }

    /// Check the store for blobs not yet confirmed and mark the ones that arrived with bytes matching their hash (one
    /// that doesn't match is deleted, to be uploaded again). Returns the hashes still missing.
    ///
    /// # Errors
    /// On a database or storage error.
    pub async fn confirm_uploads(db: &DatabaseConnection, store: &BlobStore, hashes: &[String]) -> Result<Vec<String>> {
        let mut missing = Vec::new();
        for sha256 in hashes {
            let Some(blob) = Self::find(db, sha256).await? else {
                missing.push(sha256.clone());
                continue;
            };
            if blob.is_uploaded() {
                continue;
            }
            if let Some(size) = store.verify(sha256).await? {
                let mut active = blob.into_active_model();
                active.uploaded_at = Set(Some(chrono::Utc::now().into()));
                active.size = Set(i64::try_from(size).unwrap_or(i64::MAX));
                active.update(db).await?;
            } else {
                missing.push(sha256.clone());
            }
        }
        Ok(missing)
    }

    /// Store bytes the server produced itself (diff overlays) and record them.
    ///
    /// # Errors
    /// On a database or storage error.
    pub async fn store(db: &DatabaseConnection, store: &BlobStore, bytes: Vec<u8>, content_type: &str) -> Result<Self> {
        let size = bytes.len() as i64;
        let sha256 = store.put(bytes, content_type).await?;
        let blob = Self::register(db, &sha256, size, content_type).await?;
        if blob.is_uploaded() {
            return Ok(blob);
        }
        let mut active = blob.into_active_model();
        active.uploaded_at = Set(Some(chrono::Utc::now().into()));
        Ok(active.update(db).await?)
    }

    /// The image's pixel fingerprint and size, computed (and cached on the row) on first use.
    ///
    /// # Errors
    /// When the blob is missing or isn't an image.
    pub async fn image_info(self, db: &DatabaseConnection, store: &BlobStore) -> Result<(String, u32, u32)> {
        if let (Some(fp), Some(w), Some(h)) = (&self.pixel_fingerprint, self.width, self.height) {
            return Ok((fp.clone(), w as u32, h as u32));
        }
        let bytes = store.get(&self.sha256).await?;
        let image = visualci_core::image_hash::decode(&bytes)
            .map_err(|e| Error::string(&format!("{}: {e}", self.sha256)))?
            .to_rgba8();
        let fp = visualci_core::image_hash::fingerprint_rgba(&image);
        let (w, h) = image.dimensions();
        let mut active = self.into_active_model();
        active.pixel_fingerprint = Set(Some(fp.clone()));
        active.width = Set(Some(w as i32));
        active.height = Set(Some(h as i32));
        active.update(db).await?;
        Ok((fp, w, h))
    }
}
