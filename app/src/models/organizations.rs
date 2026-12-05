use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `organizations`.
#[model(table = "organizations")]
pub struct Organization {
    pub id: i64,
    pub pid: Uuid,
    pub slug: String,
    pub name: String,
    #[default]
    pub credits_balance: i64,
    pub stripe_customer_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[default]
    pub plan: String,
    pub stripe_subscription_id: Option<String>,
    #[default]
    pub auto_reload_packs: i32,
    pub reload_started_at: Option<Timestamp>,
    pub billing_problem: Option<String>,
    pub reloads_paused_at: Option<Timestamp>,
    pub billing_email: Option<String>,
    pub stripe_event_at: Option<Timestamp>,
    /// An admin's choice to show or hide the setup checklist; `None` shows it until it's complete.
    pub setup_shown: Option<bool>,
    /// The diff threshold and the unchanged-PR comment a new project starts with.
    #[default]
    pub project_threshold: f64,
    #[default]
    pub project_comment_when_unchanged: bool,
    /// Team's subscription billing day, as Stripe's `billing_cycle_anchor`: its monthly credits renew a whole number of
    /// months after it ([`crate::domain::credits::period_at`]). `None` on Free and on a Team set by hand (calendar
    /// months).
    pub allowance_anchor: Option<Timestamp>,
    /// When a Team subscription set to cancel ends: its last period runs to here, and no new one starts
    /// ([`crate::domain::credits::period`]). `None` unless Stripe says the subscription is cancelling.
    pub team_ends_at: Option<Timestamp>,
}

/// Paths an organization's slug can't take.
pub const RESERVED_SLUGS: &[&str] = &[
    "account",
    "api",
    "assets",
    "auth",
    "billing",
    "cli",
    "device",
    "docs",
    "g",
    "github",
    "mcp",
    "new",
    "settings",
    "repositories",
    "staff",
    "status",
    "visualci",
    "webhooks",
];

/// Lowercase letters, digits and dashes, at most 60, and not a reserved path.
#[must_use]
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 60
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED_SLUGS.contains(&s)
}

