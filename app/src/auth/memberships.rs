//! Memberships that follow the forge (sc-8900, the auth side), ported from today's `access::after_sign_in` and
//! `memberships::apply_forge`. When someone signs in, the repositories the forge says they can reach decide their
//! memberships in the organizations whose projects link those repositories: their highest permission across an
//! organization's linked repositories becomes their role there. Only memberships the forge granted
//! (`source = github|gitlab`) are changed or removed; one made by an invitation, at sign-up or by staff stays.
//! An organization whose projects of this forge are on another site (gitlab.com and a self-managed GitLab) keeps the
//! memberships that site decides.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::event::{Event, listener};

use super::Role;
use super::sign_in::SignedIn;
use crate::forge::{ForgeKind, Permission, Repository};

/// A membership was added, changed or removed (role `None`), for the member's notice (emails, sc-8900).
#[derive(laravel::event::Event, Clone, Debug)]
pub struct MembershipChanged {
    pub organization_id: i64,
    pub user_id: i64,
    pub role: Option<Role>,
    /// When the membership changed (milliseconds), fixed at dispatch: the notice's dedupe key, so a retried listener
    /// doesn't send it twice.
    pub changed_at: i64,
}

impl MembershipChanged {
    #[must_use]
    pub fn now(organization_id: i64, user_id: i64, role: Option<Role>) -> Self {
        Self { organization_id, user_id, role, changed_at: laravel::now().timestamp().as_millisecond() }
    }
}

#[derive(Debug)]
struct LinkedProject {
    organization_id: i64,
    /// The forge's permanent ID for the repository. A link without one grants nothing until it's backfilled.
    repository_id: String,
    site: String,
}

/// The projects linked to a repository on `forge` whose repository ID is known, with the site each is on: '' for
/// github.com and gitlab.com, and a self-managed GitLab's base URL otherwise, as a sign-in's identity names it.
async fn linked_projects(forge: ForgeKind) -> laravel::Result<Vec<LinkedProject>> {
    let forge_name = forge.as_str();
    let rows = db::query!(
        "SELECT organization_id, repository_url, repository_id FROM projects \
         WHERE forge = {forge_name} AND repository_url IS NOT NULL AND repository_id IS NOT NULL \
           AND forge_installation IS NOT NULL"
    )
    .select()
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let (organization_id, repository_url, repository_id): (i64, String, String) =
            (row.try_get("organization_id")?, row.try_get("repository_url")?, row.try_get("repository_id")?);
        let site = match forge {
            ForgeKind::Github => String::new(),
            ForgeKind::Gitlab => match Repository::parse_gitlab(&repository_url) {
                Some(r) if r.site_url().eq_ignore_ascii_case("https://gitlab.com") => String::new(),
                Some(r) => r.site_url().to_ascii_lowercase(),
                None => continue,
            },
        };
        out.push(LinkedProject { organization_id, repository_id, site });
    }
    Ok(out)
}

/// Each organization's role from the person's permissions on its linked repositories, matched by the forge's
/// repository ID and never by URL: a renamed repository's old URL can be taken by someone else's new repository,
/// whose owner mustn't get a role in the organization that linked the old one. The highest permission wins.
fn grants_from(projects: &[&LinkedProject], permissions: &HashMap<String, Permission>) -> HashMap<i64, Role> {
    let mut grants: HashMap<i64, Role> = HashMap::new();
    for p in projects {
        if let Some(permission) = permissions.get(&p.repository_id) {
            let role = permission.role();
            let entry = grants.entry(p.organization_id).or_insert(role);
            *entry = (*entry).max(role);
        }
    }
    grants
}

/// Apply a sign-in's grants: add or change the forge's memberships, and remove the forge's memberships in scope that
/// it no longer grants. `repositories` are the ones the forge lists the person as having explicit access to (a
/// collaborator, a team member or an organization member; never the read-for-everyone of a public repository); one
/// without the forge's ID grants nothing. It all happens in one transaction with the person's memberships locked,
/// so two sign-ins at once can't interleave, and the notices go after it commits. Returns how many changed.
///
/// # Errors
/// On a database error.
pub async fn apply(
    user_id: i64,
    forge: ForgeKind,
    site: &str,
    repositories: &[(Repository, Permission)],
) -> laravel::Result<usize> {
    apply_keeping(user_id, forge, site, repositories, &HashSet::new()).await
}

/// [`apply`], never removing the memberships of the organizations in `keep`: the hourly sync's, for organizations
/// with a linked repository the forge couldn't be asked about this time.
///
/// # Errors
/// On a database error.
pub async fn apply_keeping(
    user_id: i64,
    forge: ForgeKind,
    site: &str,
    repositories: &[(Repository, Permission)],
    keep: &HashSet<i64>,
) -> laravel::Result<usize> {
    let permissions: HashMap<String, Permission> =
        repositories.iter().filter_map(|(r, p)| r.id.clone().map(|id| (id, *p))).collect();
    let all = linked_projects(forge).await?;
    let here: Vec<&LinkedProject> = all.iter().filter(|p| p.site == site).collect();
    let mut elsewhere: HashSet<i64> = all.iter().filter(|p| p.site != site).map(|p| p.organization_id).collect();
    elsewhere.extend(keep);
    let grants = grants_from(&here, &permissions);
    let source = forge.as_str();

    let notices = db::transaction(async |tx| {
        let rows = db::query!(
            tx,
            "SELECT organization_id, role, source FROM memberships WHERE user_id = {user_id} FOR UPDATE"
        )
        .select()
        .await?;
        let mut existing: HashMap<i64, (String, String)> = HashMap::new();
        for row in rows {
            existing.insert(row.try_get("organization_id")?, (row.try_get("role")?, row.try_get("source")?));
        }
        let mut notices: Vec<(i64, Option<Role>)> = Vec::new();
        for (org, role) in &grants {
            let (org, role_name) = (*org, role.as_str());
            match existing.get(&org) {
                Some((current, src)) if src == source => {
                    db::query!(
                        tx,
                        "UPDATE memberships SET role = {role_name}, synced_at = now(), updated_at = now() \
                         WHERE organization_id = {org} AND user_id = {user_id}"
                    )
                    .update()
                    .await?;
                    if current != role_name {
                        notices.push((org, Some(*role)));
                    }
                }
                // Invited, made at sign-up, or added by staff: the forge doesn't change it
                Some(_) => {}
                None => {
                    db::query!(
                        tx,
                        "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
                         VALUES ({org}, {user_id}, {role_name}, {source}, now(), now(), now()) \
                         ON CONFLICT DO NOTHING"
                    )
                    .insert()
                    .await?;
                    notices.push((org, Some(*role)));
                }
            }
        }
        for (org, (_, src)) in &existing {
            let org = *org;
            if src == source && !elsewhere.contains(&org) && !grants.contains_key(&org) {
                db::query!(tx, "DELETE FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
                    .delete()
                    .await?;
                notices.push((org, None));
            }
        }
        Ok(notices)
    })
    .await?;
    for (org, role) in &notices {
        MembershipChanged::now(*org, user_id, *role).dispatch().await?;
    }
    Ok(notices.len())
}

/// After a sign-in: memberships follow the repositories the forge says they can reach.
#[listener]
pub async fn follow_the_forge(event: Event<SignedIn>) -> laravel::Result<()> {
    apply(event.user_id, event.forge, &event.site, &event.repositories).await?;
    Ok(())
}
