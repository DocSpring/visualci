//! A user's accounts on forges (see "Access and forges" in docs/design.md).

use std::collections::HashMap;

use loco_rs::prelude::*;

pub use super::_entities::identities::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

/// Each user's forge identities, oldest first.
///
/// # Errors
/// On a database error.
pub async fn for_users(db: &impl ConnectionTrait, user_ids: &[i64]) -> ModelResult<HashMap<i64, Vec<Model>>> {
    let mut by_user: HashMap<i64, Vec<Model>> = HashMap::new();
    if user_ids.is_empty() {
        return Ok(by_user);
    }
    let rows = Entity::find()
        .filter(identities::Column::UserId.is_in(user_ids.to_vec()))
        .order_by_asc(identities::Column::Id)
        .all(db)
        .await?;
    for row in rows {
        by_user.entry(row.user_id).or_default().push(row);
    }
    Ok(by_user)
}

/// A user's forge login to show (`octocat`), from their first identity.
///
/// # Errors
/// On a database error.
pub async fn login_of(db: &impl ConnectionTrait, user_id: i64) -> ModelResult<Option<String>> {
    Ok(Entity::find()
        .filter(identities::Column::UserId.eq(user_id))
        .order_by_asc(identities::Column::Id)
        .one(db)
        .await?
        .map(|i| i.login))
}

/// `[{forge, login}]` for JSON.
#[must_use]
pub fn json(identities: &[Model]) -> serde_json::Value {
    serde_json::Value::Array(
        identities.iter().map(|i| serde_json::json!({ "forge": i.forge, "login": i.login })).collect(),
    )
}
