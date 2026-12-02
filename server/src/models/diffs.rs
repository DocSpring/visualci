//! Image diffs, cached by `(base image, head image, options)`: the same pair is never diffed twice.

use std::io::Cursor;

use loco_rs::prelude::*;
use sea_orm::sea_query::OnConflict;
use visualci_core::diff::{DiffOptions, DiffResult};

pub use super::_entities::diffs::{self, ActiveModel, Entity, Model};
use super::blobs;
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

pub fn options_key(options: &DiffOptions) -> String {
    format!("{}/t{}/aa{}", visualci_core::diff::ALGORITHM, options.threshold, u8::from(options.ignore_anti_aliasing))
}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such diff.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// The diff of two images, computed and stored (with its overlay image) the first time it's asked for.
    ///
    /// # Errors
    /// When an image is missing or can't be decoded.
    pub async fn find_or_compute(
        db: &DatabaseConnection,
        store: &BlobStore,
        base_image: &str,
        head_image: &str,
        options: DiffOptions,
    ) -> Result<Self> {
        let key = options_key(&options);
        let existing = Entity::find()
            .filter(diffs::Column::BaseImage.eq(base_image))
            .filter(diffs::Column::HeadImage.eq(head_image))
            .filter(diffs::Column::OptionsKey.eq(&key))
            .one(db)
            .await?;
        // A diff whose overlay image retention deleted is computed again, and its row gets the new overlay.
        let stale = match existing {
            Some(diff) if diff.overlay_blob.is_some() || diff.result().is_none_or(|r| r.is_identical()) => {
                return Ok(diff);
            }
            other => other,
        };

        let (base_bytes, head_bytes) = (store.get(base_image).await?, store.get(head_image).await?);
        let (result, overlay_png) = tokio::task::spawn_blocking(move || -> std::result::Result<_, String> {
            let base = visualci_core::image_hash::decode(&base_bytes).map_err(|e| e.to_string())?.to_rgba8();
            let head = visualci_core::image_hash::decode(&head_bytes).map_err(|e| e.to_string())?.to_rgba8();
            let (result, overlay) = visualci_core::diff::diff(&base, &head, options);
            let overlay_png = if result.is_identical() {
                None
            } else {
                let mut png = Vec::new();
                overlay.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
                Some(png)
            };
            Ok((result, overlay_png))
        })
        .await
        .map_err(|e| Error::string(&e.to_string()))?
        .map_err(|e| Error::string(&format!("diffing {base_image} and {head_image}: {e}")))?;

        let overlay_blob = match overlay_png {
            Some(png) => Some(blobs::Model::store(db, store, png, "image/png").await?.sha256),
            None => None,
        };
        if let Some(diff) = stale {
            let mut active = diff.into_active_model();
            active.overlay_blob = Set(overlay_blob);
            return Ok(active.update(db).await?);
        }
        Entity::insert(ActiveModel {
            base_image: Set(base_image.to_string()),
            head_image: Set(head_image.to_string()),
            options_key: Set(key.clone()),
            changed_pixels: Set(result.changed_pixels as i64),
            changed_fraction: Set(result.changed_fraction),
            size_changed: Set(result.size_changed),
            fingerprint: Set(result.fingerprint.clone()),
            result: Set(serde_json::to_value(&result).unwrap_or_default()),
            overlay_blob: Set(overlay_blob),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::columns([diffs::Column::BaseImage, diffs::Column::HeadImage, diffs::Column::OptionsKey])
                .do_nothing()
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
        Entity::find()
            .filter(diffs::Column::BaseImage.eq(base_image))
            .filter(diffs::Column::HeadImage.eq(head_image))
            .filter(diffs::Column::OptionsKey.eq(&key))
            .one(db)
            .await?
            .ok_or_else(|| Error::string("diff vanished after insert"))
    }

    pub fn result(&self) -> Option<DiffResult> {
        serde_json::from_value(self.result.clone()).ok()
    }

    pub fn is_change(&self) -> bool {
        self.size_changed || self.changed_pixels > 0
    }
}
