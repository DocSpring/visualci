//! Creating an organization (sc-8900, the auth side), ported from today's server: the person who creates it is its
//! admin. At most five a day for anyone but staff (their own organization, made at sign-up, doesn't count).

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Role;
use crate::models::valid_slug;
use crate::models::{Build, Organization, User};

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs", create);
    route.get("/api/ui/orgs/{org}", show);
    route.patch("/api/ui/orgs/{org}", update);
    route.get("/api/ui/org-exists/{slug}", exists);
}

/// Organizations someone may create in a day.
pub const DAILY_CREATE_LIMIT: i64 = 5;
/// An organization's name, in characters.
pub const MAX_NAME: usize = 100;

/// `Err(message)` when `user` may not create an organization named `name` now.
///
/// # Errors
/// On a database error.
pub async fn may_create(user: &User, name: &str) -> laravel::Result<Result<(), String>> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Ok(Err(format!("an organization's name is 1 to {MAX_NAME} characters")));
    }
    if user.staff {
        return Ok(Ok(()));
    }
    let user_id = user.id;
    let row = db::query!(
        "SELECT (SELECT count(*) FROM memberships WHERE user_id = {user_id} AND source = 'created' \
                   AND created_at > now() - interval '24 hours') AS today, \
                (created_at > now() - interval '24 hours') AS new_account \
         FROM users WHERE id = {user_id}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(401))?;
    let today: i64 = row.try_get("today")?;
    // Their own organization, made at sign-up, doesn't count.
    let personal = i64::from(today > 0 && row.try_get::<bool>("new_account")?);
    if today - personal >= DAILY_CREATE_LIMIT {
        return Ok(Err(format!(
            "you've created {DAILY_CREATE_LIMIT} organizations in the last 24 hours, the limit; try again tomorrow, or \
             ask support@visualci.com for more"
        )));
    }
    Ok(Ok(()))
}

#[laravel::input]
#[validate(authenticated)]
pub struct CreateInput {
    #[validate(required, max_length(60))]
    slug: String,
    #[validate(required)]
    name: String,
}

/// `POST /api/ui/orgs`: a new organization with the person as its admin.
pub async fn create(
    Authenticated(user): Authenticated<User>,
    Valid(p): Valid<CreateInput>,
) -> laravel::Result<Json<Value>> {
    let slug = create_org(&user, &p.slug, &p.name).await?;
    Ok(Json(json!({ "slug": slug })))
}

/// A new organization with `user` as its admin; returns its slug. Errors: 422 for a slug or name it refuses or over
/// the daily limit, 409 for a slug that's taken.
///
/// # Errors
/// Those, and database errors.
pub async fn create_org(user: &User, slug: &str, name: &str) -> laravel::Result<String> {
    let p = CreateInput { slug: slug.to_string(), name: name.to_string() };
    if !valid_slug(&p.slug) {
        return Err(laravel::abort_with(
            422,
            "slugs use lowercase letters, digits and dashes, and can't be a reserved word such as account or api",
        ));
    }
    if let Err(e) = may_create(user, &p.name).await? {
        return Err(laravel::abort_with(422, e));
    }
    // A slug another organization had before still redirects to it
    if Organization::slug_taken(&p.slug).await? {
        return Err(laravel::abort_with(409, "that slug is taken"));
    }
    let (slug, name, user_id) = (p.slug, p.name.trim().to_string(), user.id);
    let created = db::transaction(async |tx| {
        let org: Option<i64> = db::query!(
            tx,
            // Its new projects start with the defaults for each snapshot's kind (no threshold of its own)
            "INSERT INTO organizations (pid, slug, name, project_threshold, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {name}, NULL, now(), now()) ON CONFLICT (slug) DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        if let Some(org) = org {
            db::query!(
                tx,
                "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
                 VALUES ({org}, {user_id}, 'admin', 'created', now(), now())"
            )
            .insert()
            .await?;
        }
        Ok(org)
    })
    .await?;
    if created.is_none() {
        return Err(laravel::abort_with(409, "that slug is taken"));
    }
    Ok(slug)
}

/// `GET /api/ui/org-exists/{slug}`: whether an organization has the slug, for the new-organization form.
pub async fn exists(Params(slug): Params<String>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "exists": Organization::slug_taken(&slug).await? })))
}

/// A build as the organization's page lists it: its project's newest.
fn build_summary(b: &Build) -> Value {
    json!({
        "number": b.number, "name": b.name, "branch": b.branch, "commit_sha": b.commit_sha, "pr_number": b.pr_number,
        "queued_pr": crate::domain::merge_queue::queued_pr(&b.branch), "mode": b.mode, "environment": b.environment,
        "environment_info": crate::domain::builds::environment_info_for(b, true),
        "state": b.state, "review_state": b.review_state, "conclusion": b.conclusion, "error_code": b.error_code,
        "stats": crate::domain::builds::stats(b), "created_at": b.created_at.to_string(),
    })
}

