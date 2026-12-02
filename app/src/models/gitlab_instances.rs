use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A self-managed GitLab instance an organization signs in with: its base URL and the OAuth application its admin made
/// there, whose secret is stored encrypted (`secrets::encrypt`).
#[model(table = "gitlab_instances")]
pub struct GitlabInstance {
    pub id: i64,
    pub pid: Uuid,
    pub organization_id: i64,
    pub base_url: String,
    pub client_id: String,
    #[serde(skip)]
    pub client_secret_enc: String,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