/// A slug from a name: lowercase letters and digits, other runs as one dash, at most 50; `me` when nothing's left.
#[must_use]
pub fn slug_from(name: &str) -> String {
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

impl Organization {
    /// A new user's own organization, named after them, with them as its admin and no projects yet (setting up the
    /// GitHub App makes them, sc-9027). The slug
    /// is their forge login's (else their email's local part), with `-2`, `-3`… when it's taken.
    ///
    /// # Errors
    /// On a database error, or when the first hundred slugs are taken.
    pub async fn create_personal(user: &crate::models::User) -> laravel::Result<Self> {
        let user_id = user.id;
        let login: Option<String> =
            laravel::db::query!("SELECT login FROM identities WHERE user_id = {user_id} ORDER BY id LIMIT 1")
                .scalar()
                .await?;
        let base = slug_from(login.as_deref().unwrap_or_else(|| user.email.split('@').next().unwrap_or("")));
        for n in 1..=100 {
            let slug = if n == 1 { base.clone() } else { format!("{base}-{n}") };
            if Self::slug_taken(&slug).await? {
                continue;
            }
            let name = user.name.clone();
            let made = laravel::db::transaction(async |_| {
                let org = laravel::model::create!(Self {
                    pid: laravel::str::uuid7(),
                    slug: slug.as_str(),
                    name: name.as_str()
                })
                .await?;
                laravel::model::create!(crate::models::Membership {
                    organization_id: org.id,
                    user_id: user_id,
                    role: "admin",
                    source: "created",
                })
                .await?;
                let org_id = org.id;
                laravel::db::query!("UPDATE users SET personal_organization_id = {org_id} WHERE id = {user_id}")
                    .update()
                    .await?;
                Ok(org)
            })
            .await;
            // Another sign-up took the slug between the check and the insert: try the next one.
            match made {
                Ok(made) => return Ok(made),
                Err(e) if laravel::db::is_unique_violation(&e) => {}
                Err(e) => return Err(e),
            }
        }
        Err(laravel::Error::msg("no free organization slug"))
    }
    /// The organization with this slug, or the one that had it before a rename (`previous_organization_slugs`): an
    /// old project name (`old/project`) and an old address keep reaching it.
    ///
    /// # Errors
    /// On a database error.
    pub async fn by_slug(slug: &str) -> laravel::Result<Option<Self>> {
        if let Some(org) = Self::query().filter(Self::slug.eq(slug)).first().await? {
            return Ok(Some(org));
        }
        let id: Option<i64> =
            laravel::db::query!("SELECT organization_id FROM previous_organization_slugs WHERE slug = {slug}")
                .scalar()
                .await?;
        match id {
            Some(id) => Self::find(id).await,
            None => Ok(None),
        }
    }

    /// The slug an organization has now, when `slug` is one it had before: where an old address redirects.
    ///
    /// # Errors
    /// On a database error.
    pub async fn renamed_from(slug: &str) -> laravel::Result<Option<String>> {
        laravel::db::query!(
            "SELECT o.slug FROM previous_organization_slugs p JOIN organizations o ON o.id = p.organization_id \
             WHERE p.slug = {slug}"
        )
        .scalar()
        .await
    }

    /// Whether an organization has the slug, or had it before a rename (an old slug keeps redirecting, so nobody else
    /// may take it).
    ///
    /// # Errors
    /// On a database error.
    pub async fn slug_taken(slug: &str) -> laravel::Result<bool> {
        let found: Option<i64> = laravel::db::query!(
            "SELECT 1::BIGINT WHERE EXISTS (SELECT 1 FROM organizations WHERE slug = {slug}) \
               OR EXISTS (SELECT 1 FROM previous_organization_slugs WHERE slug = {slug})"
        )
        .scalar()
        .await?;
        Ok(found.is_some())
    }

    /// Rename the organization's slug. The old one is kept in `previous_organization_slugs`, so its addresses,
    /// project names and gallery URLs keep working; renaming back to a slug it had before takes that one out.
    /// `Ok(Err(message))` when the slug isn't valid or another organization has it (or had it).
    ///
    /// # Errors
    /// On a database error.
    pub async fn rename_slug(&self, slug: &str) -> laravel::Result<Result<Self, String>> {
        if slug == self.slug {
            return Ok(Ok(self.clone()));
        }
        if !valid_slug(slug) {
            return Ok(Err(
                "slugs use lowercase letters, digits and dashes, and can't be a reserved word such as account or api"
                    .to_string(),
            ));
        }
        let (id, old) = (self.id, self.slug.clone());
        let theirs: Option<i64> = laravel::db::query!(
            "SELECT 1::BIGINT WHERE EXISTS (SELECT 1 FROM organizations WHERE slug = {slug} AND id <> {id}) \
               OR EXISTS (SELECT 1 FROM previous_organization_slugs WHERE slug = {slug} AND organization_id <> {id})"
        )
        .scalar()
        .await?;
        if theirs.is_some() {
            return Ok(Err("that slug is taken".to_string()));
        }
        let renamed = laravel::db::transaction(async |tx| {
            laravel::db::query!(
                tx,
                "DELETE FROM previous_organization_slugs WHERE slug = {slug} AND organization_id = {id}"
            )
            .delete()
            .await?;
            laravel::db::query!(
                tx,
                "INSERT INTO previous_organization_slugs (slug, organization_id) VALUES ({old}, {id}) \
                 ON CONFLICT (slug) DO NOTHING"
            )
            .insert()
            .await?;
            laravel::db::query!(tx, "UPDATE organizations SET slug = {slug}, updated_at = now() WHERE id = {id}")
                .update()
                .await?;
            Ok(())
        })
        .await;
        match renamed {
            Ok(()) => {}
            Err(e) if laravel::db::is_unique_violation(&e) => return Ok(Err("that slug is taken".to_string())),
            Err(e) => return Err(e),
        }
        tracing::info!(organization_id = id, from = old, to = slug, "organization slug renamed");
        Ok(Ok(Self::find_or_fail(id).await?))
    }
}