/// This month's credits per project, with how much came from the open source pool, for the Usage tab. A deleted
/// project stays listed (`deleted`) while it has credits this month: what it used still counts.
async fn usage_by_project(org_id: i64) -> laravel::Result<Vec<Value>> {
    let since = crate::domain::credits::period(org_id).await?.start;
    let rows = db::query!(
        "SELECT p.slug, p.name, (p.open_source AND p.public AND NOT p.open_source_withdrawn) AS open_source, \
           p.deleted_at IS NOT NULL AS deleted, \
           COALESCE(-SUM(t.amount), 0)::bigint AS credits, COALESCE(SUM(t.open_source_credits), 0)::bigint AS pool \
         FROM projects p LEFT JOIN credit_transactions t ON t.project_id = p.id AND t.created_at >= {since} \
           AND t.kind IN ('build', 'render', 'gallery') \
         WHERE p.organization_id = {org_id} GROUP BY p.id \
         HAVING p.deleted_at IS NULL OR COUNT(t.id) > 0 ORDER BY credits DESC, p.slug, p.id"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "project": r.try_get::<String>("slug")?, "name": r.try_get::<String>("name")?,
                "open_source": r.try_get::<bool>("open_source")?, "deleted": r.try_get::<bool>("deleted")?,
                "credits": r.try_get::<i64>("credits")?,
                "open_source_credits": r.try_get::<i64>("pool")?,
            }))
        })
        .collect()
}

/// `GET /api/ui/orgs/{org}`: the organization's page for a member: its projects with their newest build, the last 50
/// charges, this month's usage (in all and by project), its members, and for admins its billing email and pending
/// invitations; for its settings page, whether it's the person's own (made at sign-up) and where their access comes from, the settings new projects
/// start with and its GitHub App installations. Self-managed GitLab is off until sc-8634, so its section is empty and hidden.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _, role) = super::invitations::org_role(&user, &org).await?;
    let org = Organization::find_or_fail(org_id).await?;
    let admin = role == Role::Admin;
    let projects: Vec<(i64, String, String)> = db::query!(
        "SELECT id, slug, name FROM projects WHERE organization_id = {org_id} AND deleted_at IS NULL ORDER BY slug"
    )
    .select()
    .await?
    .iter()
    .map(|r| Ok((r.try_get("id")?, r.try_get("slug")?, r.try_get("name")?)))
    .collect::<laravel::Result<_>>()?;
    let mut list = Vec::new();
    for (id, slug, name) in projects {
        let last = crate::domain::builds::recent(id, None, false, 1).await?;
        list.push(json!({ "slug": slug, "name": name, "last_build": last.first().map(build_summary) }));
    }
    let history: Vec<Value> = db::query!(
        "SELECT -amount AS credits, kind, reference, \
           to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at FROM credit_transactions \
         WHERE organization_id = {org_id} AND kind IN ('build', 'render', 'gallery') ORDER BY id DESC LIMIT 50"
    )
    .select()
    .await?
    .iter()
    .map(|r| {
        Ok(json!({
            "credits": r.try_get::<i64>("credits")?, "kind": r.try_get::<String>("kind")?,
            "reference": r.try_get::<Option<String>>("reference")?,
            "created_at": r.try_get::<String>("created_at")?,
        }))
    })
    .collect::<laravel::Result<_>>()?;
    let invitations = if admin { super::invitations::pending(org_id).await? } else { Vec::new() };
    let user_id = user.id;
    let mine = db::query!(
        "SELECT u.personal_organization_id IS NOT DISTINCT FROM {org_id} AS personal, m.source FROM users u \
         JOIN memberships m ON m.user_id = u.id AND m.organization_id = {org_id} WHERE u.id = {user_id}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    Ok(Json(json!({
        "slug": org.slug, "name": org.name, "role": role.as_str(),
        "usage": crate::domain::credits::usage(&org).await?,
        "subscribed": org.stripe_subscription_id.is_some(),
        "billing_email": if admin { org.billing_email.clone() } else { None },
        "projects": list, "history": history, "usage_by_project": usage_by_project(org_id).await?,
        "members": super::invitations::members_json(org_id, admin).await?, "invitations": invitations,
        "setup": super::setup::state(org_id, Some(user.pid)).await?,
        "personal": mine.try_get::<bool>("personal")?,
        "source": mine.try_get::<String>("source")?,
        "project_defaults": {
            "threshold": org.project_threshold, "comment_when_unchanged": org.project_comment_when_unchanged,
        },
        "github_installations": installations(org_id).await?,
        "gitlab_instances": crate::forge::instances::json_for(org_id).await?, "gitlab_instances_enabled": true,
    })))
}

