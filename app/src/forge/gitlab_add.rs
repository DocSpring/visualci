//! Adding a GitLab project from the web app (sc-11968): one URL makes a project and links it, or, when VisualCI's
//! bot can't reach the project yet, makes the project and waits for the bot's invitation (`gitlab_pending_url`).
//! [`check`] tries the link again; the page calls it on "Check again" and when its tab regains focus.
//!
//! The person's Maintainer role is checked through the bot, so it can't be checked before the bot is invited: a
//! waiting project links nothing until [`check`] finds both.

use laravel::db;

use super::link::{identity_of, link_repository};
use super::{ForgeKind, Permission, Repository, gitlab};
use crate::config::Gitlab;
use crate::models::{Project, User};

/// Where an added project stands.
pub enum Added {
    Linked(Project),
    /// The bot can't reach `url` yet: invite it as a Developer, then [`check`].
    Waiting {
        project: Project,
        url: String,
    },
}

/// Why it can't be added, in the reader's words.
pub const NOT_GITLAB: &str = "Not a GitLab project URL";
pub const NOT_MAINTAINER: &str = "You need Maintainer access to add it";
pub const OTHER_GITLAB: &str = "That GitLab isn't added to this organization: an admin adds it in Settings";
pub const NEEDS_TOKEN: &str = "Paste an access token for it, from that GitLab";
pub const SIGNED_OUT: &str = "Sign in with GitLab to add it";
pub const NO_GITLAB: &str = "GitLab isn't set up on this server";
pub const GITLAB_DOWN: &str = "GitLab didn't answer: try again";

/// The GitLab that `url` names, if it's a project on the GitLab VisualCI's bot is on.
fn on_our_gitlab(url: &str) -> Result<(Repository, Gitlab, String), &'static str> {
    // A page of the project copied from the address bar (a branch, a merge request, `?…`, `#…`) names the project
    let url = url.trim();
    let url =
        [url.find("/-/"), url.find('?'), url.find('#')].into_iter().flatten().min().map_or(url, |end| &url[..end]);
    // A user name or password in the address (`ada@gitlab.com`, `evil.com/x@gitlab.com`) isn't a project's URL
    let web = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    if web.is_some_and(|w| w.contains('@')) {
        return Err(NOT_GITLAB);
    }
    let Some(repository) = Repository::parse(url) else {
        // A project URL on a host VisualCI doesn't know is most likely a self-managed GitLab's
        let web = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
        let on_another_host = web.and_then(|w| w.split_once('/')).is_some_and(|(host, path)| {
            let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
            host.contains('.') && !host.ends_with("gitlab.com") && !host.ends_with("github.com") && path.contains('/')
        });
        return Err(if on_another_host { OTHER_GITLAB } else { NOT_GITLAB });
    };
    if repository.forge != ForgeKind::Gitlab {
        return Err(NOT_GITLAB);
    }
    let gitlab = laravel::config().get::<Gitlab>().cloned().filter(|g| g.bot_token.is_some()).ok_or(NO_GITLAB)?;
    let base = gitlab.url.trim_end_matches('/').to_string();
    if !repository.site_url().eq_ignore_ascii_case(&base) {
        return Err(OTHER_GITLAB);
    }
    Ok((repository, gitlab, base))
}

/// [`on_our_gitlab`], for someone signed in with that GitLab.
async fn signed_in_for(url: &str, by: &User) -> laravel::Result<Result<(Repository, Gitlab, String), &'static str>> {
    let found = match on_our_gitlab(url) {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    if identity_of(by.id, ForgeKind::Gitlab, gitlab::site_of(&found.2)).await?.is_none() {
        return Ok(Err(SIGNED_OUT));
    }
    Ok(Ok(found))
}

/// Add the GitLab project at `url` to the organization, for `by` (an admin of it). A project this organization is
/// already waiting on comes back as it is. A project on one of the organization's own GitLabs links with `token`,
/// its access token there (`link_repository` checks it), at once or not at all.
///
/// # Errors
/// Forge and database errors, and `link_repository`'s 400s (linked in another project, say).
pub async fn add(
    organization_id: i64,
    by: &User,
    url: &str,
    token: Option<&str>,
) -> laravel::Result<Result<Added, &'static str>> {
    if let Some(repository) = on_own_gitlab(organization_id, url).await? {
        let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(Err(NEEDS_TOKEN)) };
        return linked_now(organization_id, by, &repository, Some(token)).await.map(Ok);
    }
    let (repository, gitlab, base) = match signed_in_for(url, by).await? {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    let wanted = repository.url.to_lowercase();
    let waiting: Option<i64> = db::query!(
        "SELECT id FROM projects WHERE organization_id = {organization_id} AND deleted_at IS NULL \
           AND lower(gitlab_pending_url) = {wanted} ORDER BY id LIMIT 1"
    )
    .scalar()
    .await?;
    if let Some(project) = match waiting {
        Some(id) => Project::find(id).await?,
        None => None,
    } {
        return Ok(Ok(Added::Waiting { project, url: repository.url }));
    }
    let Some(reachable) = reached(reach(&gitlab, &base, &repository, by).await) else { return Ok(Err(GITLAB_DOWN)) };
    match reachable {
        Some(false) => Ok(Err(NOT_MAINTAINER)),
        Some(true) => linked_now(organization_id, by, &repository, None).await.map(Ok),
        None => {
            let project = new_project_for(organization_id, &repository).await?;
            let (id, pending) = (project.id, repository.url.clone());
            db::query!("UPDATE projects SET gitlab_pending_url = {pending} WHERE id = {id}").update().await?;
            Ok(Ok(Added::Waiting { project, url: repository.url }))
        }
    }
}

