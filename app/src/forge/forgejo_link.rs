//! Linking a project to a Forgejo repository (sc-8518), for `link::link_repository`.
//!
//! On Codeberg (or the Forgejo `VISUALCI_FORGEJO_URL` names) VisualCI's bot must be a collaborator with Write access.
//! On a Forgejo an organization added (`forge::instances`), the organization makes a user of its own for VisualCI
//! there, and its admin pastes that user's token, which is sealed. Either way the person linking must be an admin of
//! the repository: Forgejo shows their permission only to them, so it's read with their own sign-in
//! (`forgejo_access::permission`).

use super::link::{Reached, bad};
use super::{Repository, forgejo, forgejo_access};
use crate::config::Forgejo;

/// What the bot or token can see of a repository, or nothing when the server didn't answer (logged: the link goes
/// ahead, and the hourly sync reads them again).
async fn facts(base: &str, token: &str, repository: &Repository) -> Option<forgejo::RepoFacts> {
    match forgejo::repo(base, token, &repository.path).await {
        Ok(repo) => repo.as_ref().and_then(forgejo::facts_of),
        Err(e) => {
            tracing::warn!(repo = repository.path, error = %e, "reading the repository's ID and visibility");
            None
        }
    }
}

/// How VisualCI reaches `repository` and `user_id`'s permission on it, with the pasted token sealed (and its expiry
/// date, which Forgejo's tokens don't have) for a repository on an organization's own server.
///
/// # Errors
/// 400s saying what's missing; forge and database errors.
pub(crate) async fn reach(
    repository: &Repository,
    instance: Option<&super::instances::Instance>,
    token: Option<&str>,
    user_id: i64,
) -> laravel::Result<(Reached, Option<(String, Option<String>)>)> {
    let path = repository.path.as_str();
    let (base, token, installation, sealed) = match instance {
        None => {
            let config = laravel::config();
            let forgejo = config.get::<Forgejo>().filter(|f| f.bot_token.as_deref().is_some_and(|t| !t.is_empty()));
            let Some(forgejo) = forgejo else {
                return Err(bad(format!("{} isn't set up on this server", forgejo::name())));
            };
            let base = forgejo.url.trim_end_matches('/').to_string();
            let token = forgejo.bot_token.clone().unwrap_or_default();
            let Some(installation) = forgejo::installation_for(&base, &token, path).await? else {
                return Err(bad(format!(
                    "VisualCI can't reach {path} on {} yet: {}",
                    forgejo::name(),
                    forgejo::install_hint(&base, &forgejo.bot_username, path)
                )));
            };
            (base, token, installation, None)
        }
        Some(instance) => {
            let base = instance.base_url.clone();
            let token = token.map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| {
                bad(format!(
                    "add an access token for {path}: from a user you made for VisualCI on {base}, with the \
                     write:repository, write:issue and read:user permissions, who is a collaborator with Write access \
                     (an admin, to let VisualCI add its webhook)"
                ))
            })?;
            if forgejo::me(&base, token).await.is_err() {
                return Err(bad(format!("{base} doesn't accept that token: it needs the read:user permission")));
            }
            if forgejo::installation_for(&base, token, path).await?.is_none() {
                return Err(bad(format!(
                    "VisualCI can't reach {path} on {base} with that token: its user needs Write access to it"
                )));
            }
            let sealed = laravel::crypt::encrypt_string(token).map_err(|e| laravel::Error::msg(e.to_string()))?;
            (base, token.to_string(), super::gitlab_access::TOKEN.to_string(), Some((sealed, None)))
        }
    };
    let site = forgejo::site_of(&base);
    let permission = forgejo_access::permission(user_id, &site, path).await?.map_err(bad)?;
    let facts = facts(&base, &token, repository).await;
    let reached = Reached {
        installation,
        permission,
        repository_id: facts.as_ref().map(|f| f.id.clone()),
        public: facts.as_ref().map(|f| f.public),
        default_branch: facts.map(|f| f.default_branch),
    };
    Ok((reached, sealed))
}
