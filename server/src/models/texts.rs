//! Page text, stored once by its SHA-256 (`texts.body` is lz4-compressed). Renders and page rows hold the hash.

use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

pub use super::_entities::texts::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

/// The hash a text is stored under.
#[must_use]
pub fn sha(body: &str) -> String {
    visualci_core::sha256_hex(body.as_bytes())
}

/// Store texts (once each) and return their hashes, in order.
///
/// # Errors
/// On a database error.
pub async fn store(db: &impl ConnectionTrait, bodies: &[&str]) -> ModelResult<Vec<String>> {
    let shas: Vec<String> = bodies.iter().map(|b| sha(b)).collect();
    let mut unique: HashMap<&str, &str> = HashMap::new();
    for (s, b) in shas.iter().zip(bodies) {
        unique.insert(s.as_str(), b);
    }
    let pairs: Vec<(&str, &str)> = unique.into_iter().collect();
    for chunk in pairs.chunks(500) {
        let (keys, values): (Vec<String>, Vec<String>) =
            chunk.iter().map(|(s, b)| ((*s).to_string(), (*b).to_string())).unzip();
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO texts (sha256, body) SELECT * FROM UNNEST($1::text[], $2::text[]) ON CONFLICT DO NOTHING",
            [keys.into(), values.into()],
        ))
        .await?;
    }
    Ok(shas)
}

/// The texts stored under these hashes.
///
/// # Errors
/// On a database error.
pub async fn load(db: &impl ConnectionTrait, shas: &[String]) -> ModelResult<HashMap<String, String>> {
    let mut wanted: Vec<String> = shas.iter().filter(|s| !s.is_empty()).cloned().collect();
    wanted.sort();
    wanted.dedup();
    let mut out = HashMap::new();
    for chunk in wanted.chunks(1000) {
        for t in Entity::find().filter(texts::Column::Sha256.is_in(chunk.to_vec())).all(db).await? {
            out.insert(t.sha256, t.body);
        }
    }
    Ok(out)
}
