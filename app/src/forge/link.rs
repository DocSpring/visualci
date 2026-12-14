//! Linking a project to its repository (sc-8900, the forge side), ported from today's `access::link_repository`.
//!
//! A link is what lets VisualCI post a project's checks and pull request comments, and what its open source status is
//! checked against, so only an admin or maintainer of the repository on the forge may make one: someone else's
//! repository can't be given checks or access. A repository has one project, its suites named builds in it; a
//! maintainer can move it from another organization's project, whose admins are told.
//!
//! GitHub needs the VisualCI GitHub App installed on the repository; GitLab (gitlab.com, or the instance
//! `VISUALCI_GITLAB_URL` names) needs VisualCI's bot as a Developer on the project. A project on a GitLab the
//! organization added (`forge::instances`) links with an access token its admin pastes, sealed, whose scopes GitLab
//! must show to be no more than VisualCI needs (`forge::gitlab_access`).

use laravel::db;

use super::github_app;
use super::gitlab;
use super::{ForgeKind, Permission, Repository};
use crate::config::GithubApp;
use crate::config::{Forgejo, Gitlab};
use crate::models::{Project, User};
use crate::notify::{self, Kind, To};

pub(crate) fn bad(message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(400, message.into())
}

/// What linking learns from the forge: how VisualCI reaches the repository, the person's permission on it, and the
/// forge's permanent ID for it.
pub(crate) struct Reached {
    pub(crate) installation: String,
    pub(crate) permission: Option<Permission>,
    pub(crate) repository_id: Option<String>,
    /// Whether GitLab or Forgejo says the repository is public. GitHub's visibility is checked after linking
    /// (`open_source::refresh`).
    pub(crate) public: Option<bool>,
    /// GitLab's or Forgejo's default branch for the repository. GitHub's is read after linking too, by the same check.
    pub(crate) default_branch: Option<String>,
}

