//! Access follows the forge: who a forge sign-in is, which organizations their repository permissions put them in,
//! linking a project to a repository, and keeping forge-derived memberships in step (sign-in, webhooks and the hourly
//! `forge:sync`). See "Access and forges" in docs/design.md.

use std::collections::{HashMap, HashSet};

use loco_rs::prelude::*;

use crate::{
    forge::{Forge, ForgeEvent, ForgeKind, Permission, Repository, SignIn},
    models::{
        _entities::{identities, invitations, organizations, projects, users},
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

/// The site a linked project is on: '' for github.com and VisualCI's own GitLab (gitlab.com), a self-managed
/// instance's base URL otherwise. `None` when it isn't linked.
fn site_of(settings: &Settings, project: &projects::Model) -> Option<String> {
    let repository = Repository::of(project)?;
    if repository.forge != ForgeKind::Gitlab {
        return Some(String::new());
    }
    let site = repository.site_url().to_ascii_lowercase();
    let own = settings.gitlab.as_ref().map(|g| g.base_url.trim_end_matches('/').to_ascii_lowercase());
    Some(if own.as_deref() == Some(site.as_str()) { String::new() } else { site })
}

/// Projects linked to a repository on `forge` at one site, whose app (or token) reaches it.
async fn site_projects(
    db: &impl ConnectionTrait,
    settings: &Settings,
    forge: ForgeKind,
    site: &str,
    installation: Option<&str>,
) -> Result<Vec<projects::Model>> {
    Ok(installed_projects(db, forge, installation)
        .await?
        .into_iter()
        .filter(|p| site_of(settings, p).as_deref() == Some(site))
        .collect())
}

/// Where a sign-in or sync on one site may change someone's memberships from `forge`: everywhere (`None`) unless some
/// organizations have this forge's projects on another site (gitlab.com and a self-managed GitLab), whose memberships
/// that site decides.
async fn site_scope(
    db: &impl ConnectionTrait,
    settings: &Settings,
    user_id: i64,
    forge: ForgeKind,
    site: &str,
) -> Result<Option<Vec<i64>>> {
    let elsewhere: HashSet<i64> = installed_projects(db, forge, None)
        .await?
        .iter()
        .filter(|p| site_of(settings, p).as_deref().is_some_and(|s| s != site))
        .map(|p| p.organization_id)
        .collect();
    if elsewhere.is_empty() {
        return Ok(None);
    }
    let mine = memberships::Entity::find()
        .filter(memberships::memberships::Column::UserId.eq(user_id))
        .filter(memberships::memberships::Column::Source.eq(forge.as_str()))
        .all(db)
        .await?;
    Ok(Some(mine.into_iter().map(|m| m.organization_id).filter(|o| !elsewhere.contains(o)).collect()))
}

/// Projects linked to one repository.
pub async fn linked(db: &impl ConnectionTrait, repository: &Repository) -> Result<Vec<projects::Model>> {
    // By the forge's permanent ID when the delivery has it: a renamed repository is still the same one, and a new
    // repository that took the old name isn't. Links whose ID isn't known yet still match by URL.
    let by_url =
        sea_orm::sea_query::Expr::cust_with_values("lower(repository_url) = $1", [repository.url.to_lowercase()]);
    let matching = match &repository.id {
        Some(id) => sea_orm::Condition::any()
            .add(projects::Column::RepositoryId.eq(id.clone()))
            .add(sea_orm::Condition::all().add(projects::Column::RepositoryId.is_null()).add(by_url)),
        None => sea_orm::Condition::all().add(by_url),
    };
    Ok(projects::Entity::find()
        .filter(projects::Column::Forge.eq(repository.forge.as_str()))
        .filter(matching)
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

/// The user an identity already belongs to, if any.
///
/// # Errors
/// On a database error.
pub async fn identity_owner(db: &DatabaseConnection, id: &crate::forge::Identity) -> Result<Option<i64>> {
    Ok(identities::Entity::find()
        .filter(identities::Column::Forge.eq(id.forge.as_str()))
        .filter(identities::Column::Site.eq(&id.site))
        .filter(identities::Column::ForgeUserId.eq(&id.id))
        .one(db)
        .await?
        .map(|i| i.user_id))
}

/// Whether a forge sign-in would make a new account: its identity isn't anyone's, it isn't being linked to the
/// signed-in user, and none of its trusted emails is an account's. With sign-ups closed, such a person goes on the
/// waitlist instead (`models::waitlist`).
///
/// # Errors
/// On a database error.
pub async fn is_new_person(db: &DatabaseConnection, sign_in: &SignIn, link_to: Option<&users::Model>) -> Result<bool> {
    if link_to.is_some() || identity_owner(db, &sign_in.identity).await?.is_some() {
        return Ok(false);
    }
    for address in sign_in.identity.trusted_emails() {
        let found = users::Entity::find()
            .filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [address.clone()]))
            .one(db)
            .await?;
        if found.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The user a forge sign-in belongs to, and whether it was created just now:
/// 1. the user with this forge identity;
/// 2. else the signed-in user, who asked to link it (the caller decides: see `session::may_finish`);
/// 3. else the user with one of its trusted verified emails (`Identity::trusted_emails`), who gains the identity;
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
        .filter(identities::Column::Site.eq(&id.site))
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
        for address in id.trusted_emails() {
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
            // A self-managed instance's accounts get a placeholder unique to that instance.
            let site = if id.site.is_empty() {
                String::new()
            } else {
                format!(".{}", &visualci_core::sha256_hex(id.site.as_bytes())[..10])
            };
            let email = id.trusted_emails().first().cloned().unwrap_or_else(|| {
                format!("{}+{}@users.noreply{site}.{}.visualci.com", id.id, id.login, id.forge.as_str())
            });
            users::ActiveModel {
                pid: Set(Uuid::new_v4()),
                email: Set(email),
                password: Set(String::new()),
                api_key: Set(format!("lo-{}", Uuid::new_v4())),
                name: Set(id.name.clone().unwrap_or_else(|| id.login.clone())),
                avatar_url: Set(id.avatar_url.clone()),
                email_verified_at: Set((!id.trusted_emails().is_empty()).then(|| chrono::Utc::now().into())),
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
        site: Set(id.site.clone()),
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
pub async fn after_sign_in(
    db: &DatabaseConnection,
    settings: &Settings,
    user: &users::Model,
    sign_in: &SignIn,
) -> Result<usize> {
    let (forge, site) = (sign_in.identity.forge, sign_in.identity.site.as_str());
    let permissions: HashMap<String, Permission> =
        sign_in.repositories.iter().map(|(r, p)| (r.url.to_lowercase(), *p)).collect();
    let projects = site_projects(db, settings, forge, site, None).await?;
    let grants = grants_from(&projects, &permissions);
    let scope = site_scope(db, settings, user.id, forge, site).await?;
    let changed = memberships::Model::apply_forge(db, user.id, forge, &grants, scope.as_deref()).await?;
    note_invitations(db, user, sign_in.identity.trusted_emails()).await?;
    Ok(changed)
}

/// Record that the pending invitations to these verified addresses (a forge's trusted emails at sign-in) are for this
/// person, so they show on their side even when it isn't their account's address. Nothing is accepted.
///
/// # Errors
/// On a database error.
pub async fn note_invitations(db: &DatabaseConnection, user: &users::Model, verified_emails: &[String]) -> Result<()> {
    let emails: Vec<String> = verified_emails.iter().map(|e| e.to_lowercase()).collect();
    if emails.is_empty() {
        return Ok(());
    }
    let pending = invitations::Entity::find()
        .filter(invitations::Column::AcceptedAt.is_null())
        .filter(invitations::Column::ForUserId.is_null())
        .all(db)
        .await?;
    for invitation in pending {
        if invitation.email.as_deref().is_some_and(|e| emails.contains(&e.to_lowercase())) {
            let mut a = invitation.into_active_model();
            a.for_user_id = Set(Some(user.id));
            a.update(db).await?;
        }
    }
    Ok(())
}

/// The person's pending invitation `pid`, if it's theirs.
async fn their_invitation(db: &DatabaseConnection, user: &users::Model, pid: Uuid) -> Result<invitations::Model> {
    let logins = identities::Entity::find().filter(identities::Column::UserId.eq(user.id)).all(db).await?;
    crate::models::invitations::Model::pending_for(db, user, &logins)
        .await?
        .into_iter()
        .find(|i| i.pid == pid)
        .ok_or(Error::NotFound)
}

/// Accept an invitation that's for this person: they join with its role, or keep a higher one they have (an
/// invitation never lowers a role: otherwise an admin could demote the last admin, themselves included, or take a
/// forge-derived row out of the forge's hands by inviting downwards). Returns the organization's id.
///
/// # Errors
/// `NotFound` when it isn't a pending invitation for them; database errors.
pub async fn accept_invitation(db: &DatabaseConnection, user: &users::Model, pid: Uuid) -> Result<i64> {
    let invitation = their_invitation(db, user, pid).await?;
    let org = invitation.organization_id;
    let role = Role::parse(&invitation.role).unwrap_or(Role::Read);
    let current = memberships::Entity::find()
        .filter(memberships::memberships::Column::OrganizationId.eq(org))
        .filter(memberships::memberships::Column::UserId.eq(user.id))
        .one(db)
        .await?
        .map(|m| m.role());
    if current.is_none_or(|r| r < role) {
        memberships::Model::grant(db, org, user.id, role, memberships::INVITE).await?;
    }
    let mut a = invitation.into_active_model();
    a.accepted_by = Set(Some(user.id));
    a.accepted_at = Set(Some(chrono::Utc::now().into()));
    a.update(db).await?;
    Ok(org)
}

/// Decline an invitation that's for this person: it's withdrawn, as if its admin had.
///
/// # Errors
/// `NotFound` when it isn't a pending invitation for them; database errors.
pub async fn decline_invitation(db: &DatabaseConnection, user: &users::Model, pid: Uuid) -> Result<()> {
    let invitation = their_invitation(db, user, pid).await?;
    invitations::Entity::delete_by_id(invitation.id).exec(db).await?;
    Ok(())
}

/// The invitation, recorded for its invitee's account when they have one already.
///
/// # Errors
/// On a database error.
pub async fn for_invitee(
    db: &DatabaseConnection,
    invitation: invitations::Model,
    invitee: &crate::models::invitations::Invitee,
) -> Result<invitations::Model> {
    let Some(account) = invitee_user(db, invitee).await? else { return Ok(invitation) };
    let mut a = invitation.into_active_model();
    a.for_user_id = Set(Some(account.id));
    Ok(a.update(db).await?)
}

/// The account an invitation is for, when one exists already: a verified email, or a login on github.com or
/// gitlab.com.
///
/// # Errors
/// On a database error.
pub async fn invitee_user(
    db: &DatabaseConnection,
    invitee: &crate::models::invitations::Invitee,
) -> Result<Option<users::Model>> {
    use crate::models::invitations::Invitee;
    Ok(match invitee {
        Invitee::Email(e) => {
            users::Entity::find()
                .filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [e.clone()]))
                .filter(users::Column::EmailVerifiedAt.is_not_null())
                .one(db)
                .await?
        }
        Invitee::Login(f, l) => match identities::Entity::find()
            .filter(identities::Column::Forge.eq(f.as_str()))
            .filter(identities::Column::Site.eq(""))
            .filter(sea_orm::sea_query::Expr::cust_with_values("lower(login) = $1", [l.to_lowercase()]))
            .one(db)
            .await?
        {
            Some(i) => users::Entity::find_by_id(i.user_id).one(db).await?,
            None => None,
        },
    })
}

/// Recompute one person's memberships from one forge through the projects' installations (`installation` limits it
/// to one). Leaves everything as it was when the forge can't be reached, so an outage never removes anyone.
///
/// # Errors
/// When the forge can't be reached, or on a database error.
pub async fn resync_user(
    db: &DatabaseConnection,
    settings: &Settings,
    forge: &Forge,
    user_id: i64,
    installation: Option<&str>,
) -> Result<usize> {
    let (kind, site) = (forge.kind(), forge.site());
    let Some(identity) = identities::Entity::find()
        .filter(identities::Column::UserId.eq(user_id))
        .filter(identities::Column::Forge.eq(kind.as_str()))
        .filter(identities::Column::Site.eq(site))
        .one(db)
        .await?
    else {
        return Ok(0);
    };
    let projects = site_projects(db, settings, kind, site, installation).await?;
    let mut permissions: HashMap<String, Permission> = HashMap::new();
    let mut asked: HashSet<String> = HashSet::new();
    for p in &projects {
        // Each project through its own forge: a self-managed GitLab project with its own access token.
        let Some((project_forge, repository, inst)) = Forge::for_project(db, settings, p).await? else { continue };
        let key = repository.url.to_lowercase();
        if !asked.insert(key.clone()) {
            continue;
        }
        if let Some(permission) = project_forge.permission(&repository, &inst, &identity.forge_user_id).await? {
            permissions.insert(key, permission);
        }
    }
    let grants = grants_from(&projects, &permissions);
    let scope: Option<Vec<i64>> = match installation {
        Some(_) => Some(projects.iter().map(|p| p.organization_id).collect()),
        None => site_scope(db, settings, user_id, kind, site).await?,
    };
    Ok(memberships::Model::apply_forge(db, user_id, kind, &grants, scope.as_deref()).await?)
}

/// Recompute everyone with an identity on this forge (the hourly `forge:sync`). Returns (people checked, rows
/// changed, people the forge couldn't answer for).
///
/// # Errors
/// On a database error.
pub async fn sync_all(db: &DatabaseConnection, settings: &Settings, forge: &Forge) -> Result<(usize, usize, usize)> {
    let people = identities::Entity::find()
        .filter(identities::Column::Forge.eq(forge.kind().as_str()))
        .filter(identities::Column::Site.eq(forge.site()))
        .all(db)
        .await?;
    let (mut changed, mut failed) = (0, 0);
    for identity in &people {
        match resync_user(db, settings, forge, identity.user_id, None).await {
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
/// `url` empty unlinks. A repository belongs to one organization (several of its projects may link it): one linked
/// elsewhere is refused, naming that organization, unless `move_link`, which moves it here (the user's maintainer
/// permission was just checked with the forge) and emails the other organization's admins.
///
/// # Errors
/// `BadRequest` saying what's missing; forge or database errors.
pub async fn link_repository(
    ctx: &AppContext,
    project: projects::Model,
    user: &users::Model,
    url: &str,
    token: Option<&str>,
    move_link: bool,
) -> Result<projects::Model> {
    let organization_id = project.organization_id;
    let mut a = project.into_active_model();
    if url.trim().is_empty() {
        a.forge = Set(None);
        a.repository_url = Set(None);
        a.repository_id = Set(None);
        a.forge_installation = Set(None);
        a.forge_token_enc = Set(None);
        a.forge_webhook_at = Set(None);
        let project = a.update(&ctx.db).await?;
        // Unlinked: a project without a public repository can't stay public.
        return crate::open_source::refresh(ctx, project).await;
    }
    let settings = Settings::from_context(ctx)?;
    // A repository on github.com or gitlab.com, else a project on one of the organization's GitLab instances.
    let (repository, forge, site) = match Repository::parse(url) {
        Some(repository) => {
            let forge = Forge::configured(&settings, repository.forge).ok_or_else(|| {
                Error::BadRequest(format!("{} isn't set up on this server", repository.forge.label()))
            })?;
            (repository, forge, String::new())
        }
        None => {
            let unknown = || {
                Error::BadRequest(format!(
                    "{url:?} isn't a repository URL VisualCI knows: https://github.com/owner/name, \
                     https://gitlab.com/group/project, or a project on a GitLab instance this organization added"
                ))
            };
            let repository = Repository::parse_gitlab(url).ok_or_else(unknown)?;
            let instance = crate::models::gitlab_instances::for_site(&ctx.db, organization_id, repository.site_url())
                .await?
                .ok_or_else(unknown)?;
            let token = token.map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| {
                Error::BadRequest(format!(
                    "add an access token for {} (a project or group access token with the api scope and the Developer \
                     role, or Maintainer to let VisualCI add its webhook)",
                    repository.path
                ))
            })?;
            let secret = crate::secrets::decrypt(&settings, &instance.client_secret_enc)
                .ok_or_else(|| Error::BadRequest("this server can't read the instance's secrets".into()))?;
            let forge = Forge::gitlab_instance(&instance, secret, Some(token.to_string()));
            (repository, forge, instance.base_url)
        }
    };
    let label = repository.forge.label();
    let Some(installation) = forge.installation_for(&repository).await? else {
        let hint = if site.is_empty() {
            forge.install_hint(&repository)
        } else {
            "the access token needs the api scope and at least the Developer role on the project".to_string()
        };
        return Err(Error::BadRequest(format!("VisualCI can't reach {} on {label} yet: {hint}", repository.path)));
    };
    let identity = identities::Entity::find()
        .filter(identities::Column::UserId.eq(user.id))
        .filter(identities::Column::Forge.eq(repository.forge.as_str()))
        .filter(identities::Column::Site.eq(&site))
        .one(&ctx.db)
        .await?
        .ok_or_else(|| {
            let at = if site.is_empty() { label.to_string() } else { site.clone() };
            Error::BadRequest(format!("sign in with {at} first, to show you can manage {}", repository.path))
        })?;
    let permission = forge.permission(&repository, &installation, &identity.forge_user_id).await?;
    if !permission.is_some_and(|p| p >= Permission::Maintain) {
        return Err(Error::BadRequest(format!(
            "only an admin or maintainer of {} on {label} can link it (you're {})",
            repository.path,
            permission.map_or("not a collaborator".to_string(), |p| format!("{p:?}").to_lowercase())
        )));
    }
    // The forge's permanent ID for the repository, so a rename keeps the link and a new repository that takes the old
    // name doesn't inherit it.
    let repository_id = match forge.visibility(&repository, &installation).await {
        Ok(v) => v.and_then(|v| v.id),
        Err(e) => {
            tracing::warn!(repo = repository.path, error = %e, "reading the repository's ID");
            None
        }
    };
    let repository = repository.with_id(repository_id.clone());
    let elsewhere = linked_elsewhere(&ctx.db, &repository, organization_id).await?;
    if !elsewhere.is_empty() {
        if !move_link {
            return Err(Error::BadRequest(linked_elsewhere_message(&ctx.db, &repository, &elsewhere).await?));
        }
        move_links_here(ctx, elsewhere, &repository, organization_id, user).await?;
    }
    a.forge = Set(Some(repository.forge.as_str().to_string()));
    a.repository_url = Set(Some(repository.url.clone()));
    a.repository_id = Set(repository_id);
    a.forge_webhook_at = Set(None);
    a.linked_by = Set(Some(user.id));
    if site.is_empty() {
        a.forge_installation = Set(Some(installation));
        a.forge_token_enc = Set(None);
    } else {
        let stored = token.and_then(|t| crate::secrets::encrypt(&settings, t.trim()));
        a.forge_installation = Set(Some(crate::forge::gitlab::TOKEN.to_string()));
        a.forge_token_enc = Set(stored);
    }
    let project = a.update(&ctx.db).await?;
    // GitLab: VisualCI adds the project's webhook when it may (a Maintainer); otherwise the project page shows the URL
    // and secret to add.
    let project = match add_gitlab_webhook(&ctx.db, &settings, project.clone()).await {
        Ok((project, _)) => project,
        Err(e) => {
            tracing::warn!(repo = repository.path, error = %e, "adding the GitLab webhook");
            project
        }
    };
    // Linking checks the repository at once: public or not, and whether it's open source.
    crate::open_source::refresh(ctx, project).await
}

/// Projects in other organizations that link this repository. A repository belongs to one organization (several of
/// its projects may link it), so these are what a link from `organization_id` would have to move.
///
/// # Errors
/// On a database error.
pub async fn linked_elsewhere(
    db: &impl ConnectionTrait,
    repository: &Repository,
    organization_id: i64,
) -> Result<Vec<projects::Model>> {
    Ok(linked(db, repository).await?.into_iter().filter(|p| p.organization_id != organization_id).collect())
}

/// Why a link is refused: which organization has the repository, and how to move it.
///
/// # Errors
/// On a database error.
pub async fn linked_elsewhere_message(
    db: &impl ConnectionTrait,
    repository: &Repository,
    elsewhere: &[projects::Model],
) -> Result<String> {
    let org = match elsewhere.first() {
        Some(p) => organizations::Entity::find_by_id(p.organization_id).one(db).await?,
        None => None,
    };
    let there = org.map_or_else(|| "another organization".to_string(), |o| format!("{} ({})", o.name, o.slug));
    Ok(format!(
        "{} is linked to {there} on VisualCI, and a repository belongs to one organization. As a maintainer of it, you \
         can move the link here: Move it here in the web app, or update_project with move_link over MCP. {there}'s \
         admins get an email saying so.",
        repository.path
    ))
}

/// Move a repository's links from other organizations' projects to `organization_id`: those projects are unlinked
/// with a notice saying who moved it, and their organizations' admins get an email. The caller has checked, with the
/// forge, that `user` maintains the repository.
///
/// # Errors
/// On a database error.
pub async fn move_links_here(
    ctx: &AppContext,
    elsewhere: Vec<projects::Model>,
    repository: &Repository,
    organization_id: i64,
    user: &users::Model,
) -> Result<()> {
    let to_org =
        organizations::Entity::find_by_id(organization_id).one(&ctx.db).await?.map_or_else(String::new, |o| o.name);
    for p in elsewhere {
        let org = organizations::Entity::find_by_id(p.organization_id).one(&ctx.db).await?;
        let mut a = p.clone().into_active_model();
        a.forge = Set(None);
        a.repository_url = Set(None);
        a.repository_id = Set(None);
        a.forge_installation = Set(None);
        a.forge_token_enc = Set(None);
        a.forge_webhook_at = Set(None);
        a.linked_by = Set(None);
        a.notice = Set(Some(format!(
            "{} moved {} to {to_org}: a repository belongs to one organization, so this project isn't linked to it any \
             more.",
            user.name, repository.path
        )));
        let p = a.update(&ctx.db).await?;
        tracing::info!(repo = repository.path, from = p.organization_id, to = organization_id, "repository link moved");
        let p = crate::open_source::refresh(ctx, p).await?;
        if let Some(org) = org {
            let kind = crate::notify::Kind::RepositoryMoved {
                project: p.slug.clone(),
                repository: repository.path.clone(),
                to_org: to_org.clone(),
                by: user.name.clone(),
            };
            let key = format!("repository_moved:{}:{}", p.id, chrono::Utc::now().timestamp());
            crate::notify::queue(ctx, &kind, crate::notify::To::Admins(&org), None, &key).await?;
        }
    }
    Ok(())
}

/// Recheck that whoever linked each of a forge's projects still maintains its repository, and unlink the ones whose
/// linker has lost it (or is gone), with a notice on the project saying why. Without this, someone who has lost access
/// to a repository would keep posting VisualCI's checks and pull request comments there, through the forge app's
/// installation, from a link they made once. A forge that can't answer changes nothing. Returns how many it unlinked.
///
/// # Errors
/// On a database error.
pub async fn recheck_links(db: &DatabaseConnection, settings: &Settings, forge: &Forge) -> Result<usize> {
    let (kind, site) = (forge.kind(), forge.site());
    let mut unlinked = 0;
    for project in site_projects(db, settings, kind, site, None).await? {
        let Some((project_forge, repository, installation)) = Forge::for_project(db, settings, &project).await? else {
            continue;
        };
        // A link made before VisualCI stored the forge's repository ID gets it now, once.
        let project = if project.repository_id.is_none() {
            match project_forge.visibility(&repository, &installation).await {
                Ok(Some(v)) if v.id.is_some() => {
                    let mut a = project.into_active_model();
                    a.repository_id = Set(v.id);
                    a.update(db).await?
                }
                _ => project,
            }
        } else {
            project
        };
        let identity = match project.linked_by {
            Some(user_id) => {
                identities::Entity::find()
                    .filter(identities::Column::UserId.eq(user_id))
                    .filter(identities::Column::Forge.eq(kind.as_str()))
                    .filter(identities::Column::Site.eq(site))
                    .one(db)
                    .await?
            }
            // Linked before VisualCI recorded who did it: nobody to check.
            None => continue,
        };
        let keeps = match &identity {
            Some(i) => match project_forge.permission(&repository, &installation, &i.forge_user_id).await {
                Ok(p) => p.is_some_and(|p| p >= Permission::Maintain),
                Err(e) => {
                    tracing::warn!(project_id = project.id, error = %e, "couldn't recheck a repository link");
                    continue;
                }
            },
            None => false,
        };
        if keeps {
            continue;
        }
        tracing::info!(project_id = project.id, repo = repository.path, "unlinked: its linker lost access");
        let mut a = project.into_active_model();
        a.forge_installation = Set(None);
        a.forge_token_enc = Set(None);
        a.forge_webhook_at = Set(None);
        a.linked_by = Set(None);
        a.notice = Set(Some(format!(
            "VisualCI stopped reporting to {} because whoever linked it no longer maintains it there. An admin or \
             maintainer of the repository can link it again in Settings.",
            repository.path
        )));
        a.update(db).await?;
        unlinked += 1;
    }
    Ok(unlinked)
}

/// Add a GitLab project's webhook through VisualCI's bot, when the project has none working yet. Returns the project
/// and whether the hook was added (`false`: it had one, it isn't a GitLab project, or the bot is a Developer rather
/// than a Maintainer and can't manage hooks).
///
/// # Errors
/// When GitLab can't be reached; database errors.
pub async fn add_gitlab_webhook(
    db: &DatabaseConnection,
    settings: &Settings,
    project: projects::Model,
) -> Result<(projects::Model, bool)> {
    let Some((Forge::Gitlab(s), repository, installation)) = Forge::for_project(db, settings, &project).await? else {
        return Ok((project, false));
    };
    let Some(secret) = crate::secrets::webhook_secret(settings, &project.pid) else {
        return Ok((project, false));
    };
    if project.forge_webhook_at.is_some() {
        return Ok((project, false));
    }
    let url = format!("{}/webhooks/gitlab/{}", settings.api_url(), project.pid);
    let token = crate::forge::gitlab::token(&s, &installation)?;
    if !crate::forge::gitlab::ensure_hook(&s, &repository.path, token, &url, &secret).await? {
        return Ok((project, false));
    }
    let mut a = project.into_active_model();
    a.forge_webhook_at = Set(Some(chrono::Utc::now().into()));
    Ok((a.update(db).await?, true))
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
        ForgeEvent::Closed { repository, branch, why } => {
            let mut closed = 0;
            for project in linked(db, &repository).await? {
                closed += crate::workers::close_branch(ctx, project.id, &branch, why).await?;
            }
            tracing::info!(repo = repository.path, branch, why, closed, "branch closed");
            serde_json::json!({ "closed": closed })
        }
        ForgeEvent::Reopened { repository, branch } => {
            let mut reopened = 0;
            for project in linked(db, &repository).await? {
                reopened += crate::workers::reopen_branch(ctx, project.id, &branch).await?;
            }
            tracing::info!(repo = repository.path, branch, reopened, "pull request reopened");
            serde_json::json!({ "reopened": reopened })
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
        ForgeEvent::RepositoryChanged { repository, private } => {
            let projects = linked(db, &repository).await?;
            let n = projects.len();
            for project in projects {
                if private {
                    // GitHub's word is enough: no need to ask it again.
                    let gone = crate::forge::Visibility { id: None, public: false, licence: None };
                    let status =
                        crate::open_source::check_with(&project, |_, _| std::future::ready(Ok(Some(gone)))).await;
                    crate::open_source::record(ctx, project, status).await?;
                } else {
                    crate::open_source::refresh(ctx, project).await?;
                }
            }
            tracing::info!(repo = repository.path, private, projects = n, "repository changed");
            serde_json::json!({ "projects": n })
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
        let Ok(settings) = Settings::from_context(&ctx) else { return };
        for user in users {
            if let Err(e) = resync_user(&ctx.db, &settings, &forge, user, installation.as_deref()).await {
                tracing::warn!(user, error = %e, "forge access recheck failed");
            }
        }
    });
}

async fn resync_all(ctx: &AppContext, forge: &Forge, users: Vec<i64>) {
    let Ok(settings) = Settings::from_context(ctx) else { return };
    for user in users {
        if let Err(e) = resync_user(&ctx.db, &settings, forge, user, None).await {
            tracing::warn!(user, error = %e, "forge access recheck failed");
        }
    }
}
