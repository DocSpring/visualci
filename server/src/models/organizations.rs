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

    /// Create an organization owned by `user_id`, on the Free plan.
    ///
    /// # Errors
    /// `EntityAlreadyExists` when the slug is taken.
    pub async fn create_with_owner(db: &DatabaseConnection, slug: &str, name: &str, user_id: i64) -> ModelResult<Self> {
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

/// A plan. Builds use credits (`builds::Usage`): 1 per snapshot checked, 5 per text diff, 10 per image diff and 20 per
/// PDF page drawn. Free is generous for a small project; a large suite outgrows it from its snapshot checks alone,
/// even once its baselines have settled.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Plan {
    pub id: &'static str,
    pub name: &'static str,
    /// US cents per month.
    pub price_cents: i64,
    /// Credits included each calendar month (UTC).
    pub included_credits: i64,
    /// What credits past the allowance cost, in US cents per 100,000; `None` stops builds instead.
    pub overage_cents_per_100k: Option<i64>,
}

pub const FREE: Plan =
    Plan { id: "free", name: "Free", price_cents: 0, included_credits: 25_000, overage_cents_per_100k: None };
pub const TEAM: Plan = Plan {
    id: "team",
    name: "Team",
    price_cents: 2_900,
    included_credits: 1_000_000,
    overage_cents_per_100k: Some(200),
};
pub const PLANS: &[Plan] = &[FREE, TEAM];

/// What each thing costs in credits, for the billing page and the MCP server.
#[must_use]
pub fn credit_rates() -> serde_json::Value {
    use super::builds::{
        CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK, CREDITS_PER_TEXT_DIFF,
    };
    serde_json::json!({
        "snapshot_check": CREDITS_PER_SNAPSHOT_CHECK,
        "text_diff": CREDITS_PER_TEXT_DIFF,
        "image_diff": CREDITS_PER_IMAGE_DIFF,
        "rendered_page": CREDITS_PER_RENDERED_PAGE,
    })
}

/// The start of the current calendar month, UTC: when allowances renew.
#[must_use]
pub fn month_start() -> chrono::DateTime<chrono::Utc> {
    use chrono::{Datelike, TimeZone};
    let now = chrono::Utc::now();
    chrono::Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0).single().unwrap_or(now)
}

impl Model {
    #[must_use]
    pub fn plan(&self) -> Plan {
        if self.plan == TEAM.id { TEAM } else { FREE }
    }

    /// Credits used since the start of this month.
    ///
    /// # Errors
    /// On a database error.
    pub async fn credits_this_month(&self, db: &impl ConnectionTrait) -> ModelResult<i64> {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT COALESCE(-SUM(amount), 0)::BIGINT AS used FROM credit_transactions \
                 WHERE organization_id = $1 AND kind IN ('build', 'render') AND created_at >= $2",
                [self.id.into(), month_start().into()],
            ))
            .await?;
        Ok(match row {
            Some(r) => r.try_get("", "used")?,
            None => 0,
        })
    }

    /// The plan, this month's credits and what things cost, as the web app and the MCP server show them.
    ///
    /// # Errors
    /// On a database error.
    pub async fn usage(&self, db: &impl ConnectionTrait) -> ModelResult<serde_json::Value> {
        let plan = self.plan();
        let used = self.credits_this_month(db).await?;
        let renews_at = month_start().checked_add_months(chrono::Months::new(1)).map(|d| d.to_rfc3339());
        Ok(serde_json::json!({
            "plan": plan,
            "credits_this_month": used,
            "included_credits": plan.included_credits,
            "rates": credit_rates(),
            "renews_at": renews_at,
            "over_allowance": plan.overage_cents_per_100k.is_none() && used >= plan.included_credits,
        }))
    }

    /// On the Free plan, whether this month's credits are used up: new builds stop until the month renews.
    ///
    /// # Errors
    /// On a database error.
    pub async fn allowance_used_up(&self, db: &impl ConnectionTrait) -> ModelResult<bool> {
        let plan = self.plan();
        Ok(plan.overage_cents_per_100k.is_none() && self.credits_this_month(db).await? >= plan.included_credits)
    }
}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such organization.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }
}
