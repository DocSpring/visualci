use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A person. Everyone signs in through a forge (their forge accounts are `Identity` rows), and MCP clients act for
/// them once they approve a connection.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub pid: Uuid,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub avatar_url: Option<String>,
    pub staff: bool,
    pub signup_via: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
