//! Who belongs to an organization, with which role, and where that came from (see "Access and forges" in
//! docs/design.md).

use std::collections::HashMap;

use loco_rs::prelude::*;

pub use super::_entities::memberships::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

/// A member's role, lowest first.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Sees builds and snapshots; changes nothing.
    Read,
    /// Everything a build needs: uploads, review and approval.
    Member,
    /// Also settings, projects, tokens, billing and members.
    Admin,
}

impl Role {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Member => "member",
            Self::Admin => "admin",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Read),
            "member" => Some(Self::Member),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    /// Whether this role can review builds and send them.
    #[must_use]
    pub const fn can_review(self) -> bool {
        matches!(self, Self::Member | Self::Admin)
    }

    #[must_use]
    pub const fn is_admin(self) -> bool {
        matches!(self, Self::Admin)
    }
}

/// Where a membership came from.
pub const CREATED: &str = "created";
pub const INVITE: &str = "invite";
pub const STAFF: &str = "staff";

impl Model {
    /// The stored role (a row always has a valid one; the database checks it).
    #[must_use]
    pub fn role(&self) -> Role {
        Role::parse(&self.role).unwrap_or(Role::Read)
    }

    /// Whether this row is kept in step with a forge (and so mustn't be edited by hand).
    #[must_use]
    pub fn from_forge(&self) -> bool {
        crate::forge::ForgeKind::parse(&self.source).is_some()
    }

    /// Add someone, or change their role, as `source`. Used by invitations and staff; never touches the forge's rows
    /// except to take them over (an explicit grant wins over a derived one).
    ///
    /// # Errors
    /// On a database error.
    pub async fn grant(
        db: &impl ConnectionTrait,
        organization_id: i64,
        user_id: i64,
        role: Role,
        source: &str,
    ) -> ModelResult<Self> {
        let existing = Entity::find()
            .filter(memberships::Column::OrganizationId.eq(organization_id))
            .filter(memberships::Column::UserId.eq(user_id))
            .one(db)
            .await?;
        Ok(match existing {
            Some(m) => {
                let mut a = m.into_active_model();
                a.role = Set(role.as_str().to_string());
                a.source = Set(source.to_string());
                a.synced_at = Set(None);
                a.update(db).await?
            }
            None => {
                let m = ActiveModel {
                    organization_id: Set(organization_id),
                    user_id: Set(user_id),
                    role: Set(role.as_str().to_string()),
                    source: Set(source.to_string()),
                    ..Default::default()
                }
                .insert(db)
                .await?;
                crate::notify::member_changed(db, organization_id, user_id, Some(role.as_str()))
                    .await
                    .map_err(|e| ModelError::Any(e.into()))?;
                m
            }
        })
    }

    /// Set what a forge says `user_id` may do: `grants` is the role in each organization the forge gives them, over
    /// the organizations in `scope` (every organization when `None`). Rows from the forge are added, changed or
    /// removed to match; rows from another source (created, invite, staff) are left alone. Returns how many rows
    /// changed.
    ///
    /// # Errors
    /// On a database error.
    pub async fn apply_forge(
        db: &impl ConnectionTrait,
        user_id: i64,
        forge: crate::forge::ForgeKind,
        grants: &HashMap<i64, Role>,
        scope: Option<&[i64]>,
    ) -> ModelResult<usize> {
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let rows = Entity::find().filter(memberships::Column::UserId.eq(user_id)).all(db).await?;
        let mut changed = 0;
        for (org, role) in grants {
            match rows.iter().find(|m| m.organization_id == *org) {
                Some(m) if m.source == forge.as_str() => {
                    let moved = m.role != role.as_str();
                    let mut a = m.clone().into_active_model();
                    a.role = Set(role.as_str().to_string());
                    a.synced_at = Set(Some(now));
                    a.update(db).await?;
                    changed += usize::from(moved);
                }
                Some(_) => {}
                None => {
                    ActiveModel {
                        organization_id: Set(*org),
                        user_id: Set(user_id),
                        role: Set(role.as_str().to_string()),
                        source: Set(forge.as_str().to_string()),
                        synced_at: Set(Some(now)),
                        ..Default::default()
                    }
                    .insert(db)
                    .await?;
                    crate::notify::member_changed(db, *org, user_id, Some(role.as_str()))
                        .await
                        .map_err(|e| ModelError::Any(e.into()))?;
                    changed += 1;
                }
            }
        }
        for m in rows {
            let in_scope = scope.is_none_or(|s| s.contains(&m.organization_id));
            if m.source == forge.as_str() && in_scope && !grants.contains_key(&m.organization_id) {
                let (org, user) = (m.organization_id, m.user_id);
                m.delete(db).await?;
                crate::notify::member_changed(db, org, user, None).await.map_err(|e| ModelError::Any(e.into()))?;
                changed += 1;
            }
        }
        Ok(changed)
    }
}
