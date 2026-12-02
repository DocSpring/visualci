//! The hourly sync's GitLab part (sc-8900, the forge side), ported from today's `forge:sync`: everyone's
//! GitLab-derived memberships are rechecked from each linked GitLab project's members (through VisualCI's bot, or the
//! project's own access token on an organization's instance), so access lost without a webhook goes within the hour.
//! A linked project that can't be read this time (its token revoked, its GitLab down) holds back only the memberships
//! of the organizations linking it: another organization's revoked token doesn't stop everyone else's sync.
//!
//! The bot's token is checked too: GitLab tokens last at most a year, and an expired one stops every status, note and
//! access check, so the sync's heartbeat fails a month ahead.

use std::collections::{HashMap, HashSet};

use laravel::db;

use super::gitlab::{self, GitlabBot, GitlabConfig};
use super::{ForgeKind, Permission, Repository};
use crate::models::Project;

/// How many days before the GitLab bot's token expires the sync's heartbeat starts failing.
pub const BOT_TOKEN_WARN_DAYS: i64 = 30;

/// What a GitLab sync did.
#[derive(Debug, Default)]
pub struct Synced {
    pub people: usize,
    pub changed: usize,
    /// Linked repositories that couldn't be read (their URLs): their organizations' memberships stayed as they were.
    pub failed: Vec<String>,
}

/// A linked project as VisualCI reaches it: its organization, base URL, token and repository.
struct Reached {
    organization_id: i64,
    base: String,
    token: String,
    repository: Repository,
}

/// Each site's linked projects as VisualCI reaches them, by site ('' for gitlab.com).
async fn linked_by_site() -> laravel::Result<HashMap<String, Vec<Reached>>> {
    let projects: Vec<Project> = db::query!(
        "SELECT * FROM projects WHERE forge = 'gitlab' AND repository_id IS NOT NULL \
           AND forge_installation IS NOT NULL ORDER BY id"
    )
    .select_as()
    .await?;
    let mut sites: HashMap<String, Vec<Reached>> = HashMap::new();
    for project in &projects {
        if let Some((base, token, repository)) = super::gitlab_hooks::access(project).await? {
            let organization_id = project.organization_id;
            sites.entry(gitlab::site_of(&base)).or_default().push(Reached { organization_id, base, token, repository });
        }
    }
    Ok(sites)
}

/// Who can reach this site's linked repositories, read once each (through the first project whose token works: one
/// organization's revoked token doesn't hide a repository another reaches): GitLab user ID -> the repositories they're
/// a member of, with their permission. Also the organizations linking a repository nobody could read, whose
/// memberships stay as they are, and those repositories' URLs.
async fn reach(projects: &[Reached]) -> (HashMap<String, Vec<(Repository, Permission)>>, HashSet<i64>, Vec<String>) {
    let mut people: HashMap<String, Vec<(Repository, Permission)>> = HashMap::new();
    let mut read: HashSet<Option<String>> = HashSet::new();
    let mut unread: HashMap<Option<String>, String> = HashMap::new();
    for p in projects {
        let key = p.repository.id.clone();
        if read.contains(&key) {
            continue;
        }
        let members = match gitlab::members(&p.base, &p.token, key.as_deref().unwrap_or_default()).await {
            Ok(members) => members,
            Err(e) => {
                tracing::warn!(repo = p.repository.url, error = %e, "GitLab sync: couldn't read a project's members");
                unread.insert(key, p.repository.url.clone());
                continue;
            }
        };
        unread.remove(&key);
        read.insert(key);
        for member in members {
            let (Some(user), Some(permission)) = (
                member["id"].as_i64().map(|i| i.to_string()),
                member["access_level"].as_i64().and_then(gitlab::permission_from_level),
            ) else {
                continue;
            };
            people.entry(user).or_default().push((p.repository.clone(), permission));
        }
    }
    let keep = projects.iter().filter(|p| unread.contains_key(&p.repository.id)).map(|p| p.organization_id).collect();
    (people, keep, unread.into_values().collect())
}

/// Recheck everyone signed in with a GitLab.
///
/// # Errors
/// On a database error (a GitLab failing is a failed site).
pub async fn sync_gitlab() -> laravel::Result<Synced> {
    let mut sites = linked_by_site().await?;
    let identity_sites: Vec<String> = db::query!("SELECT DISTINCT site FROM identities WHERE forge = 'gitlab'")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("site"))
        .collect::<Result<_, _>>()?;
    for site in identity_sites {
        sites.entry(site).or_default();
    }
    let mut synced = Synced::default();
    for (site, projects) in &sites {
        let (people, keep, failed) = reach(projects).await;
        synced.failed.extend(failed);
        let rows = db::query!("SELECT user_id, forge_user_id FROM identities WHERE forge = 'gitlab' AND site = {site}")
            .select()
            .await?;
        for row in rows {
            let (user_id, forge_user): (i64, String) = (row.try_get("user_id")?, row.try_get("forge_user_id")?);
            let list = people.get(&forge_user).cloned().unwrap_or_default();
            synced.changed +=
                crate::auth::memberships::apply_keeping(user_id, ForgeKind::Gitlab, site, &list, &keep).await?;
            synced.people += 1;
        }
    }
    Ok(synced)
}

/// What's wrong with the GitLab bot's token, for the heartbeat: expiring within [`BOT_TOKEN_WARN_DAYS`], revoked, or
/// unknown to GitLab. `None` when it's fine, or no bot is set up.
pub async fn bot_token_problem() -> Option<String> {
    let config = laravel::config();
    let token = config.get::<GitlabBot>()?.token.clone()?;
    let base = config.get::<GitlabConfig>()?.url.trim_end_matches('/').to_string();
    match gitlab::token_days_left(&base, &token).await {
        Ok(Some(days)) if days < BOT_TOKEN_WARN_DAYS => Some(format!(
            "the GitLab bot's token expires in {days} days: make a new one (1Password visualci-gitlab-bot-token)"
        )),
        Ok(_) => None,
        Err(e) => Some(format!("the GitLab bot's token: {e}")),
    }
}