/// The GitHub App's installations set up for an organization, for its settings page: the account, whether it's a
/// person's or a GitHub organization's, and how many repositories its projects link through it.
async fn installations(org_id: i64) -> laravel::Result<Vec<Value>> {
    let rows = db::query!(
        "SELECT g.installation_id, g.account_login, g.account_type, g.suspended_at IS NOT NULL AS suspended, \
           (SELECT count(DISTINCT p.repository_id) FROM projects p \
            WHERE p.organization_id = {org_id} AND p.forge_installation = g.installation_id)::bigint AS repositories \
         FROM github_installations g WHERE g.organization_id = {org_id} AND g.deleted_at IS NULL \
         ORDER BY lower(g.account_login)"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(json!({
                "installation_id": r.try_get::<String>("installation_id")?,
                "account_login": r.try_get::<String>("account_login")?,
                "account_type": r.try_get::<String>("account_type")?,
                "suspended": r.try_get::<bool>("suspended")?,
                "repositories": r.try_get::<i64>("repositories")?,
            }))
        })
        .collect()
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateInput {
    /// The organization's display name.
    name: Option<String>,
    /// A new slug (admins). The old one keeps working: pages and galleries redirect to the new one, and the API,
    /// MCP and CLI accept project names with either.
    slug: Option<String>,
    /// The diff threshold a new project starts with, 0 to 1.
    project_threshold: Option<f64>,
    /// `true`: new projects start with the defaults for each snapshot's kind (0.05 with anti-aliasing ignored for a
    /// screenshot, exact for a PDF) in place of a threshold. Taken before `project_threshold`.
    project_default_diff_options: Option<bool>,
    /// Whether a new project comments on pull requests whose builds are unchanged.
    project_comment_when_unchanged: Option<bool>,
}

/// Rename an organization's slug. Its gallery URLs under both the old and the new slug are purged afterwards: the
/// old ones redirect from now on, and the new ones may hold a redirect cached from an earlier rename the other way.
/// 422 for a slug it refuses, 409 for one that's taken.
///
/// # Errors
/// Those, and database errors.
pub async fn rename(org_id: i64, slug: &str) -> laravel::Result<Organization> {
    let org = Organization::find_or_fail(org_id).await?;
    let old = org.slug.clone();
    let renamed = match org.rename_slug(slug).await? {
        Ok(renamed) => renamed,
        Err(e) if e == crate::models::TAKEN => return Err(laravel::abort_with(409, e)),
        Err(e) => return Err(laravel::abort_with(422, e)),
    };
    if renamed.slug != old {
        // README badges under the old slug: cached for a day, and now a redirect.
        let public: Vec<String> =
            db::query!("SELECT slug FROM projects WHERE organization_id = {org_id} AND deleted_at IS NULL AND public")
                .select()
                .await?
                .iter()
                .map(|r| r.try_get("slug"))
                .collect::<Result<_, _>>()?;
        for slug in public {
            if let Err(e) = crate::domain::badges::purge(&old, &slug).await {
                tracing::error!(project = slug, error = %e, "purging a renamed organization's badges failed");
            }
        }
        let projects: Vec<i64> = db::query!(
            "SELECT id FROM projects WHERE organization_id = {org_id} AND deleted_at IS NULL AND gallery_enabled"
        )
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("id"))
        .collect::<Result<_, _>>()?;
        for id in projects {
            for under in [old.as_str(), renamed.slug.as_str()] {
                // The rename stands either way: a purge that can't be queued leaves the cache to run out in a day
                if let Err(e) = crate::domain::gallery::purge_old_slug(id, under).await {
                    tracing::error!(project_id = id, slug = under, error = %e, "purging a renamed gallery failed");
                }
            }
        }
    }
    Ok(renamed)
}

/// What an update changes; fields left out stay as they are.
#[derive(Debug, Default)]
pub struct Change {
    /// The display name.
    pub name: Option<String>,
    /// A new slug: the old one keeps working ([`rename`]).
    pub slug: Option<String>,
    /// The diff threshold a new project starts with, 0 to 1.
    pub project_threshold: Option<f64>,
    /// `true`: new projects start with the defaults for each snapshot's kind in place of a threshold.
    pub project_default_diff_options: Option<bool>,
    /// Whether a new project comments on pull requests whose builds are unchanged.
    pub project_comment_when_unchanged: Option<bool>,
    /// Where billing emails go instead of the admins; empty sends them to the admins again ([`billing_email`]).
    pub billing_email: Option<String>,
    /// Who changes it, named in the email a billing email change sends.
    pub changed_by: Option<String>,
}

