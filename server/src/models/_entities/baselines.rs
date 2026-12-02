//! `SeaORM` Entity for per-snapshot baselines (see the migrations m20261201_000004_baselines and m20261201_000005_baseline_provenance).

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "baselines")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub project_id: i64,
    #[sea_orm(column_type = "Text")]
    pub build_name: String,
    #[sea_orm(column_type = "Text")]
    pub name: String,
    #[sea_orm(column_type = "Text")]
    pub platform: String,
    #[sea_orm(column_type = "Text")]
    pub environment: String,
    #[sea_orm(column_type = "Text")]
    pub branch: String,
    #[sea_orm(column_type = "Text")]
    pub commit_sha: String,
    pub build_id: i64,
    pub snapshot_id: Option<i64>,
    pub approved_by: Option<i64>,
    /// The review that approved it (none for automatic baselines).
    pub review_id: Option<i64>,
    #[sea_orm(column_type = "Text")]
    pub approval: String,
    #[sea_orm(column_type = "Text")]
    pub mode: String,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