/// Link `project` to the repository at `url` for `by`, or unlink it when `url` is empty. Returns the project as it is
/// now. `token` is the access token for a project on one of the organization's GitLabs. `move_link` moves a repository
/// linked in another organization here; without it that's refused, naming the organization.
///
/// Errors are 400s that say what's missing: the forge isn't set up on this server, the URL isn't a repository
/// VisualCI knows, the App or bot can't reach it, `by` hasn't signed in with that forge, or isn't an admin or
/// maintainer of it there. The caller checks that `by` is an admin of the project's organization.
///
/// # Errors
/// Those; forge and database errors.
pub async fn link_repository(
    project: Project,
    by: &User,
    url: &str,
    token: Option<&str>,
    move_link: bool,
) -> laravel::Result<Project> {
    let config = laravel::config();
    let github = config.get::<GithubApp>().cloned().ok_or_else(|| laravel::Error::msg("no GitHub App config"))?;
    let id = project.id;
    if url.trim().is_empty() {
        db::query!(
            "UPDATE projects SET forge = NULL, repository_url = NULL, repository_id = NULL, forge_installation = NULL, \
               forge_token_enc = NULL, forge_token_expires_on = NULL, forge_webhook_at = NULL, gitlab_webhook_secret_enc = NULL, gitlab_pending_url = NULL, link_lost = NULL, link_lost_reason = NULL, updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
        // Unlinked: a project without a public repository can't stay public
        super::open_source::refresh(&github, id).await?;
        return reload(id).await;
    }
    let unknown = || {
        bad(format!(
            "{url:?} isn't a repository URL VisualCI knows: https://github.com/owner/name, \
             https://gitlab.com/group/project, https://codeberg.org/owner/name, or a repository on a GitLab or \
             Forgejo this organization added"
        ))
    };
    // A repository on GitHub or VisualCI's GitLab, else a project on one of the organization's GitLabs
    let own_gitlab = config.get::<Gitlab>().map(|g| g.url.trim_end_matches('/').to_ascii_lowercase());
    let own_forgejo = config.get::<Forgejo>().map(|f| f.url.trim_end_matches('/').to_ascii_lowercase());
    let ours = |r: &Repository| {
        let site = Some(r.site_url().to_ascii_lowercase());
        match r.forge {
            ForgeKind::Github => true,
            ForgeKind::Gitlab => own_gitlab == site,
            ForgeKind::Forgejo => own_forgejo == site,
        }
    };
    let (repository, instance) = match Repository::parse(url) {
        Some(r) if ours(&r) => (r, None),
        // VisualCI's own Forgejo, when it isn't Codeberg
        _ if let Some(r) = Repository::parse_forgejo(url).filter(|r| ours(r)) => (r, None),
        parsed => {
            let r = parsed.or_else(|| Repository::parse_gitlab(url)).ok_or_else(unknown)?;
            let instance = super::instances::for_site(project.organization_id, r.site_url()).await?;
            let instance = instance.ok_or_else(unknown)?;
            let r = match instance.forge {
                ForgeKind::Forgejo => Repository::parse_forgejo(url).ok_or_else(unknown)?,
                _ => r,
            };
            (r, Some(instance))
        }
    };
    let label = repository.forge.label();
    let mut sealed: Option<(String, Option<String>)> = None;
    let identity = |site: &str| identity_of(by.id, repository.forge, site.to_string());
    let reached = match repository.forge {
        ForgeKind::Github => {
            if !github_app::configured(&github) {
                return Err(bad(format!("{label} isn't set up on this server")));
            }
            let Some(installation) = github_app::installation_for(&github, &repository.path).await? else {
                return Err(bad(format!(
                    "VisualCI can't reach {} on {label} yet: install the VisualCI GitHub App on it at {}, then link it",
                    repository.path,
                    github_app::install_url()
                )));
            };
            let forge_user = identity("").await?.ok_or_else(|| signed_out(label, &repository))?;
            let permission = github_app::permission(&github, &repository.path, &installation, &forge_user).await?;
            let token = github_app::installation_token(&github, &installation).await?;
            let repository_id = github_app::repository_id(&token, &repository.path).await.unwrap_or_else(|e| {
                tracing::warn!(repo = repository.path, error = %e, "reading the repository's ID");
                None
            });
            Reached { installation, permission, repository_id, public: None, default_branch: None }
        }
        ForgeKind::Gitlab if let Some(instance) = &instance => {
            let (reached, token) = by_token(instance, &repository, token, by.id).await?;
            sealed = Some(token);
            reached
        }
        ForgeKind::Gitlab => {
            let Some(gitlab) = config.get::<Gitlab>() else {
                return Err(bad(format!("{label} isn't set up on this server")));
            };
            let base = gitlab.url.trim_end_matches('/');
            // A project on another GitLab is one an organization added: not ported yet
            let (true, Some(token)) = (repository.site_url().eq_ignore_ascii_case(base), gitlab.bot_token.as_deref())
            else {
                return Err(bad(format!("{label} isn't set up on this server")));
            };
            let Some(installation) = gitlab::installation_for(base, token, &repository.path).await? else {
                return Err(bad(format!(
                    "VisualCI can't reach {} on {label} yet: {}",
                    repository.path,
                    gitlab::install_hint(base, &gitlab.bot_username, &repository.path)
                )));
            };
            let forge_user = identity(&gitlab::site_of(base)).await?.ok_or_else(|| signed_out(label, &repository))?;
            let permission = gitlab::permission(base, token, &repository.path, &forge_user).await?;
            let facts = facts(base, token, &repository).await;
            Reached {
                installation,
                permission,
                repository_id: facts.clone().map(|f| f.id),
                public: facts.clone().map(|f| f.public),
                default_branch: facts.map(|f| f.default_branch),
            }
        }
        ForgeKind::Forgejo => {
            let (reached, token) = super::forgejo_link::reach(&repository, instance.as_ref(), token, by.id).await?;
            sealed = token;
            reached
        }
    };
    if !reached.permission.is_some_and(|p| p >= Permission::Maintain) {
        return Err(bad(format!(
            "only an admin or maintainer of {} on {label} can link it (you're {})",
            repository.path,
            reached.permission.map_or("not a collaborator".to_string(), |p| format!("{p:?}").to_lowercase())
        )));
    }
    let repository = repository.with_id(reached.repository_id.clone());
    // Before a move, so another organization isn't told its link moved here when this one refuses
    if let Some(other) = linked_to(&repository, id, Some(project.organization_id)).await? {
        return Err(already_linked(&other));
    }
    let elsewhere = linked_elsewhere(&repository, project.organization_id).await?;
    if !elsewhere.is_empty() {
        if !move_link {
            return Err(laravel::Error::new(400, refusal(&repository, &elsewhere).await?));
        }
        move_links_here(&github, &elsewhere, &repository, project.organization_id, by).await?;
    }
    if let Some(other) = linked_to(&repository, id, None).await? {
        return Err(already_linked(&other));
    }
    let (public, default_branch) = (reached.public, reached.default_branch);
    let (forge, repo_url, repo_id, installation, user_id) =
        (repository.forge.as_str(), repository.url.clone(), reached.repository_id, reached.installation, by.id);
    let (token_enc, expires_on) = sealed.map_or((None, None), |(t, e)| (Some(t), e));
    let linked = db::query!(
        "UPDATE projects SET forge = {forge}, repository_url = {repo_url}, repository_id = {repo_id}, \
           forge_installation = {installation}, forge_token_enc = {token_enc}, \
           forge_token_expires_on = {expires_on}::date, forge_token_warned_on = NULL, forge_webhook_at = NULL, gitlab_webhook_secret_enc = NULL, gitlab_pending_url = NULL, \
           linked_by = {user_id}, link_lost = NULL, link_lost_reason = NULL, updated_at = now() WHERE id = {id}"
    )
    .update()
    .await;
    match linked {
        Ok(_) => {}
        // Another request linked it between the check and the update (`projects_repository_id_live`)
        Err(e) if crate::domain::projects::is_unique_violation(&e) => {
            let other = linked_to(&repository, id, None).await?.unwrap_or_else(|| "another project".to_string());
            return Err(already_linked(&other));
        }
        Err(e) => return Err(e),
    }
    tracing::info!(project_id = id, repo = repository.path, by = by.id, "repository linked");
    // Linking checks the repository at once: public or not, and whether it's open source. The project follows its
    // visibility (a GitLab project's, from what GitLab said above).
    super::open_source::refresh(&github, id).await?;
    if let Some(public) = public {
        super::visibility::follow_repository(id, public).await?;
    }
    if let Some(branch) = default_branch {
        super::default_branch::follow(id, &branch).await?;
    }
    reload(id).await
}

/// A GitLab project's ID and visibility, or nothing when GitLab didn't answer (logged: the link goes ahead, and the
/// hourly sync reads them again).
async fn facts(base: &str, token: &str, repository: &Repository) -> Option<gitlab::ProjectFacts> {
    gitlab::project_facts(base, token, &repository.path).await.unwrap_or_else(|e| {
        tracing::warn!(repo = repository.path, error = %e, "reading the repository's ID and visibility");
        None
    })
}

async fn reload(id: i64) -> laravel::Result<Project> {
    Project::find(id).await?.ok_or_else(|| laravel::abort(404))
}

fn signed_out(label: &str, repository: &Repository) -> laravel::Error {
    bad(format!("sign in with {label} first, to show you can manage {}", repository.path))
}

/// A project on one of the organization's GitLabs, reached with the access token its admin pasted: GitLab must show
/// the token is live, has the `api` scope and nothing VisualCI doesn't need, and reaches the project as a Developer or
/// more; and the person must have signed in with that GitLab. Returns what linking learned, and the token sealed with
/// its expiry date.
async fn by_token(
    instance: &super::instances::Instance,
    repository: &Repository,
    token: Option<&str>,
    user_id: i64,
) -> laravel::Result<(Reached, (String, Option<String>))> {
    let base = instance.base_url.as_str();
    let token = token.map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| {
        bad(format!(
            "add an access token for {} (a project or group access token with the api scope and the Developer role, \
             or Maintainer to let VisualCI add its webhook)",
            repository.path
        ))
    })?;
    let checked = super::gitlab_access::check_token(base, token).await?.map_err(bad)?;
    if !gitlab::bot_level(base, token, &repository.path).await?.is_some_and(|l| l >= 30) {
        return Err(bad(format!(
            "VisualCI can't reach {} on {base} with that token: it needs at least the Developer role on the project",
            repository.path
        )));
    }
    let forge_user = identity_of(user_id, ForgeKind::Gitlab, gitlab::site_of(base))
        .await?
        .ok_or_else(|| bad(format!("sign in with {base} first, to show you can manage {}", repository.path)))?;
    let permission = gitlab::permission(base, token, &repository.path, &forge_user).await?;
    let facts = facts(base, token, repository).await;
    let sealed = laravel::crypt::encrypt_string(token).map_err(|e| laravel::Error::msg(e.to_string()))?;
    let (repository_id, public) = (facts.clone().map(|f| f.id), facts.clone().map(|f| f.public));
    let default_branch = facts.map(|f| f.default_branch);
    let installation = super::gitlab_access::TOKEN.to_string();
    let reached = Reached { installation, permission, repository_id, public, default_branch };
    Ok((reached, (sealed, checked.expires_on)))
}

