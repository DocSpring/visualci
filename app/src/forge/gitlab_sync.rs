//! The hourly sync's GitLab part (sc-8900, the forge side), ported from today's `forge:sync`: everyone's
//! GitLab-derived memberships are rechecked from each linked GitLab project's members (through VisualCI's bot, or the
//! project's own access token on an organization's instance), so access lost without a webhook goes within the hour.
//! A site where some linked project can't be read changes nobody's memberships that run: a partial answer would drop
//! people.
//!
//! The bot's token is checked too: GitLab tokens last at most a year, and an expired one stops every status, note and
//! access check, so the sync's heartbeat fails a month ahead.

use std::collections::HashMap;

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
    /// Sites whose projects couldn't all be read, so nobody there changed.
    pub failed_sites: Vec<String>,
}

/// Each site's linked projects as VisualCI reaches them: site ('' for gitlab.com) -> (base, token, repository).
async fn linked_by_site() -> laravel::Result<HashMap<String, Vec<(String, String, Repository)>>> {
    let projects: Vec<Project> = db::query!(
        "SELECT * FROM projects WHERE forge = 'gitlab' AND repository_id IS NOT NULL \
           AND forge_installation IS NOT NULL ORDER BY id"
    )
    .select_as()
    .await?;
    let mut sites: HashMap<String, Vec<(String, String, Repository)>> = HashMap::new();
    for project in &projects {
        if let Some((base, token, repository)) = super::gitlab_hooks::access(project).await? {
            let list = sites.entry(gitlab::site_of(&base)).or_default();
            if !list.iter().any(|(_, _, r)| r.id == repository.id) {
                list.push((base, token, repository));
            }
        }
    }
    Ok(sites)
}

/// GitLab user ID -> the linked repositories they're a member of on this site, with their permission.
async fn reach(
    projects: &[(String, String, Repository)],
) -> laravel::Result<HashMap<String, Vec<(Repository, Permission)>>> {
    let mut people: HashMap<String, Vec<(Repository, Permission)>> = HashMap::new();
    for (base, token, repository) in projects {
        let id = repository.id.clone().unwrap_or_default();
        for member in gitlab::members(base, token, &id).await? {
            let (Some(user), Some(permission)) = (
                member["id"].as_i64().map(|i| i.to_string()),
                member["access_level"].as_i64().and_then(gitlab::permission_from_level),
            ) else {
                continue;
            };
            people.entry(user).or_default().push((repository.clone(), permission));
        }
    }
    Ok(people)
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
        let people = match reach(projects).await {
            Ok(people) => people,
            Err(e) => {
                tracing::warn!(site, error = %e, "GitLab sync: couldn't read every linked project's members");
                synced.failed_sites.push(if site.is_empty() { "gitlab.com".to_string() } else { site.clone() });
                continue;
            }
        };
        let rows = db::query!("SELECT user_id, forge_user_id FROM identities WHERE forge = 'gitlab' AND site = {site}")
            .select()
            .await?;
        for row in rows {
            let (user_id, forge_user): (i64, String) = (row.try_get("user_id")?, row.try_get("forge_user_id")?);
            let list = people.get(&forge_user).cloned().unwrap_or_default();
            synced.changed += crate::auth::memberships::apply(user_id, ForgeKind::Gitlab, site, &list).await?;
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
