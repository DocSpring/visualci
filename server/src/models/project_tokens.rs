use loco_rs::prelude::*;
use rand::Rng;

pub use super::_entities::project_tokens::{self, ActiveModel, Entity, Model};
use super::projects;

impl ActiveModelBehavior for ActiveModel {}

const PREFIX: &str = "vci_";

fn hash(token: &str) -> String {
    visualci_core::sha256_hex(token.as_bytes())
}

impl Model {
    /// Create a token for a project. Returns the row and the token itself, which is shown once and only its hash is
    /// kept.
    ///
    /// # Errors
    /// On a database error.
    pub async fn generate(db: &DatabaseConnection, project_id: i64, name: &str) -> ModelResult<(Self, String)> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let secret: String = {
            let mut rng = rand::rng();
            (0..40).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
        };
        let token = format!("{PREFIX}{secret}");
        let row = ActiveModel {
            project_id: Set(project_id),
            name: Set(name.to_string()),
            token_hash: Set(hash(&token)),
            token_prefix: Set(token[..PREFIX.len() + 6].to_string()),
            ..Default::default()
        }
        .insert(db)
        .await?;
        Ok((row, token))
    }

    /// The project a token belongs to, recording its use.
    ///
    /// # Errors
    /// `EntityNotFound` for an unknown token.
    pub async fn authenticate(db: &DatabaseConnection, token: &str) -> ModelResult<(projects::Model, String)> {
        if !token.starts_with(PREFIX) {
            return Err(ModelError::EntityNotFound);
        }
        let row = Entity::find()
            .filter(project_tokens::Column::TokenHash.eq(hash(token)))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let project = projects::Model::find_by_id(db, row.project_id).await?;
        let name = row.name.clone();
        let mut active = row.into_active_model();
        active.last_used_at = Set(Some(chrono::Utc::now().into()));
        active.update(db).await?;
        Ok((project, name))
    }

    /// # Errors
    /// On a database error.
    pub async fn for_project(db: &impl ConnectionTrait, project_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(project_tokens::Column::ProjectId.eq(project_id))
            .order_by_asc(project_tokens::Column::Id)
            .all(db)
            .await?)
    }
}
