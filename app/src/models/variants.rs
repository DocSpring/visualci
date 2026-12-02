use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `variants`.
#[model(table = "variants")]
pub struct Variant {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    #[default]
    pub platform: String,
    #[default]
    pub page_index: i32,
    pub image: String,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