/// A new project named after the repository (`web`, else `web-2` and on).
pub(crate) async fn new_project_for(organization_id: i64, repository: &Repository) -> laravel::Result<Project> {
    let name = repository.path.rsplit('/').next().unwrap_or(&repository.path).to_string();
    super::installations::new_project(organization_id, &name).await?.ok_or_else(|| {
        laravel::abort_with(
            400,
            format!("Every project name from {name} to {name}-20 is taken: rename one, then add it"),
        )
    })
}

/// The project `url` names, when it's on one of the organization's own GitLabs (`forge::instances`).
async fn on_own_gitlab(organization_id: i64, url: &str) -> laravel::Result<Option<Repository>> {
    let url = url.trim();
    let url =
        [url.find("/-/"), url.find('?'), url.find('#')].into_iter().flatten().min().map_or(url, |end| &url[..end]);
    let web = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    let Some(repository) = Repository::parse_gitlab(url).filter(|_| web.is_some_and(|w| !w.contains('@'))) else {
        return Ok(None);
    };
    let added = super::instances::for_site(organization_id, repository.site_url()).await?;
    Ok(added.map(|_| repository))
}

/// A new project linked to `repository` with `token`, or nothing: a refused link takes its project with it.
pub(crate) async fn linked_now(
    organization_id: i64,
    by: &User,
    repository: &Repository,
    token: Option<&str>,
) -> laravel::Result<Added> {
    let project = new_project_for(organization_id, repository).await?;
    let id = project.id;
    match link_repository(project, by, &repository.url, token, false).await {
        Ok(linked) => Ok(Added::Linked(linked)),
        Err(e) => {
            // Made a moment ago for this link, with nothing in it: it goes with the refusal
            db::query!("DELETE FROM projects WHERE id = {id}").delete().await?;
            Err(e)
        }
    }
}

/// Try a waiting project's link again: linked once the bot reaches it and `by` maintains it there.
///
/// # Errors
/// As [`add`]; a project that isn't waiting is a 400.
pub async fn check(project: Project, by: &User) -> laravel::Result<Result<Added, &'static str>> {
    let Some(url) = pending_url(project.id).await? else {
        return Err(laravel::abort_with(400, "This project isn't waiting for VisualCI's bot"));
    };
    let (repository, gitlab, base) = match signed_in_for(&url, by).await? {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    let Some(reachable) = reached(reach(&gitlab, &base, &repository, by).await) else { return Ok(Err(GITLAB_DOWN)) };
    match reachable {
        None => Ok(Ok(Added::Waiting { project, url })),
        Some(false) => Ok(Err(NOT_MAINTAINER)),
        // link_repository clears gitlab_pending_url
        Some(true) => Ok(Ok(Added::Linked(link_repository(project, by, &url, None, false).await?))),
    }
}

/// [`reach`]'s answer, or `None` (logged) when GitLab failed.
fn reached(answer: laravel::Result<Option<bool>>) -> Option<Option<bool>> {
    answer.map_err(|e| tracing::warn!(error = %e, "GitLab failed while adding a project")).ok()
}

/// `None` when the bot can't reach the project yet; else whether `by` is its Maintainer or Owner. GitLab failing
/// (the bot's token refused, a rate limit, an outage) is logged, and the person told to try again.
async fn reach(gitlab: &Gitlab, base: &str, repository: &Repository, by: &User) -> laravel::Result<Option<bool>> {
    let token = gitlab.bot_token.as_deref().unwrap_or_default();
    if gitlab::installation_for(base, token, &repository.path).await?.is_none() {
        return Ok(None);
    }
    let Some(forge_user) = identity_of(by.id, ForgeKind::Gitlab, gitlab::site_of(base)).await? else {
        return Ok(Some(false));
    };
    let permission = gitlab::permission(base, token, &repository.path, &forge_user).await?;
    Ok(Some(permission.is_some_and(|p| p >= Permission::Maintain)))
}

/// The GitLab project a project is waiting on, if it is.
///
/// # Errors
/// On a database error.
pub async fn pending_url(project_id: i64) -> laravel::Result<Option<String>> {
    Ok(db::query!("SELECT gitlab_pending_url FROM projects WHERE id = {project_id}").scalar().await?.flatten())
}
