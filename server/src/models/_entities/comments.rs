//! `SeaORM` Entity: one comment in a thread.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "comments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub pid: Uuid,
    pub thread_id: i64,
    pub user_id: Option<i64>,
    /// `person` (the web app) or `agent` (MCP or the API).
    #[sea_orm(column_type = "Text")]
    pub author_kind: String,
    /// The agent's name, for an agent's comment.
    #[sea_orm(column_type = "Text", nullable)]
    pub agent: Option<String>,
    /// Markdown.
    #[sea_orm(column_type = "Text")]
    pub body: String,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
