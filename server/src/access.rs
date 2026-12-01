//! Access follows the forge: who a forge sign-in is, which organizations their repository permissions put them in,
//! linking a project to a repository, and keeping forge-derived memberships in step (sign-in, webhooks and the hourly
//! `forge:sync`). See "Access and forges" in docs/design.md.

use std::collections::{HashMap, HashSet};

use loco_rs::prelude::*;

use crate::{
    forge::{Forge, ForgeEvent, ForgeKind, Permission, Repository, SignIn},
    models::{
        _entities::{identities, invitations, projects, users},
        baselines,
        memberships::{self, Role},
    },
    settings::Settings,
};

/// Projects linked to a repository on `forge` whose app is installed there.
async fn installed_projects(
    db: &impl ConnectionTrait,
    forge: ForgeKind,
    installation: Option<&str>,
) -> Result<Vec<projects::Model>> {
    let mut q = projects::Entity::find()
        .filter(projects::Column::Forge.eq(forge.as_str()))
        .filter(projects::Column::RepositoryUrl.is_not_null())
        .filter(projects::Column::ForgeInstallation.is_not_null());
    if let Some(i) = installation {
        q = q.filter(projects::Column::ForgeInstallation.eq(i));
    }
    Ok(q.all(db).await?)
}

/// Projects linked to one repository.
async fn linked(db: &impl ConnectionTrait, repository: &Repository) -> Result<Vec<projects::Model>> {
    Ok(projects::Entity::find()
        .filter(projects::Column::Forge.eq(repository.forge.as_str()))
        .filter(sea_orm::sea_query::Expr::cust_with_values(
            "lower(repository_url) = $1",
            [repository.url.to_lowercase()],
        ))
        .all(db)
        .await?)
}

/// The highest role each organization's linked repositories give, from a list of (repository, permission).
fn grants_from(projects: &[projects::Model], permissions: &HashMap<String, Permission>) -> HashMap<i64, Role> {
    let mut grants: HashMap<i64, Role> = HashMap::new();
    for p in projects {
        let Some(url) = p.repository_url.as_deref() else { continue };
        if let Some(permission) = permissions.get(&url.to_lowercase()) {
            let role = permission.role();
            let entry = grants.entry(p.organization_id).or_insert(role);
            *entry = (*entry).max(role);
        }
    }
    grants
}

