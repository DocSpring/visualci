//! Which project a GitHub Actions run's ID token builds in (`forge::github_oidc`): the live project linked to the
//! token's repository by its id, or on a team's first run, a project made for it.
//!
//! A first run is one where no live project has the repository's id. Its project is made when every one of these
//! holds:
//!
//! - VisualCI's GitHub App is installed on the repository's owner (the token's `repository_owner_id`);
//! - that installation is set up for exactly one VisualCI organization;
//! - GitHub says the installation can see the repository by its id, with that owner.
//!
//! The project is made only after the run passes `github_oidc::bind`, so never for a fork's pull request or for an
//! event people outside the repository can start. It's made the way the repository picker makes one
//! (`installations::add_one`): named after the repository, with the organization's defaults, and linked as an admin of
//! the organization who maintains the repository on GitHub, through the same checks. Anything less clear is refused
//! with the next step and a link to the picker. A refusal that took GitHub calls is remembered for
//! [`REFUSAL_SECONDS`], since every job of every run asks.

use laravel::db;
use serde_json::Value;

use super::fork_uploads::{Refused, pick_linked, refused};
use super::github_oidc::{Claims, remembered};
use super::{Repository, github_app, installations};
use crate::config::GithubApp;
use crate::models::{Project, User};

/// How long a first run's refusal to make a project is remembered for the repository.
pub const REFUSAL_SECONDS: i64 = 300;

/// The project a run builds in.
pub enum Target {
    /// The live project linked to the repository.
    Linked(Box<Project>),
    /// None yet: one is made in this organization once the run is bound ([`create`]).
    FirstRun(FirstRun),
}

/// Where a first run's project is made.
pub struct FirstRun {
    pub organization_id: i64,
    pub organization: String,
    /// The App's installation on the repository's owner.
    pub installation: String,
}

impl Target {
    /// The App's installation the run's questions to GitHub go through.
    #[must_use]
    pub fn installation(&self) -> &str {
        match self {
            Self::Linked(project) => project.forge_installation.as_deref().unwrap_or_default(),
            Self::FirstRun(first) => &first.installation,
        }
    }
}

/// The repository picker for one repository of an organization, from the App's installation.
fn picker(organization: &str, installation: &str, repository: &str) -> String {
    let name = repository.rsplit('/').next().unwrap_or(repository);
    format!("{}/{organization}/repositories?installation={installation}&q={name}", crate::http::api::builds::app_url())
}

/// The live GitHub project linked to the token's repository, by its id: the only one, or the one `named`
/// (`org/project`) among several. Checks the project's App installation sees the repository by its id, and that its
/// owner is the token's `repository_owner_id`. With none linked and none named: a first run ([`first_run`]).
///
/// # Errors
/// On a database error, or when GitHub can't be reached.
pub async fn project_for(
    app: &GithubApp,
    claims: &Claims,
    named: Option<&str>,
) -> laravel::Result<Result<Target, Refused>> {
    let id = claims.repository_id.clone();
    let rows = db::query!(
        "SELECT id FROM projects WHERE forge = 'github' AND deleted_at IS NULL AND repository_id = {id} \
         ORDER BY id LIMIT 20"
    )
    .select()
    .await?;
    let repository = &claims.repository;
    if rows.is_empty() && named.is_none() {
        return Ok(first_run(app, claims).await?.map(Target::FirstRun));
    }
    let hint = format!(
        " (GitHub repository id {id}): add it in the repository picker of the organization that should have it, or pass \
         a project token"
    );
    let project = match pick_linked(&rows, named, repository, &hint).await? {
        Ok(project) => project,
        Err(refused) => return Ok(Err(refused)),
    };
    let Some(installation) =
        project.forge_installation.clone().filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Ok(refused(format!("VisualCI's GitHub App isn't installed on {repository}: install it again")));
    };
    let account: Option<String> =
        db::query!("SELECT account_id FROM github_installations WHERE installation_id = {installation}")
            .scalar()
            .await?;
    // Asked of GitHub every time: the installation's row may be missing, and a transferred repository keeps its id
    let seen = remembered(app, &installation, &format!("/repositories/{id}"), 300).await?.unwrap_or(Value::Null);
    let id_of = |v: &Value| v.as_u64().map(|n| n.to_string());
    if id_of(&seen["id"]).as_deref() != Some(id.as_str()) {
        return Ok(refused(format!(
            "VisualCI's GitHub App can't see {repository} (GitHub repository id {id}) for this project: install it on \
             the repository again"
        )));
    }
    let owner = &claims.repository_owner_id;
    if account.is_some_and(|a| a != *owner) || id_of(&seen["owner"]["id"]).as_ref() != Some(owner) {
        return Ok(refused(format!(
            "{repository}'s owner isn't the account VisualCI's GitHub App is installed on for this project"
        )));
    }
    Ok(Ok(Target::Linked(Box::new(project))))
}

