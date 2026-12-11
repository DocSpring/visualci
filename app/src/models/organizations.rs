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
    /// The diff threshold a new project starts with (`None`: unset, the default for each snapshot's kind), and the
    /// unchanged-PR comment.
    pub project_threshold: Option<f64>,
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

/// How many old slugs an organization keeps (each stays reserved for it, so renames are capped).
pub const MAX_PREVIOUS_SLUGS: i64 = 5;

/// Why a rename was refused when another organization has, or had, the slug.
pub const TAKEN: &str = "that slug is taken";

/// Paths an organization's slug can't take.
pub const RESERVED_SLUGS: &[&str] = &[
    "account",
    "api",
    "assets",
    "auth",
    "badge",
    "billing",
    "blog",
    "changelog",
    "claim",
    "cli",
    "device",
    "docs",
    "g",
    "github",
    "login",
    "logout",
    "mcp",
    "metrics",
    "new",
    "oauth",
    "pricing",
    "renders",
    "settings",
    "repositories",
    "staff",
    "status",
    "v1",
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
    let slug = slug_letters(name);
    if valid_slug(&slug) { slug } else { "me".to_string() }
}

/// The first slug to try for a new organization named `name`: [`slug_from`]'s letters even when they're a reserved
/// path, so a reserved login (`visualci`, `api`) takes the next number, as a taken one does, rather than becoming `me`
/// (11 Dec 2026: Codeberg's `visualci` bot got `/me`). `me` when nothing's left. Callers pass over invalid candidates.
#[must_use]
pub fn slug_base(name: &str) -> String {
    let slug = slug_letters(name);
    if slug.is_empty() { "me".to_string() } else { slug }
}

fn slug_letters(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(50).collect();
    slug.trim_end_matches('-').to_string()
}

impl Organization {
    /// A new user's own organization, named after them, with them as its admin and no projects yet (setting up the
    /// GitHub App makes them, sc-9027). The slug
    /// is their forge login's (else their email's local part), with `-2`, `-3`… when it's taken or reserved.
    ///
    /// # Errors
    /// On a database error, or when the first hundred slugs are taken.
    pub async fn create_personal(user: &crate::models::User) -> laravel::Result<Self> {
        let user_id = user.id;
        let login: Option<String> =
            laravel::db::query!("SELECT login FROM identities WHERE user_id = {user_id} ORDER BY id LIMIT 1")
                .scalar()
                .await?;
        let base = slug_base(login.as_deref().unwrap_or_else(|| user.email.split('@').next().unwrap_or("")));
        for n in 1..=100 {
            let slug = if n == 1 { base.clone() } else { format!("{base}-{n}") };
            if !valid_slug(&slug) || Self::slug_taken(&slug).await? {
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
        if !valid_slug(slug) {
            return Ok(None);
        }
        laravel::db::query!(
            "SELECT o.slug FROM previous_organization_slugs p JOIN organizations o ON o.id = p.organization_id \
             WHERE p.slug = {slug} AND NOT EXISTS (SELECT 1 FROM organizations c WHERE c.slug = {slug})"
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
        if !valid_slug(slug) {
            return Ok(Err(
                "slugs use lowercase letters, digits and dashes, and can't be a reserved word such as account or api"
                    .to_string(),
            ));
        }
        let id = self.id;
        let theirs: Option<i64> = laravel::db::query!(
            "SELECT 1::BIGINT WHERE EXISTS (SELECT 1 FROM organizations WHERE slug = {slug} AND id <> {id}) \
               OR EXISTS (SELECT 1 FROM previous_organization_slugs WHERE slug = {slug} AND organization_id <> {id})"
        )
        .scalar()
        .await?;
        if theirs.is_some() {
            return Ok(Err(TAKEN.to_string()));
        }
        let renamed = laravel::db::transaction(async |tx| {
            // The slug it has now, read under a lock: two renames at once each record the slug they really replaced
            let old: String = laravel::db::query!(tx, "SELECT slug FROM organizations WHERE id = {id} FOR UPDATE")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("the organization is gone"))?;
            if old == slug {
                return Ok(Ok(old));
            }
            let kept: Option<i64> = laravel::db::query!(
                tx,
                "SELECT count(*) FROM previous_organization_slugs WHERE organization_id = {id} AND slug <> {slug}"
            )
            .scalar()
            .await?;
            if kept.unwrap_or(0) >= MAX_PREVIOUS_SLUGS {
                return Ok(Err(format!(
                    "this organization has changed its slug {MAX_PREVIOUS_SLUGS} times, and each old slug stays \
                     reserved for it; contact support@visualci.com to change it again"
                )));
            }
            laravel::db::query!(
                tx,
                "DELETE FROM previous_organization_slugs WHERE slug = {slug} AND organization_id = {id}"
            )
            .delete()
            .await?;
            // A slug that became reserved since it was taken isn't kept: its path belongs to the app now
            if valid_slug(&old) {
                laravel::db::query!(
                    tx,
                    "INSERT INTO previous_organization_slugs (slug, organization_id) VALUES ({old}, {id})"
                )
                .insert()
                .await?;
            }
            laravel::db::query!(tx, "UPDATE organizations SET slug = {slug}, updated_at = now() WHERE id = {id}")
                .update()
                .await?;
            Ok(Ok(old))
        })
        .await;
        let old = match renamed {
            Ok(Ok(old)) => old,
            Ok(Err(refused)) => return Ok(Err(refused)),
            Err(e) if laravel::db::is_unique_violation(&e) => return Ok(Err(TAKEN.to_string())),
            Err(e) => return Err(e),
        };
        if old != slug {
            tracing::info!(organization_id = id, from = old, to = slug, "organization slug renamed");
        }
        Ok(Ok(Self::find_or_fail(id).await?))
    }
}