/// The user a forge sign-in belongs to, and whether it was created just now:
/// 1. the user with this forge identity;
/// 2. else the signed-in user, who links it as another identity;
/// 3. else the user with one of its verified emails, who gains the identity;
/// 4. else a new user.
///
/// # Errors
/// `BadRequest` when the identity already belongs to someone other than the signed-in user; database errors.
pub async fn user_for_sign_in(
    db: &DatabaseConnection,
    sign_in: &SignIn,
    signed_in: Option<&users::Model>,
) -> Result<(users::Model, bool)> {
    let id = &sign_in.identity;
    let existing = identities::Entity::find()
        .filter(identities::Column::Forge.eq(id.forge.as_str()))
        .filter(identities::Column::ForgeUserId.eq(&id.id))
        .one(db)
        .await?;
    if let Some(identity) = existing {
        if signed_in.is_some_and(|u| u.id != identity.user_id) {
            return Err(Error::BadRequest(format!(
                "that {} account is already linked to another VisualCI user",
                id.forge.label()
            )));
        }
        let mut a = identity.clone().into_active_model();
        a.login = Set(id.login.clone());
        a.update(db).await?;
        let user = users::Entity::find_by_id(identity.user_id).one(db).await?.ok_or(Error::NotFound)?;
        let mut u = user.into_active_model();
        if id.avatar_url.is_some() {
            u.avatar_url = Set(id.avatar_url.clone());
        }
        return Ok((u.update(db).await?, false));
    }
    let mut user = signed_in.cloned();
    if user.is_none() {
        for address in &id.verified_emails {
            user = users::Entity::find()
                .filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [address.clone()]))
                .one(db)
                .await?;
            if user.is_some() {
                break;
            }
        }
    }
    let created = user.is_none();
    let user = match user {
        Some(u) => u,
        None => {
            let email =
                id.verified_emails.first().cloned().unwrap_or_else(|| {
                    format!("{}+{}@users.noreply.{}.visualci.com", id.id, id.login, id.forge.as_str())
                });
            users::ActiveModel {
                pid: Set(Uuid::new_v4()),
                email: Set(email),
                password: Set(String::new()),
                api_key: Set(format!("lo-{}", Uuid::new_v4())),
                name: Set(id.name.clone().unwrap_or_else(|| id.login.clone())),
                avatar_url: Set(id.avatar_url.clone()),
                email_verified_at: Set((!id.verified_emails.is_empty()).then(|| chrono::Utc::now().into())),
                heard_about_pending: Set(true),
                ..Default::default()
            }
            .insert(db)
            .await?
        }
    };
    identities::ActiveModel {
        user_id: Set(user.id),
        forge: Set(id.forge.as_str().to_string()),
        forge_user_id: Set(id.id.clone()),
        login: Set(id.login.clone()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok((user, created))
}

/// After a forge sign-in: memberships from the repositories the person can reach, then any pending invitations for
/// their verified emails or login. Returns the organizations they were added to or changed in.
///
/// # Errors
/// On a database error.
pub async fn after_sign_in(db: &DatabaseConnection, user: &users::Model, sign_in: &SignIn) -> Result<usize> {
    let forge = sign_in.identity.forge;
    let permissions: HashMap<String, Permission> =
        sign_in.repositories.iter().map(|(r, p)| (r.url.to_lowercase(), *p)).collect();
    let projects = installed_projects(db, forge, None).await?;
    let grants = grants_from(&projects, &permissions);
    let changed = memberships::Model::apply_forge(db, user.id, forge, &grants, None).await?;
    let accepted = accept_invitations(db, user, &sign_in.identity.verified_emails).await?;
    Ok(changed + accepted)
}

/// Accept the pending invitations for any of the user's verified addresses (their own, when verified, and
/// `verified_emails` from a forge) or forge logins. Returns how many.
///
/// # Errors
/// On a database error.
pub async fn accept_invitations(
    db: &DatabaseConnection,
    user: &users::Model,
    verified_emails: &[String],
) -> Result<usize> {
    let logins = identities::Entity::find().filter(identities::Column::UserId.eq(user.id)).all(db).await?;
    let pending = invitations::Entity::find().filter(invitations::Column::AcceptedAt.is_null()).all(db).await?;
    let mut emails: Vec<String> = verified_emails.iter().map(|e| e.to_lowercase()).collect();
    if user.email_verified_at.is_some() {
        emails.push(user.email.to_lowercase());
    }
    let mut accepted = 0;
    for invitation in pending {
        let by_email = invitation.email.as_deref().is_some_and(|e| emails.contains(&e.to_lowercase()));
        let by_login = invitation.login.as_deref().is_some_and(|l| {
            logins
                .iter()
                .any(|i| Some(i.forge.as_str()) == invitation.forge.as_deref() && i.login.eq_ignore_ascii_case(l))
        });
        if !(by_email || by_login) {
            continue;
        }
        let role = Role::parse(&invitation.role).unwrap_or(Role::Read);
        memberships::Model::grant(db, invitation.organization_id, user.id, role, memberships::INVITE).await?;
        let mut a = invitation.into_active_model();
        a.accepted_by = Set(Some(user.id));
        a.accepted_at = Set(Some(chrono::Utc::now().into()));
        a.update(db).await?;
        accepted += 1;
    }
    Ok(accepted)
}

/// An invitation for someone who already has an account (a verified email, or a forge login) takes effect at once.
///
/// # Errors
/// On a database error.
pub async fn accept_existing(db: &DatabaseConnection, invitee: &crate::models::invitations::Invitee) -> Result<()> {
    use crate::models::invitations::Invitee;
    let user = match invitee {
        Invitee::Email(e) => {
            users::Entity::find()
                .filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [e.clone()]))
                .filter(users::Column::EmailVerifiedAt.is_not_null())
                .one(db)
                .await?
        }
        Invitee::Login(f, l) => match identities::Entity::find()
            .filter(identities::Column::Forge.eq(f.as_str()))
            .filter(sea_orm::sea_query::Expr::cust_with_values("lower(login) = $1", [l.to_lowercase()]))
            .one(db)
            .await?
        {
            Some(i) => users::Entity::find_by_id(i.user_id).one(db).await?,
            None => None,
        },
    };
    if let Some(user) = user {
        accept_invitations(db, &user, &[]).await?;
    }
    Ok(())
}

