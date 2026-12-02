//! Personal access tokens (`vcu_...`): a user's own tokens for the MCP server and scripts. A token can do whatever
//! its user can do in the web app, in every organization they belong to, except buy credits.
use loco_rs::prelude::*;
use rand::Rng;

pub use super::_entities::user_tokens::{self, ActiveModel, Entity, Model};
use super::users;

impl ActiveModelBehavior for ActiveModel {}

pub const PREFIX: &str = "vcu_";

fn hash(token: &str) -> String {
    visualci_core::sha256_hex(token.as_bytes())
}

impl Model {
    /// Create a token for a user. Returns the row and the token itself, which is shown once; only its hash is kept.
    ///
    /// # Errors
    /// On a database error.
    pub async fn generate(db: &DatabaseConnection, user_id: i64, name: &str) -> ModelResult<(Self, String)> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let secret: String = {
            let mut rng = rand::rng();
            (0..40).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
        };
        let token = format!("{PREFIX}{secret}");
        let row = ActiveModel {
            user_id: Set(user_id),
            name: Set(name.to_string()),
            token_hash: Set(hash(&token)),
            token_prefix: Set(token[..PREFIX.len() + 6].to_string()),
            ..Default::default()
        }
        .insert(db)
        .await?;
        Ok((row, token))
    }

    /// The user a token belongs to, recording its use.
    ///
    /// # Errors
    /// `EntityNotFound` for an unknown token.
    pub async fn authenticate(db: &DatabaseConnection, token: &str) -> ModelResult<(users::Model, String)> {
        if !token.starts_with(PREFIX) {
            return Err(ModelError::EntityNotFound);
        }
        let row = Entity::find()
            .filter(user_tokens::Column::TokenHash.eq(hash(token)))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let user = users::Entity::find_by_id(row.user_id).one(db).await?.ok_or(ModelError::EntityNotFound)?;
        let name = row.name.clone();
        let mut active = row.into_active_model();
        active.last_used_at = Set(Some(chrono::Utc::now().into()));
        active.update(db).await?;
        Ok((user, name))
    }

    /// # Errors
    /// On a database error.
    pub async fn for_user(db: &impl ConnectionTrait, user_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(user_tokens::Column::UserId.eq(user_id))
            .order_by_asc(user_tokens::Column::Id)
            .all(db)
            .await?)
    }
}
