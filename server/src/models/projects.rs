use loco_rs::prelude::*;

pub use super::_entities::projects::{self, ActiveModel, Entity, Model};
use super::organizations;

impl ActiveModelBehavior for ActiveModel {}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_pid(db: &impl ConnectionTrait, pid: Uuid) -> ModelResult<Self> {
        Entity::find().filter(projects::Column::Pid.eq(pid)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_slugs(db: &impl ConnectionTrait, org_slug: &str, slug: &str) -> ModelResult<Self> {
        let org = organizations::Model::find_by_slug(db, org_slug).await?;
        Entity::find()
            .filter(projects::Column::OrganizationId.eq(org.id))
            .filter(projects::Column::Slug.eq(slug))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// On a database error.
    pub async fn for_organization(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(projects::Column::OrganizationId.eq(organization_id))
            .order_by_asc(projects::Column::Slug)
            .all(db)
            .await?)
    }

    /// # Errors
    /// `EntityAlreadyExists` when the organization has a project with this slug.
    pub async fn create(db: &DatabaseConnection, organization_id: i64, slug: &str, name: &str) -> ModelResult<Self> {
        if Entity::find()
            .filter(projects::Column::OrganizationId.eq(organization_id))
            .filter(projects::Column::Slug.eq(slug))
            .one(db)
            .await?
            .is_some()
        {
            return Err(ModelError::EntityAlreadyExists {});
        }
        Ok(ActiveModel {
            pid: Set(Uuid::new_v4()),
            organization_id: Set(organization_id),
            slug: Set(slug.to_string()),
            name: Set(name.to_string()),
            ..Default::default()
        }
        .insert(db)
        .await?)
    }

    /// The render cache key for this project's documents: the engine, its settings and the renderer image's version.
    /// Changing any of them means new renders.
    pub fn renderer_key(&self, engine: Option<&str>, renderer_version: &str) -> String {
        format!("{}/{}dpi/{}", engine.unwrap_or(&self.renderer), self.dpi, renderer_version)
    }

    /// Diff options for a snapshot, from its own overrides or the project's defaults.
    pub fn diff_options(
        &self,
        threshold: Option<f64>,
        ignore_anti_aliasing: Option<bool>,
    ) -> visualci_core::diff::DiffOptions {
        visualci_core::diff::DiffOptions {
            threshold: threshold.unwrap_or(self.threshold),
            ignore_anti_aliasing: ignore_anti_aliasing.unwrap_or(self.ignore_anti_aliasing),
        }
    }
}
