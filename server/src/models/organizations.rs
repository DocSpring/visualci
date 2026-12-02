use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

pub use super::_entities::organizations::{self, ActiveModel, Entity, Model};
use super::_entities::{credit_transactions, memberships};

impl ActiveModelBehavior for ActiveModel {}

/// A slug from a GitHub login or an email address's local part: lowercase letters, digits and single dashes.
fn slug_from(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(50).collect();
    let slug = slug.trim_end_matches('-').to_string();
    if valid_slug(&slug) { slug } else { "me".to_string() }
}

/// Organizations a person may create in a day (their own at sign-up aside): each gets the Free allowance and may draw
/// on the open source pool, so making them by the hundred would multiply both.
pub const DAILY_CREATE_LIMIT: u64 = 5;
/// The longest organization name.
pub const MAX_NAME: usize = 100;

/// `Err(message)` when `user` may not create an organization named `name` now: the name is empty or too long, or they
/// have created [`DAILY_CREATE_LIMIT`] in the last 24 hours. Staff aren't limited.
///
/// # Errors
/// On a database error.
pub async fn may_create(
    db: &impl ConnectionTrait,
    user: &super::_entities::users::Model,
    name: &str,
) -> ModelResult<Result<(), String>> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Ok(Err(format!("an organization's name is 1 to {MAX_NAME} characters")));
    }
    if user.staff {
        return Ok(Ok(()));
    }
    let today = memberships::Entity::find()
        .filter(memberships::Column::UserId.eq(user.id))
        .filter(memberships::Column::Source.eq(super::memberships::CREATED))
        .filter(memberships::Column::CreatedAt.gt(chrono::Utc::now() - chrono::Duration::hours(24)))
        .count(db)
        .await?;
    // Their own organization, made at sign-up, doesn't count.
    let personal = u64::from(today > 0 && user.created_at > chrono::Utc::now() - chrono::Duration::hours(24));
    if today.saturating_sub(personal) >= DAILY_CREATE_LIMIT {
        return Ok(Err(format!(
            "you've created {DAILY_CREATE_LIMIT} organizations in the last 24 hours, the limit; try again tomorrow, or \
             ask support@visualci.com for more"
        )));
    }
    Ok(Ok(()))
}

impl Model {
    /// A new account's own organization (on Free, named after them) and a project in it, so someone who signs up from
    /// an MCP client can send a build straight away. The slug is their GitHub login (or email name), with `-2`, `-3`
    /// and so on when it's taken.
    ///
    /// # Errors
    /// On a database error, or when no free slug is found.
    pub async fn create_personal(
        db: &DatabaseConnection,
        user: &super::_entities::users::Model,
    ) -> ModelResult<(Self, super::projects::Model)> {
        let login = super::identities::login_of(db, user.id).await?;
        let base = slug_from(login.as_deref().unwrap_or_else(|| user.email.split('@').next().unwrap_or("")));
        for n in 1..=100 {
            let slug = if n == 1 { base.clone() } else { format!("{base}-{n}") };
            match Self::create_with_admin(db, &slug, &user.name, user.id).await {
                Ok(org) => {
                    let project = super::projects::Model::create(db, org.id, "default", "Default").await?;
                    return Ok((org, project));
                }
                Err(ModelError::EntityAlreadyExists) => {}
                Err(e) => return Err(e),
            }
        }
        Err(ModelError::Message("no free organization slug".into()))
    }