/// A billing email as it's stored: lowercased, and `None` for an empty one (billing emails go to the admins). 422 for
/// anything that isn't an email address.
///
/// # Errors
/// That 422.
pub fn billing_email(raw: &str) -> laravel::Result<Option<String>> {
    let email = raw.trim();
    if email.is_empty() {
        return Ok(None);
    }
    if email.chars().count() > 320
        || !matches!(super::invitations::Invitee::parse(email), Ok(super::invitations::Invitee::Email(_)))
    {
        return Err(laravel::abort_with(422, format!("{email:?} isn't an email address")));
    }
    Ok(Some(email.to_lowercase()))
}

/// Refuse anyone but an organization's admins: what the settings page, the API and MCP all say.
///
/// # Errors
/// A 403 for anyone else.
pub fn need_admin(role: Role) -> laravel::Result<()> {
    if role < Role::Admin {
        return Err(laravel::abort_with(403, "only admins can change the organization's settings"));
    }
    Ok(())
}

/// Change an organization's name, slug, billing email or the settings new projects start with, for its settings page,
/// the API and MCP (the caller checks it's an admin, [`need_admin`]). 422 for a name, threshold, billing email or slug
/// it refuses, 409 for a slug that's taken.
///
/// # Errors
/// Those, and database errors.
pub async fn change(org_id: i64, p: Change) -> laravel::Result<Organization> {
    let name = p.name.as_deref().map(str::trim).map(str::to_string);
    if let Some(name) = &name
        && (name.is_empty() || name.chars().count() > MAX_NAME)
    {
        return Err(laravel::abort_with(422, format!("an organization's name is 1 to {MAX_NAME} characters")));
    }
    if p.project_threshold.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
        return Err(laravel::abort_with(422, "threshold must be between 0 and 1"));
    }
    let billing = p.billing_email.as_deref().map(billing_email).transpose()?;
    let current = Organization::find_or_fail(org_id).await?.slug;
    if let Some(new) = p.slug.as_deref().map(str::trim).filter(|s| *s != current) {
        rename(org_id, new).await?;
    }
    let (threshold, comment) = (p.project_threshold, p.project_comment_when_unchanged);
    let reset = p.project_default_diff_options == Some(true);
    let (set_billing, billing) = (billing.is_some(), billing.flatten());
    let before: Option<String> = db::query!("SELECT billing_email FROM organizations WHERE id = {org_id}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    db::query!(
        "UPDATE organizations SET name = COALESCE({name}, name), \
           billing_email = CASE WHEN {set_billing} THEN {billing} ELSE billing_email END, \
           project_threshold = CASE WHEN {threshold}::float8 IS NOT NULL THEN {threshold} \
             WHEN {reset} THEN NULL ELSE project_threshold END, \
           project_comment_when_unchanged = COALESCE({comment}, project_comment_when_unchanged), \
           updated_at = now() WHERE id = {org_id}"
    )
    .update()
    .await?;
    if set_billing && before != billing {
        billing_email_changed(org_id, before, billing, p.changed_by.unwrap_or_else(|| "An admin".into())).await?;
    }
    Organization::find_or_fail(org_id).await
}

/// Tell the admins and the old and new billing addresses that billing emails moved (once per address).
async fn billing_email_changed(
    org_id: i64,
    from: Option<String>,
    to: Option<String>,
    by: String,
) -> laravel::Result<()> {
    use crate::notify::outbox::{To, queue};
    let key = format!("billing_email_changed:{org_id}:{}", laravel::str::uuid7());
    let kind = crate::notify::render::Kind::BillingEmailChanged { from: from.clone(), to: to.clone(), by };
    queue(&kind, To::Admins(org_id), None, &key).await?;
    for address in [from, to].into_iter().flatten() {
        queue(&kind, To::Address(address), Some(org_id), &key).await?;
    }
    Ok(())
}

/// `PATCH /api/ui/orgs/{org}` (admins): its slug, its name and the settings new projects start with; fields left out stay as
/// they are. Existing projects keep their own settings.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(slug): Params<String>,
    Valid(p): Valid<UpdateInput>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _, role) = super::invitations::org_role(&user, &slug).await?;
    need_admin(role)?;
    let change = Change {
        name: p.name,
        slug: p.slug,
        project_threshold: p.project_threshold,
        project_default_diff_options: p.project_default_diff_options,
        project_comment_when_unchanged: p.project_comment_when_unchanged,
        billing_email: None,
        changed_by: Some(user.name.clone()),
    };
    let org = self::change(org_id, change).await?;
    Ok(Json(json!({
        "slug": org.slug, "name": org.name,
        "project_defaults": {
            "threshold": org.project_threshold, "comment_when_unchanged": org.project_comment_when_unchanged,
        },
    })))
}