/// Recompute one person's memberships from one forge through the projects' installations (`installation` limits it
/// to one). Leaves everything as it was when the forge can't be reached, so an outage never removes anyone.
///
/// # Errors
/// When the forge can't be reached, or on a database error.
pub async fn resync_user(
    db: &DatabaseConnection,
    forge: &Forge,
    user_id: i64,
    installation: Option<&str>,
) -> Result<usize> {
    let kind = forge.kind();
    let Some(identity) = identities::Entity::find()
        .filter(identities::Column::UserId.eq(user_id))
        .filter(identities::Column::Forge.eq(kind.as_str()))
        .one(db)
        .await?
    else {
        return Ok(0);
    };
    let projects = installed_projects(db, kind, installation).await?;
    let mut permissions: HashMap<String, Permission> = HashMap::new();
    let mut asked: HashSet<String> = HashSet::new();
    for p in &projects {
        let (Some(repository), Some(inst)) = (Repository::of(p), p.forge_installation.as_deref()) else { continue };
        let key = repository.url.to_lowercase();
        if !asked.insert(key.clone()) {
            continue;
        }
        if let Some(permission) = forge.permission(&repository, inst, &identity.login).await? {
            permissions.insert(key, permission);
        }
    }
    let grants = grants_from(&projects, &permissions);
    let scope: Option<Vec<i64>> = installation.map(|_| projects.iter().map(|p| p.organization_id).collect());
    Ok(memberships::Model::apply_forge(db, user_id, kind, &grants, scope.as_deref()).await?)
}

/// Recompute everyone with an identity on this forge (the hourly `forge:sync`). Returns (people checked, rows
/// changed, people the forge couldn't answer for).
///
/// # Errors
/// On a database error.
pub async fn sync_all(db: &DatabaseConnection, forge: &Forge) -> Result<(usize, usize, usize)> {
    let people = identities::Entity::find().filter(identities::Column::Forge.eq(forge.kind().as_str())).all(db).await?;
    let (mut changed, mut failed) = (0, 0);
    for identity in &people {
        match resync_user(db, forge, identity.user_id, None).await {
            Ok(n) => changed += n,
            Err(e) => {
                failed += 1;
                tracing::warn!(user_id = identity.user_id, error = %e, "forge sync failed for one person");
            }
        }
    }
    Ok((people.len(), changed, failed))
}

/// Link a project to a repository for `user`. The forge's app must be installed on the repository and the user must
/// be an admin or maintainer of it there, so nobody can attach checks or access to someone else's repository.
/// `url` empty unlinks.
///
/// # Errors
/// `BadRequest` saying what's missing; forge or database errors.
pub async fn link_repository(
    ctx: &AppContext,
    project: projects::Model,
    user: &users::Model,
    url: &str,
) -> Result<projects::Model> {
    let mut a = project.into_active_model();
    if url.trim().is_empty() {
        a.forge = Set(None);
        a.repository_url = Set(None);
        a.forge_installation = Set(None);
        return Ok(a.update(&ctx.db).await?);
    }
    let repository = Repository::parse(url).ok_or_else(|| {
        Error::BadRequest(format!("{url:?} isn't a repository URL VisualCI knows (https://github.com/owner/name)"))
    })?;
    let settings = Settings::from_context(ctx)?;
    let forge = Forge::configured(&settings, repository.forge)
        .ok_or_else(|| Error::BadRequest(format!("{} isn't set up on this server", repository.forge.label())))?;
    let label = repository.forge.label();
    let Some(installation) = forge.installation_for(&repository).await? else {
        return Err(Error::BadRequest(format!(
            "the VisualCI {label} app isn't installed on {}: install it at {}, then link the repository",
            repository.path,
            forge.install_url()
        )));
    };
    let identity = identities::Entity::find()
        .filter(identities::Column::UserId.eq(user.id))
        .filter(identities::Column::Forge.eq(repository.forge.as_str()))
        .one(&ctx.db)
        .await?
        .ok_or_else(|| {
            Error::BadRequest(format!("sign in with {label} first, to show you can manage {}", repository.path))
        })?;
    let permission = forge.permission(&repository, &installation, &identity.login).await?;
    if !permission.is_some_and(|p| p >= Permission::Maintain) {
        return Err(Error::BadRequest(format!(
            "only an admin or maintainer of {} on {label} can link it (you're {})",
            repository.path,
            permission.map_or("not a collaborator".to_string(), |p| format!("{p:?}").to_lowercase())
        )));
    }
    a.forge = Set(Some(repository.forge.as_str().to_string()));
    a.repository_url = Set(Some(repository.url));
    a.forge_installation = Set(Some(installation));
    Ok(a.update(&ctx.db).await?)
}