/// The person's permanent user ID on a forge (`site` is '' for github.com and gitlab.com).
pub(crate) async fn identity_of(user_id: i64, forge: ForgeKind, site: String) -> laravel::Result<Option<String>> {
    let forge = forge.as_str();
    db::query!(
        "SELECT forge_user_id FROM identities WHERE user_id = {user_id} AND forge = {forge} AND site = {site} \
         ORDER BY id LIMIT 1"
    )
    .scalar()
    .await
}

/// The live project (`org/project`) other than `project_id` linking the repository, in `organization_id` when given: a repository has one project, its
/// suites named builds in it (two projects would post the same check names on one commit). By the forge's ID when it's
/// known, and by URL for links whose ID isn't known yet, as [`linked_elsewhere`].
async fn linked_to(
    repository: &Repository,
    project_id: i64,
    organization_id: Option<i64>,
) -> laravel::Result<Option<String>> {
    let (forge, url, repo_id) = (repository.forge.as_str(), repository.url.to_lowercase(), repository.id.clone());
    db::query!(
        "SELECT o.slug || '/' || p.slug FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE p.forge = {forge} AND p.id <> {project_id} AND p.deleted_at IS NULL \
           AND ({organization_id}::bigint IS NULL OR p.organization_id = {organization_id}) \
           AND ((p.repository_id IS NOT NULL AND p.repository_id = {repo_id}) \
             OR ((p.repository_id IS NULL OR {repo_id}::text IS NULL) AND lower(p.repository_url) = {url})) \
         ORDER BY p.id LIMIT 1"
    )
    .scalar()
    .await
}

