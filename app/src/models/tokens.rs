use laravel::model::model;
use laravel::time::Timestamp;

/// A personal access token (`vcu_…`): whatever its user can do, in every organization they belong to.
#[model]
pub struct UserToken {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    pub token_prefix: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A project token (`vci_…`): CI's, for one project.
#[model]
pub struct ProjectToken {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    pub token_prefix: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The SHA-256 a token is stored as, hex.
#[must_use]
pub fn token_hash(token: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(token.as_bytes()))
}
