//! `SeaORM` Entity: a self-managed GitLab instance an organization signs in with.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "gitlab_instances")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub pid: Uuid,
    pub organization_id: i64,
    /// `https://gitlab.example.com`, no trailing slash.
    #[sea_orm(column_type = "Text")]
    pub base_url: String,
    #[sea_orm(column_type = "Text")]
    pub client_id: String,
    /// The OAuth application's secret, encrypted (`secrets::encrypt`).
    #[sea_orm(column_type = "Text")]
    #[serde(skip_serializing)]
    pub client_secret_enc: String,
    pub created_by: Option<i64>,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