/// The repository is on screen where it was typed, so the message names only the project that has it.
fn already_linked(other: &str) -> laravel::Error {
    bad(format!(
        "This repository is already linked to the project {other}. Unlink it there first, or send these snapshots to \
         that project as a named build."
    ))
}

/// A project of another organization that links the repository.
pub struct Elsewhere {
    pub project_id: i64,
    pub slug: String,
    pub organization_id: i64,
}

/// Projects in organizations other than `organization_id` linking this repository: by the forge's ID when it's
/// known, and by URL only for links whose ID isn't known yet. A deleted repository's name taken by a new one (a new
/// ID) isn't the same repository, and its old links mustn't be moved or told.
///
/// # Errors
/// On a database error.
pub async fn linked_elsewhere(repository: &Repository, organization_id: i64) -> laravel::Result<Vec<Elsewhere>> {
    let (forge, url, repo_id) = (repository.forge.as_str(), repository.url.to_lowercase(), repository.id.clone());
    let rows = db::query!(
        "SELECT id, slug, organization_id FROM projects WHERE forge = {forge} AND organization_id <> {organization_id} \
           AND deleted_at IS NULL AND ((repository_id IS NOT NULL AND repository_id = {repo_id}) \
             OR ((repository_id IS NULL OR {repo_id}::text IS NULL) AND lower(repository_url) = {url})) \
         ORDER BY id"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Elsewhere {
                project_id: r.try_get("id")?,
                slug: r.try_get("slug")?,
                organization_id: r.try_get("organization_id")?,
            })
        })
        .collect()
}