    /// # Errors
    /// `EntityNotFound` when there's no such organization.
    pub async fn find_by_slug(db: &impl ConnectionTrait, slug: &str) -> ModelResult<Self> {
        Entity::find().filter(organizations::Column::Slug.eq(slug)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// Create an organization with `user_id` as its admin, on the Free plan.
    ///
    /// # Errors
    /// `EntityAlreadyExists` when the slug is taken.
    pub async fn create_with_admin(db: &DatabaseConnection, slug: &str, name: &str, user_id: i64) -> ModelResult<Self> {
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
            role: Set(super::memberships::Role::Admin.as_str().to_string()),
            source: Set(super::memberships::CREATED.to_string()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        txn.commit().await?;
        Self::find_by_slug(db, slug).await
    }

    /// Add (or, with a negative amount, take away) pack credits, recording the transaction. Returns the new balance.
    /// Builds use `spend`, which takes from the month's allowance first.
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
    pub async fn role_of(
        &self,
        db: &impl ConnectionTrait,
        user_id: i64,
    ) -> ModelResult<Option<super::memberships::Role>> {
        Ok(memberships::Entity::find()
            .filter(memberships::Column::OrganizationId.eq(self.id))
            .filter(memberships::Column::UserId.eq(user_id))
            .one(db)
            .await?
            .map(|m| m.role()))
    }

    /// Everyone in the organization with their role, where it came from (`created`, `invite`, `staff`, or a forge
    /// such as `github`), and their forge identities, admins first. Their email addresses only `with_emails` (for
    /// admins and staff); everyone else sees names and logins.
    ///
    /// # Errors
    /// On a database error.
    pub async fn members_json(
        &self,
        db: &impl ConnectionTrait,
        with_emails: bool,
    ) -> ModelResult<Vec<serde_json::Value>> {
        let rows = memberships::Entity::find()
            .filter(memberships::Column::OrganizationId.eq(self.id))
            .find_also_related(super::_entities::users::Entity)
            .all(db)
            .await?;
        let ids: Vec<i64> = rows.iter().map(|(m, _)| m.user_id).collect();
        let identities = super::identities::for_users(db, &ids).await?;
        let mut members: Vec<(super::memberships::Role, serde_json::Value)> = rows
            .into_iter()
            .filter_map(|(m, u)| {
                let u = u?;
                let ids = identities.get(&u.id).map_or(&[][..], Vec::as_slice);
                Some((
                    m.role(),
                    serde_json::json!({
                        "id": u.pid, "name": u.name, "email": with_emails.then_some(u.email), "avatar_url": u.avatar_url,
                        "login": ids.first().map(|i| i.login.clone()),
                        "identities": super::identities::json(ids),
                        "role": m.role, "source": m.source,
                        "synced_at": m.synced_at.map(|d| d.to_rfc3339()),
                        "since": m.created_at.to_rfc3339(),
                    }),
                ))
            })
            .collect();
        members.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["name"].as_str().cmp(&b.1["name"].as_str())));
        Ok(members.into_iter().map(|(_, v)| v).collect())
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

/// Paths at the top of the site that an organization's slug (its URL, `app.visualci.com/<slug>`) mustn't take.
pub const RESERVED_SLUGS: &[&str] = &[
    "account", "api", "assets", "auth", "billing", "cli", "device", "docs", "g", "mcp", "new", "settings", "staff",
    "status", "visualci", "webhooks",
];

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
    /// Whether the organization can buy credit packs for builds past the allowance. Without them, builds stop
    /// until the month renews.
    pub credit_packs: bool,
    /// No allowance or limit at all: builds never stop for credits. Usage is still recorded.
    pub unlimited: bool,
}

pub const FREE: Plan =
    Plan { id: "free", name: "Free", price_cents: 0, included_credits: 25_000, credit_packs: false, unlimited: false };
pub const TEAM: Plan = Plan {
    id: "team",
    name: "Team",
    price_cents: 2_900,
    included_credits: 1_000_000,
    credit_packs: true,
    unlimited: false,
};
/// DocSpring's own organizations: unlimited, free, and never offered. Set with `cargo loco task org:set-plan`.
pub const STAFF: Plan =
    Plan { id: "staff", name: "Staff", price_cents: 0, included_credits: 0, credit_packs: false, unlimited: true };

/// The plan with this id (an organization's `plan` column). Anything unknown is Free.
#[must_use]
pub fn plan_by_id(id: &str) -> Plan {
    [TEAM, STAFF].into_iter().find(|p| p.id == id).unwrap_or(FREE)
}

/// Credits a month each organization gets for its open source projects (`projects.open_source`), on any plan: their
/// builds use this pool first, then the plan's allowance and packs like any other project.
pub const OPEN_SOURCE_POOL: i64 = 1_000_000;

/// Who a spend is for: the project, and whether it draws from the open source pool.
#[derive(Debug, Clone, Copy)]
pub struct Spender {
    pub project_id: i64,
    pub open_source: bool,
}

impl Spender {
    #[must_use]
    pub fn of(project: &super::_entities::projects::Model) -> Self {
        Self { project_id: project.id, open_source: super::projects::counts_as_open_source(project) }
    }
}

/// A prepaid credit pack, used after the month's allowance. Pack credits don't expire.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct CreditPack {
    pub credits: i64,
    pub price_cents: i64,
    /// An automatic reload buys a pack when the credits left (allowance and packs) fall below this.
    pub reload_below: i64,
}

pub const CREDIT_PACK: CreditPack = CreditPack { credits: 500_000, price_cents: 1_500, reload_below: 100_000 };
/// Most automatic reloads an organization can allow in a month.
pub const MAX_AUTO_RELOAD_PACKS: i32 = 50;

/// The plans anyone can choose (Staff isn't one of them).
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

/// The start of the current calendar month, UTC: when allowances renew. `VISUALCI_NOW` (RFC 3339) stands in for the
/// clock, for VisualCI's own screenshots of seeded data (`screenshots:seed`); it's never set in production.
#[must_use]
pub fn month_start() -> chrono::DateTime<chrono::Utc> {
    use chrono::{Datelike, TimeZone};
    let now = std::env::var("VISUALCI_NOW")
        .ok()
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok())
        .map_or_else(chrono::Utc::now, |t| t.with_timezone(&chrono::Utc));
    chrono::Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0).single().unwrap_or(now)
}

