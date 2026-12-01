//! `SeaORM` Entity: a user's account on a forge.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "identities")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    #[sea_orm(column_type = "Text")]
    pub forge: String,
    /// The forge's own, permanent user ID (GitHub's numeric ID, as text).
    #[sea_orm(column_type = "Text")]
    pub forge_user_id: String,
    #[sea_orm(column_type = "Text")]
    pub login: String,
    /// Where the account lives: '' for github.com and gitlab.com, a self-managed GitLab's base URL otherwise.
    #[sea_orm(column_type = "Text")]
    pub site: String,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::users::Entity",
        from = "Column::UserId",
        to = "super::users::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    Users,
}

impl Related<super::users::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Users.def()
    }
}
