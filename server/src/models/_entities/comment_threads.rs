//! `SeaORM` Entity: a comment thread on one snapshot of a project's branch.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "comment_threads")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub pid: Uuid,
    pub project_id: i64,
    #[sea_orm(column_type = "Text")]
    pub branch: String,
    #[sea_orm(column_type = "Text")]
    pub snapshot_name: String,
    #[sea_orm(column_type = "Text")]
    pub platform: String,
    /// The page's position; `None` for the whole snapshot.
    pub page: Option<i32>,
    /// `base` or `head`.
    #[sea_orm(column_type = "Text")]
    pub side: String,
    /// `{"kind": "image"}`, `{"kind": "point", "x", "y"}` or `{"kind": "box", "x", "y", "w", "h"}`, in pixels of the
    /// pinned side's image from its top left.
    #[sea_orm(column_type = "JsonBinary")]
    pub anchor: Json,
    /// The build it was started on.
    pub build_id: Option<i64>,
    pub resolved_at: Option<DateTimeWithTimeZone>,
    pub resolved_by: Option<i64>,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