/// Act on a webhook delivery. Access changes are recomputed in the background (the forge waits only seconds for an
/// answer); the hourly sync catches anything lost.
///
/// # Errors
/// On a database error.
pub async fn handle_event(ctx: &AppContext, forge: &Forge, event: ForgeEvent) -> Result<serde_json::Value> {
    let db = &ctx.db;
    let kind = forge.kind();
    Ok(match event {
        ForgeEvent::Merged { repository, head, base, merge_commit } => {
            let mut recorded = 0;
            for project in linked(db, &repository).await? {
                recorded += baselines::record_merge(db, project.id, &head, &base, &merge_commit).await?;
            }
            tracing::info!(repo = repository.path, head, base, merge_commit, recorded, "pull request merged");
            serde_json::json!({ "recorded": recorded })
        }
        ForgeEvent::Installation { installation, previous, repositories } => {
            let mut changed = 0;
            let mut affected = HashSet::new();
            for repository in &repositories {
                for project in linked(db, repository).await? {
                    // Removal only from the installation being removed; a project already on another keeps it.
                    if previous.is_some() && project.forge_installation != previous {
                        continue;
                    }
                    if project.forge_installation == installation {
                        continue;
                    }
                    affected.insert(project.organization_id);
                    let mut a = project.into_active_model();
                    a.forge_installation = Set(installation.clone());
                    a.update(db).await?;
                    changed += 1;
                }
            }
            spawn_resync_orgs(ctx.clone(), forge.clone(), affected.into_iter().collect());
            if installation.is_some() {
                serde_json::json!({ "linked": changed })
            } else {
                serde_json::json!({ "unlinked": changed })
            }
        }
        ForgeEvent::Access { people } => {
            let users: Vec<i64> = identities::Entity::find()
                .filter(identities::Column::Forge.eq(kind.as_str()))
                .filter(identities::Column::ForgeUserId.is_in(people))
                .all(db)
                .await?
                .into_iter()
                .map(|i| i.user_id)
                .collect();
            let n = users.len();
            spawn_resync(ctx.clone(), forge.clone(), users, None);
            serde_json::json!({ "rechecking": n })
        }
        ForgeEvent::AccessAll { installation } => {
            let orgs: Vec<i64> =
                installed_projects(db, kind, Some(&installation)).await?.iter().map(|p| p.organization_id).collect();
            spawn_resync_orgs(ctx.clone(), forge.clone(), orgs);
            serde_json::json!({ "rechecking": "installation" })
        }
        ForgeEvent::Ignored => serde_json::json!({ "ignored": true }),
    })
}

/// Recheck everyone in these organizations whose membership came from the forge.
fn spawn_resync_orgs(ctx: AppContext, forge: Forge, orgs: Vec<i64>) {
    if orgs.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let users = memberships::Entity::find()
            .filter(memberships::memberships::Column::OrganizationId.is_in(orgs))
            .filter(memberships::memberships::Column::Source.eq(forge.kind().as_str()))
            .all(&ctx.db)
            .await
            .map(|rows| rows.into_iter().map(|m| m.user_id).collect::<HashSet<_>>().into_iter().collect())
            .unwrap_or_default();
        resync_all(&ctx, &forge, users).await;
    });
}

fn spawn_resync(ctx: AppContext, forge: Forge, users: Vec<i64>, installation: Option<String>) {
    if users.is_empty() {
        return;
    }
    tokio::spawn(async move {
        for user in users {
            if let Err(e) = resync_user(&ctx.db, &forge, user, installation.as_deref()).await {
                tracing::warn!(user, error = %e, "forge access recheck failed");
            }
        }
    });
}

async fn resync_all(ctx: &AppContext, forge: &Forge, users: Vec<i64>) {
    for user in users {
        if let Err(e) = resync_user(&ctx.db, forge, user, None).await {
            tracing::warn!(user, error = %e, "forge access recheck failed");
        }
    }
}