impl Model {
    #[must_use]
    pub fn plan(&self) -> Plan {
        plan_by_id(&self.plan)
    }

    /// Credits used since the start of this month.
    ///
    /// # Errors
    /// On a database error.
    pub async fn credits_this_month(&self, db: &impl ConnectionTrait) -> ModelResult<i64> {
        used_this_month(db, self.id).await
    }

    /// Credits left: what's left of this month's allowance, plus pack credits.
    ///
    /// # Errors
    /// On a database error.
    pub async fn credits_left(&self, db: &impl ConnectionTrait) -> ModelResult<i64> {
        let used = self.credits_this_month(db).await?;
        if self.plan().unlimited {
            return Ok(i64::MAX);
        }
        Ok((self.plan().included_credits - used).max(0) + self.credits_balance.max(0))
    }

    /// Automatic reloads (pack purchases) this month.
    ///
    /// # Errors
    /// On a database error.
    pub async fn reloads_this_month(&self, db: &impl ConnectionTrait) -> ModelResult<i64> {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT COUNT(*)::BIGINT AS n FROM credit_transactions \
                 WHERE organization_id = $1 AND kind = 'purchase' AND reference LIKE 'auto-reload%' AND created_at >= $2",
                [self.id.into(), month_start().into()],
            ))
            .await?;
        Ok(match row {
            Some(r) => r.try_get("", "n")?,
            None => 0,
        })
    }

    /// The plan, this month's credits, pack credits and what things cost, as the web app and the MCP server show them.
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
            "pack_credits": self.credits_balance.max(0),
            "credit_pack": CREDIT_PACK,
            "auto_reload_packs": self.auto_reload_packs,
            "reloads_this_month": self.reloads_this_month(db).await?,
            "rates": credit_rates(),
            "renews_at": renews_at,
            "out_of_credits": !plan.unlimited && used >= plan.included_credits && self.credits_balance <= 0,
            "unlimited": plan.unlimited,
            "billing_problem": self.billing_problem,
            // The open source pool: shown when the organization has open source projects or used the pool this month.
            "open_source": {
                "pool": OPEN_SOURCE_POOL,
                "used": pool_used_this_month(db, self.id).await?,
                "projects": super::projects::Model::open_source_count(db, self.id).await?,
            },
            "reloads_paused": self.reloads_paused_at.is_some(),
        }))
    }

    /// Why this organization's builds can't be compared now, for an agent to act on: `None` while it has credits.
    /// `spender` is the project asking (an open source one still has the pool); `None` asks about the plan's
    /// credits. `app_url` is the web app's, for the billing link. The `message` is one plain line an agent can pass
    /// on to its person as it is.
    ///
    /// # Errors
    /// On a database error.
    pub async fn blocked(
        &self,
        db: &impl ConnectionTrait,
        app_url: &str,
        spender: Option<Spender>,
    ) -> ModelResult<Option<serde_json::Value>> {
        let out = match spender {
            Some(s) => self.out_of_credits_for(db, s).await?,
            None => self.out_of_credits(db).await?,
        };
        if !out {
            return Ok(None);
        }
        let plan = self.plan();
        let used = self.credits_this_month(db).await?;
        let billing = format!("{}/{}/billing", app_url.trim_end_matches('/'), self.slug);
        let renews_at = month_start().checked_add_months(chrono::Months::new(1));
        let renews = renews_at.map_or_else(String::new, |d| d.format("%-d %B %Y").to_string());
        let fix = |action: &str, label: &str| serde_json::json!({ "action": action, "label": label, "url": billing });
        let (fixes, what) = if plan.credit_packs {
            // Automatic packs need a card; they pause after a declined payment, and stop at the monthly limit.
            let auto = if self.stripe_customer_id.is_none() || self.auto_reload_packs == 0 {
                fix("turn_on_auto_buy", "Turn on automatic packs, with a card")
            } else if self.reloads_paused_at.is_some() {
                fix("resume_auto_buy", "Update the card and resume automatic packs")
            } else {
                fix("raise_auto_buy_limit", "Raise the monthly limit on automatic packs")
            };
            (vec![fix("buy_pack", "Buy a credit pack"), auto], "buy a credit pack or turn on automatic packs")
        } else {
            (vec![fix("upgrade", "Upgrade to Team")], "upgrade to Team")
        };
        let message = format!(
            "{} is out of VisualCI credits until {renews}: it has used all {} credits on the {} plan, so builds aren't \
             compared. An admin can {what} at {billing}",
            self.name,
            thousands(plan.included_credits),
            plan.name,
        );
        Ok(Some(serde_json::json!({
            "reason": "out_of_credits",
            "plan": plan.name,
            "credits_used": used,
            "credits_limit": plan.included_credits,
            "pack_credits": self.credits_balance.max(0),
            "renews_at": renews_at.map(|d| d.to_rfc3339()),
            "fixes": fixes,
            "billing_url": billing,
            "message": message,
        })))
    }

    /// Whether a project's next build has nothing to spend: an open source project still has the pool while it lasts.
    ///
    /// # Errors
    /// On a database error.
    pub async fn out_of_credits_for(&self, db: &impl ConnectionTrait, spender: Spender) -> ModelResult<bool> {
        if spender.open_source && pool_used_this_month(db, self.id).await? < OPEN_SOURCE_POOL {
            return Ok(false);
        }
        self.out_of_credits(db).await
    }

    /// This month's credits per project, with how much came from the open source pool, for the Usage tab.
    ///
    /// # Errors
    /// On a database error.
    pub async fn usage_by_project(&self, db: &impl ConnectionTrait) -> ModelResult<Vec<serde_json::Value>> {
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT p.slug, p.name, (p.open_source AND p.public AND NOT p.open_source_withdrawn) AS open_source, \
                   COALESCE(-SUM(t.amount), 0)::BIGINT AS credits, COALESCE(SUM(t.open_source_credits), 0)::BIGINT AS pool \
                 FROM projects p LEFT JOIN credit_transactions t ON t.project_id = p.id AND t.created_at >= $2 \
                   AND t.kind IN ('build', 'render', 'gallery') \
                 WHERE p.organization_id = $1 GROUP BY p.id ORDER BY credits DESC, p.slug",
                [self.id.into(), month_start().into()],
            ))
            .await?;
        rows.iter()
            .map(|r| {
                Ok(serde_json::json!({
                    "project": r.try_get::<String>("", "slug")?,
                    "name": r.try_get::<String>("", "name")?,
                    "open_source": r.try_get::<bool>("", "open_source")?,
                    "credits": r.try_get::<i64>("", "credits")?,
                    "open_source_credits": r.try_get::<i64>("", "pool")?,
                }))
            })
            .collect()
    }

    /// Whether this month's allowance and every pack credit are used up: new builds stop until the month renews or
    /// someone buys a pack.
    ///
    /// # Errors
    /// On a database error.
    pub async fn out_of_credits(&self, db: &impl ConnectionTrait) -> ModelResult<bool> {
        if self.plan().unlimited {
            return Ok(false);
        }
        Ok(self.credits_balance <= 0 && self.credits_this_month(db).await? >= self.plan().included_credits)
    }

    /// Spend credits: from this month's allowance first, then from pack credits (which can go below zero by one
    /// build's worth). Records one transaction for the whole amount.
    ///
    /// # Errors
    /// On a database error.
    pub async fn spend(
        db: &DatabaseConnection,
        organization_id: i64,
        credits: i64,
        kind: &str,
        reference: Option<&str>,
        spender: Option<Spender>,
    ) -> ModelResult<()> {
        let txn = db.begin().await?;
        let row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT plan FROM organizations WHERE id = $1 FOR UPDATE",
                [organization_id.into()],
            ))
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let plan: String = row.try_get("", "plan")?;
        let plan = plan_by_id(&plan);
        // An open source project's credits come from the pool first; what the pool can't cover goes to the plan.
        let from_pool = match spender {
            Some(s) if s.open_source && credits > 0 => {
                (OPEN_SOURCE_POOL - pool_used_this_month(&txn, organization_id).await?).clamp(0, credits)
            }
            _ => 0,
        };
        let for_plan = credits - from_pool;
        // Unlimited plans never touch pack credits; the transaction still records what was used.
        let from_packs = if plan.unlimited {
            0
        } else {
            let allowance_left = (plan.included_credits - used_this_month(&txn, organization_id).await?).max(0);
            (for_plan - allowance_left).clamp(0, for_plan.max(0))
        };
        let row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE organizations SET credits_balance = credits_balance - $1, updated_at = now() \
                 WHERE id = $2 RETURNING credits_balance",
                [from_packs.into(), organization_id.into()],
            ))
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let balance: i64 = row.try_get("", "credits_balance")?;
        credit_transactions::ActiveModel {
            organization_id: Set(organization_id),
            amount: Set(-credits),
            balance_after: Set(balance),
            kind: Set(kind.to_string()),
            reference: Set(reference.map(str::to_string)),
            project_id: Set(spender.map(|s| s.project_id)),
            open_source_credits: Set(from_pool),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        txn.commit().await?;
        Ok(())
    }

    /// Add a paid pack's credits once: a repeated webhook or retry with the same reference adds nothing. Returns
    /// whether it added them.
    ///
    /// # Errors
    /// On a database error.
    pub async fn add_purchased_credits(
        db: &DatabaseConnection,
        organization_id: i64,
        credits: i64,
        reference: &str,
    ) -> ModelResult<bool> {
        let seen = credit_transactions::Entity::find()
            .filter(credit_transactions::Column::OrganizationId.eq(organization_id))
            .filter(credit_transactions::Column::Kind.eq("purchase"))
            .filter(credit_transactions::Column::Reference.eq(reference))
            .one(db)
            .await?
            .is_some();
        if seen {
            return Ok(false);
        }
        // Two callers that both checked before either inserted (the reload and its `invoice.paid` webhook): the
        // unique index (`credit_transactions_purchase_once`) refuses the second, and its transaction adds nothing.
        match Self::add_credits(db, organization_id, credits, "purchase", Some(reference)).await {
            Ok(_) => Ok(true),
            Err(e) if e.to_string().contains("credit_transactions_purchase_once") => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// Credits used since the start of this month: builds and renders.
/// Credits the organization's open source projects took from the pool this month.
async fn pool_used_this_month(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<i64> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT COALESCE(SUM(open_source_credits), 0)::BIGINT AS used FROM credit_transactions \
             WHERE organization_id = $1 AND created_at >= $2",
            [organization_id.into(), month_start().into()],
        ))
        .await?;
    Ok(match row {
        Some(r) => r.try_get("", "used")?,
        None => 0,
    })
}

/// The plan's credits used this month: everything open source projects didn't take from their pool.
async fn used_this_month(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<i64> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT COALESCE(-SUM(amount) - SUM(open_source_credits), 0)::BIGINT AS used FROM credit_transactions \
             WHERE organization_id = $1 AND kind IN ('build', 'render', 'gallery') AND created_at >= $2",
            [organization_id.into(), month_start().into()],
        ))
        .await?;
    Ok(match row {
        Some(r) => r.try_get("", "used")?,
        None => 0,
    })
}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such organization.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }
}

/// 1000000 as "1,000,000".
#[must_use]
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod personal_tests {
    use super::slug_from;

    #[test]
    fn personal_slugs_come_from_logins() {
        assert_eq!(slug_from("ndbroadbent"), "ndbroadbent");
        assert_eq!(slug_from("Ada.Lovelace_99"), "ada-lovelace-99");
        assert_eq!(slug_from("--x--"), "x");
        assert_eq!(slug_from("api"), "me", "a reserved word");
        assert_eq!(slug_from("___"), "me");
        assert_eq!(slug_from(&"a".repeat(80)).len(), 50);
    }
}