/// Where a first run's project would be made: the one organization the App's installation on the repository's owner
/// is set up for, when GitHub says that installation sees the repository. Otherwise refused, saying what to do.
async fn first_run(app: &GithubApp, claims: &Claims) -> laravel::Result<Result<FirstRun, Refused>> {
    let (repository, id, owner) = (&claims.repository, &claims.repository_id, &claims.repository_owner_id);
    // The CLI exits 5 on this text (`NOT_LINKED_EXIT`), which the GitHub Action skips in a repository that's a fork
    let none = format!("no VisualCI project is linked to {repository} (GitHub repository id {id}) yet");
    let rows = db::query!(
        "SELECT g.installation_id, g.organization_id, g.account_login, g.account_type, o.slug FROM github_installations g \
         LEFT JOIN organizations o ON o.id = g.organization_id \
         WHERE g.account_id = {owner} AND g.deleted_at IS NULL AND g.suspended_at IS NULL ORDER BY g.id LIMIT 5"
    )
    .select()
    .await?;
    let Some(first) = rows.first() else {
        return Ok(refused(format!(
            "{none}, and VisualCI's GitHub App isn't installed on its owner: install it at {}, then pick {repository} \
             in the repository picker it opens, or pass a project token",
            github_app::install_url()
        )));
    };
    let login: String = first.try_get("account_login")?;
    let mut set_up = Vec::new();
    for r in &rows {
        if let (Some(org), Some(slug)) =
            (r.try_get::<Option<i64>>("organization_id")?, r.try_get::<Option<String>>("slug")?)
            && !set_up.iter().any(|(o, _, _)| *o == org)
        {
            set_up.push((org, slug, r.try_get::<String>("installation_id")?));
        }
    }
    let (organization_id, organization, installation) = match set_up.len() {
        1 => set_up.remove(0),
        0 => {
            return Ok(refused(format!(
                "{none}, and VisualCI's GitHub App on {login} isn't set up for a VisualCI organization: sign in at {} \
                 with GitHub to set it up, then pick {repository} in the repository picker",
                crate::http::api::builds::app_url()
            )));
        }
        _ => {
            let pickers: Vec<String> = set_up.iter().map(|(_, org, i)| picker(org, i, repository)).collect();
            return Ok(refused(format!(
                "{none}, and several VisualCI organizations use VisualCI's GitHub App on {login}: an admin adds it in \
                 the one that should have it ({})",
                pickers.join(", ")
            )));
        }
    };
    let seen = remembered(app, &installation, &format!("/repositories/{id}"), 300).await?.unwrap_or(Value::Null);
    let id_of = |v: &Value| v.as_u64().map(|n| n.to_string());
    if id_of(&seen["id"]).as_deref() != Some(id.as_str()) || id_of(&seen["owner"]["id"]).as_ref() != Some(owner) {
        let settings = installations::settings_url(&first.try_get::<String>("account_type")?, &login, &installation);
        return Ok(refused(format!(
            "{none}, and VisualCI's GitHub App on {login} can't see it: add it to the App's repositories at {settings}, \
             then pick it at {}",
            picker(&organization, &installation, repository)
        )));
    }
    Ok(Ok(FirstRun { organization_id, organization, installation }))
}

