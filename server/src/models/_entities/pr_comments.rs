//! `SeaORM` Entity: VisualCI's comment on a pull request, one per project and pull request.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "pr_comments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub project_id: i64,
    pub pr_number: i32,
    /// The forge's ID for the comment, to edit it.
    #[sea_orm(column_type = "Text")]
    pub forge_comment_id: String,
    /// The body last sent, hashed: an update that wouldn't change it isn't sent.
    #[sea_orm(column_type = "Text", nullable)]
    pub body_sha256: Option<String>,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