/// A link refused because another organization links the repository: `move_link` moves it here. Its message is the
/// API's and the MCP server's; the web app shows its own note from the fields, with a button to move it.
#[derive(Debug)]
pub struct LinkedElsewhere {
    /// The repository's path, `kestrel/web`.
    pub path: String,
    /// The organization that links it, by name, and its slug.
    pub name: String,
    pub slug: Option<String>,
}

impl std::fmt::Display for LinkedElsewhere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let there = self.slug.as_ref().map_or_else(|| self.name.clone(), |slug| format!("{} ({slug})", self.name));
        write!(
            f,
            "{} is linked to {there} on VisualCI, and a repository belongs to one organization. As a maintainer of it, \
             you can move the link here with `move_link`. {there}'s admins get an email saying so.",
            self.path
        )
    }
}

impl std::error::Error for LinkedElsewhere {}

/// Which organization has the repository.
async fn refusal(repository: &Repository, elsewhere: &[Elsewhere]) -> laravel::Result<LinkedElsewhere> {
    let (mut name, mut slug) = ("another organization".to_string(), None);
    if let Some(p) = elsewhere.first() {
        let org = p.organization_id;
        if let Some(r) = db::query!("SELECT name, slug FROM organizations WHERE id = {org}").select_one().await? {
            name = r.try_get::<String>("name")?;
            slug = Some(r.try_get::<String>("slug")?);
        }
    }
    Ok(LinkedElsewhere { path: repository.path.clone(), name, slug })
}

/// Move a repository's links from other organizations' projects to `organization_id`: those projects are unlinked
/// with a notice saying who moved it, and their organizations' admins get an email. The caller has checked, with the
/// forge, that `by` maintains the repository.
async fn move_links_here(
    github: &GithubApp,
    elsewhere: &[Elsewhere],
    repository: &Repository,
    organization_id: i64,
    by: &User,
) -> laravel::Result<()> {
    let to_org: Option<String> =
        db::query!("SELECT name FROM organizations WHERE id = {organization_id}").scalar().await?;
    let to_org = to_org.unwrap_or_default();
    let now = laravel::now().timestamp().as_second();
    for p in elsewhere {
        let (id, from) = (p.project_id, p.organization_id);
        let notice = format!(
            "{} moved {} to {to_org}: a repository belongs to one organization, so this project isn't linked to it any \
             more.",
            by.name, repository.path
        );
        db::query!(
            "UPDATE projects SET forge = NULL, repository_url = NULL, repository_id = NULL, forge_installation = NULL, \
               forge_token_enc = NULL, forge_token_expires_on = NULL, forge_webhook_at = NULL, gitlab_webhook_secret_enc = NULL, gitlab_pending_url = NULL, linked_by = NULL, notice = {notice}, \
               updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
        tracing::info!(repo = repository.path, from, to = organization_id, "repository link moved");
        super::open_source::refresh(github, id).await?;
        let kind = Kind::RepositoryMoved {
            project: p.slug.clone(),
            repository: repository.path.clone(),
            to_org: to_org.clone(),
            by: by.name.clone(),
        };
        notify::queue(&kind, To::Admins(from), None, &format!("repository_moved:{id}:{now}")).await?;
    }
    Ok(())
}