/// Make the first run's project, as the repository picker would, linked as an admin of the organization who maintains
/// the repository on GitHub. The caller has bound the run (`github_oidc::bind`).
///
/// # Errors
/// On a database error, or when GitHub can't be reached.
pub async fn create(first: &FirstRun, claims: &Claims) -> laravel::Result<Result<Project, Refused>> {
    use laravel::time::ToSpan;
    let (id, name) = (claims.repository_id.clone(), &claims.repository);
    let key = format!("oidc-first-run:{id}");
    if let Some(why) = laravel::cache::get::<String>(&key).await? {
        return Ok(refused(why));
    }
    let Some(repository) = Repository::parse(name).map(|r| r.with_id(Some(id.clone()))) else {
        return Ok(refused(format!("{name} isn't a GitHub repository name")));
    };
    let (org_id, org) = (first.organization_id, &first.organization);
    let mut why = None;
    if let Some(user) = linker(first, &id).await? {
        let made = installations::add_one(org_id, &user, &repository).await?;
        // Made now, or by another job of the run at the same moment
        if let Some(project) = linked_now(org_id, &id).await? {
            tracing::info!(project = project.id, repository = %name, by = user.id, "GitHub Actions OIDC: made the project");
            return Ok(Ok(project));
        }
        why = Some(match made {
            // Found by its URL, linked to the repository that had the name before
            Ok(linked) => {
                format!("{org}/{} is linked to an older repository named {name}: unlink it there first", linked.project)
            }
            Err(skipped) => skipped.reason,
        });
    }
    let picker = picker(org, &first.installation, name);
    let message = match why {
        None => format!(
            "VisualCI can't make a project for {name} in {org}: no admin of {org} who maintains it on GitHub has signed in \
             to VisualCI. One who does can add it at {picker}"
        ),
        Some(why) => format!("VisualCI couldn't make a project for {name} in {org}: {why}. Add it at {picker}"),
    };
    laravel::cache::put(&key, message.clone(), REFUSAL_SECONDS.seconds()).await?;
    Ok(refused(message))
}

/// The organization's live project with the repository's id.
async fn linked_now(organization_id: i64, repository_id: &str) -> laravel::Result<Option<Project>> {
    let id: Option<i64> = db::query!(
        "SELECT id FROM projects WHERE forge = 'github' AND deleted_at IS NULL AND repository_id = {repository_id} \
           AND organization_id = {organization_id} ORDER BY id LIMIT 1"
    )
    .scalar()
    .await?;
    match id {
        Some(id) => Project::find_live(id).await,
        None => Ok(None),
    }
}

/// The admin of the organization to link the project as, among those who have signed in with GitHub: one VisualCI
/// last saw maintaining the repository, else whoever set the installation up. One, since linking asks GitHub up to
/// `calls::LINK_BUDGET` times.
async fn linker(first: &FirstRun, repository_id: &str) -> laravel::Result<Option<User>> {
    let (org, installation) = (first.organization_id, first.installation.clone());
    let id: Option<i64> = db::query!(
        "SELECT m.user_id FROM memberships m \
         JOIN identities i ON i.user_id = m.user_id AND i.forge = 'github' AND i.site = '' \
         WHERE m.organization_id = {org} AND m.role = 'admin' \
         ORDER BY EXISTS (SELECT 1 FROM user_repositories ur WHERE ur.user_id = m.user_id \
             AND ur.repository_id = {repository_id} AND ur.permission IN ('admin', 'maintain')) DESC, \
           m.user_id IS NOT DISTINCT FROM (SELECT set_up_by FROM github_installations \
             WHERE installation_id = {installation}) DESC, m.user_id \
         LIMIT 1"
    )
    .scalar()
    .await?;
    match id {
        Some(id) => User::find(id).await,
        None => Ok(None),
    }
}
