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
}

#[derive(Debug)]
struct LinkedProject {
    organization_id: i64,
    repository_url: String,
    site: String,
}

/// The projects linked to a repository on `forge`, with the site each is on ('' for github.com and VisualCI's own
/// GitLab, a self-managed instance's base URL otherwise).
async fn linked_projects(forge: ForgeKind, own_gitlab: &str) -> laravel::Result<Vec<LinkedProject>> {
    let forge_name = forge.as_str();
    let rows = db::query!(
        "SELECT organization_id, repository_url FROM projects \
         WHERE forge = {forge_name} AND repository_url IS NOT NULL AND forge_installation IS NOT NULL"
    )
    .select()
    .await?;
    let own = own_gitlab.trim_end_matches('/').to_ascii_lowercase();
    let mut out = Vec::new();
    for row in rows {
        let (organization_id, repository_url): (i64, String) =
            (row.try_get("organization_id")?, row.try_get("repository_url")?);
        let site = match forge {
            ForgeKind::Github => String::new(),
            ForgeKind::Gitlab => match Repository::parse_gitlab(&repository_url) {
                Some(r) if r.site_url().to_ascii_lowercase() != own => r.site_url().to_ascii_lowercase(),
                Some(_) => String::new(),
                None => continue,
            },
        };
        out.push(LinkedProject { organization_id, repository_url, site });
    }
    Ok(out)
}

/// Each organization's role from the person's permissions on its linked repositories: the highest one wins.
fn grants_from(projects: &[&LinkedProject], permissions: &HashMap<String, Permission>) -> HashMap<i64, Role> {
    let mut grants: HashMap<i64, Role> = HashMap::new();
    for p in projects {
        if let Some(permission) = permissions.get(&p.repository_url.to_lowercase()) {
            let role = permission.role();
            let entry = grants.entry(p.organization_id).or_insert(role);
            *entry = (*entry).max(role);
        }
    }
    grants
}

/// Apply a sign-in's grants: add or change the forge's memberships, and remove the forge's memberships in scope that
/// it no longer grants. Returns how many changed.
///
/// # Errors
/// On a database error.
pub async fn apply(
    user_id: i64,
    forge: ForgeKind,
    site: &str,
    repositories: &[(Repository, Permission)],
    own_gitlab: &str,
) -> laravel::Result<usize> {
    let permissions: HashMap<String, Permission> =
        repositories.iter().map(|(r, p)| (r.url.to_lowercase(), *p)).collect();
    let all = linked_projects(forge, own_gitlab).await?;
    let here: Vec<&LinkedProject> = all.iter().filter(|p| p.site == site).collect();
    let elsewhere: HashSet<i64> = all.iter().filter(|p| p.site != site).map(|p| p.organization_id).collect();
    let grants = grants_from(&here, &permissions);

    let source = forge.as_str();
    let rows =
        db::query!("SELECT organization_id, role, source FROM memberships WHERE user_id = {user_id}").select().await?;
    let mut existing: HashMap<i64, (String, String)> = HashMap::new();
    for row in rows {
        existing.insert(row.try_get("organization_id")?, (row.try_get("role")?, row.try_get("source")?));
    }
    let mut changed = 0;
    for (org, role) in &grants {
        let (org, role_name) = (*org, role.as_str());
        match existing.get(&org) {
            Some((current, src)) if src == source => {
                db::query!(
                    "UPDATE memberships SET role = {role_name}, synced_at = now(), updated_at = now() \
                     WHERE organization_id = {org} AND user_id = {user_id}"
                )
                .update()
                .await?;
                if current != role_name {
                    changed += 1;
                    MembershipChanged { organization_id: org, user_id, role: Some(*role) }.dispatch().await?;
                }
            }
            // Invited, made at sign-up, or added by staff: the forge doesn't change it
            Some(_) => {}
            None => {
                db::query!(
                    "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
                     VALUES ({org}, {user_id}, {role_name}, {source}, now(), now(), now())"
                )
                .insert()
                .await?;
                changed += 1;
                MembershipChanged { organization_id: org, user_id, role: Some(*role) }.dispatch().await?;
            }
        }
    }
    for (org, (_, src)) in &existing {
        let org = *org;
        if src == source && !elsewhere.contains(&org) && !grants.contains_key(&org) {
            db::query!("DELETE FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
                .delete()
                .await?;
            changed += 1;
            MembershipChanged { organization_id: org, user_id, role: None }.dispatch().await?;
        }
    }
    Ok(changed)
}

/// VisualCI's own GitLab (`VISUALCI_GITLAB_URL`, default gitlab.com): its projects' memberships are decided by
/// sign-ins there, like github.com's.
#[derive(Clone, Debug, laravel::config::Section)]
pub struct OwnGitlab {
    #[env("VISUALCI_GITLAB_URL", default = "https://gitlab.com")]
    pub url: String,
}

/// After a sign-in: memberships follow the repositories the forge says they can reach.
#[listener]
pub async fn follow_the_forge(
    event: Event<SignedIn>,
    gitlab: laravel::config::Section<OwnGitlab>,
) -> laravel::Result<()> {
    apply(event.user_id, event.forge, &event.site, &event.repositories, &gitlab.url).await?;
    Ok(())
}
