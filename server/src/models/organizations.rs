use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

pub use super::_entities::organizations::{self, ActiveModel, Entity, Model};
use super::_entities::{credit_transactions, memberships};

impl ActiveModelBehavior for ActiveModel {}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such organization.
    pub async fn find_by_slug(db: &impl ConnectionTrait, slug: &str) -> ModelResult<Self> {
        Entity::find().filter(organizations::Column::Slug.eq(slug)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// Create an organization owned by `user_id`, with its starting credits.
    ///
    /// # Errors
    /// `EntityAlreadyExists` when the slug is taken.
    pub async fn create_with_owner(
        db: &DatabaseConnection,
        slug: &str,
        name: &str,
        user_id: i64,
        credits: i64,
    ) -> ModelResult<Self> {
        let txn = db.begin().await?;
        if Entity::find().filter(organizations::Column::Slug.eq(slug)).one(&txn).await?.is_some() {
            return Err(ModelError::EntityAlreadyExists {});
        }
        let org = ActiveModel {
            pid: Set(Uuid::new_v4()),
            slug: Set(slug.to_string()),
            name: Set(name.to_string()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        memberships::ActiveModel {
            organization_id: Set(org.id),
            user_id: Set(user_id),
            role: Set("owner".to_string()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        txn.commit().await?;
        if credits != 0 {
            Self::add_credits(db, org.id, credits, "grant", Some("signup")).await?;
        }
        Self::find_by_slug(db, slug).await
    }

    /// Add (or, with a negative amount, spend) credits, recording the transaction. Returns the new balance.
    ///
    /// # Errors
    /// On a database error.
    pub async fn add_credits(
        db: &DatabaseConnection,
        organization_id: i64,
        amount: i64,
        kind: &str,
        reference: Option<&str>,
    ) -> ModelResult<i64> {
        let txn = db.begin().await?;
        let row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE organizations SET credits_balance = credits_balance + $1, updated_at = now() \
                 WHERE id = $2 RETURNING credits_balance",
                [amount.into(), organization_id.into()],
            ))
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let balance: i64 = row.try_get("", "credits_balance")?;
        credit_transactions::ActiveModel {
            organization_id: Set(organization_id),
            amount: Set(amount),
            balance_after: Set(balance),
            kind: Set(kind.to_string()),
            reference: Set(reference.map(str::to_string)),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        txn.commit().await?;
        Ok(balance)
    }

    /// The membership role of `user_id`, if they belong to this organization.
    ///
    /// # Errors
    /// On a database error.
    pub async fn role_of(&self, db: &impl ConnectionTrait, user_id: i64) -> ModelResult<Option<String>> {
        Ok(memberships::Entity::find()
            .filter(memberships::Column::OrganizationId.eq(self.id))
            .filter(memberships::Column::UserId.eq(user_id))
            .one(db)
            .await?
            .map(|m| m.role))
    }

    /// The organizations `user_id` belongs to.
    ///
    /// # Errors
    /// On a database error.
    pub async fn for_user(db: &impl ConnectionTrait, user_id: i64) -> ModelResult<Vec<Self>> {
        let ids: Vec<i64> = memberships::Entity::find()
            .filter(memberships::Column::UserId.eq(user_id))
            .all(db)
            .await?
            .into_iter()
            .map(|m| m.organization_id)
            .collect();
        Ok(Entity::find()
            .filter(organizations::Column::Id.is_in(ids))
            .order_by_asc(organizations::Column::Slug)
            .all(db)
            .await?)
    }
}

/// Paths at the top of the site that an organization's slug (its URL, `visualci.com/<slug>`) mustn't take.
pub const RESERVED_SLUGS: &[&str] =
    &["account", "api", "assets", "auth", "billing", "cli", "docs", "mcp", "new", "settings", "status", "webhooks"];

/// Lowercase letters, digits and dashes, at most 60, and not a reserved path.
#[must_use]
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 60
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED_SLUGS.contains(&s)
}
