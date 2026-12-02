//! Forges: where a project's repository lives (GitHub today; GitLab, Bitbucket, Azure DevOps and Gitea/Forgejo
//! later). Everything else in the server talks to a forge through [`Forge`]:
//!
//! - sign-in ([`Forge::authorize_url`], [`Forge::sign_in`]): the identity, its verified emails and the repositories
//!   the person can reach with their permission on each;
//! - repository permission for one person ([`Forge::permission`]) through the forge app's own credentials;
//! - webhooks ([`Forge::parse_webhook`]): verified and normalised into [`ForgeEvent`]s;
//! - the PR check ([`Forge::report_check`]);
//! - linking a repository ([`Forge::installation_for`]) and naming it from a CI run's URL ([`Repository::parse`]).
//!
//! Each forge is a variant: adding GitLab adds `Forge::Gitlab` and its module, and the compiler lists every place
//! that has to handle it.

pub mod github;
pub mod gitlab;
pub mod outbound;

use loco_rs::prelude::*;

use crate::{models::memberships::Role, settings::Settings};

/// A forge's name as stored (`projects.forge`, `identities.forge`, `memberships.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ForgeKind {
    Github,
    Gitlab,
}

impl ForgeKind {
    pub const ALL: [Self; 2] = [Self::Github, Self::Gitlab];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The forge's name for people.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitlab => "GitLab",
        }
    }
}

/// A person's permission on a repository, in the forge's own terms (GitHub's five levels; other forges map theirs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    Read,
    Triage,
    Write,
    Maintain,
    Admin,
}

impl Permission {
    /// The VisualCI role it gives: admin or maintain → admin, write → member (review and approve), triage or read →
    /// read.
    #[must_use]
    pub const fn role(self) -> Role {
        match self {
            Self::Admin | Self::Maintain => Role::Admin,
            Self::Write => Role::Member,
            Self::Triage | Self::Read => Role::Read,
        }
    }
}

/// A repository on a forge, named by its web URL (`https://github.com/acme/web`, `https://gitlab.com/acme/web/app`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub forge: ForgeKind,
    /// `https://github.com/acme/web`: no trailing slash or `.git`.
    pub url: String,
    /// The forge's own path for it: `acme/web` (GitLab: `group/subgroup/project`, nested groups and all).
    pub path: String,
    /// The forge's permanent ID for it, when known (a webhook delivery carries it). A renamed or transferred
    /// repository keeps it, and a new repository that takes the old name gets another.
    pub id: Option<String>,
}

/// GitLab instances other than gitlab.com whose project URLs parse as GitLab repositories (base URLs without a
/// trailing slash: `https://gitlab.example.com`, `http://docspring-dev.hs:5196`).
static GITLAB_INSTANCES: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// Recognise a GitLab instance's project URLs.
pub fn register_gitlab_instance(base_url: &str) {
    let base = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    if base.is_empty() || base == "https://gitlab.com" {
        return;
    }
    if let Ok(mut list) = GITLAB_INSTANCES.write()
        && !list.contains(&base)
    {
        list.push(base);
    }
}

/// The registered GitLab instance a URL is on, with the rest of its path.
fn on_gitlab_instance(input: &str) -> Option<(String, String)> {
    let list = GITLAB_INSTANCES.read().ok()?;
    let lower = input.to_ascii_lowercase();
    list.iter().find_map(|base| {
        let rest = lower.strip_prefix(base.as_str())?.strip_prefix('/')?;
        Some((base.clone(), input[input.len() - rest.len()..].to_string()))
    })
}

impl Repository {
    /// The same repository, with the forge's ID for it.
    #[must_use]
    pub fn with_id(mut self, id: Option<String>) -> Self {
        self.id = id;
        self
    }

    /// A repository from its web or clone URL (`https://github.com/acme/web`, `…/web.git`,
    /// `git@github.com:acme/web.git`, `https://gitlab.com/acme/web/app`), or GitHub's `owner/name`. `None` for a
    /// forge VisualCI doesn't know yet.
    #[must_use]
    pub fn parse(input: &str) -> Option<Self> {
        let s = input.trim().trim_end_matches('/');
        let s = s.strip_suffix(".git").unwrap_or(s);
        if let Some((base, path)) = on_gitlab_instance(s) {
            let parts: Vec<&str> = path.split('/').collect();
            let valid = |p: &str| {
                !p.is_empty()
                    && p != "."
                    && p != ".."
                    && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            };
            if !(2..=21).contains(&parts.len()) || parts.contains(&"-") || !parts.iter().all(|p| valid(p)) {
                return None;
            }
            let path = parts.join("/");
            return Some(Self { forge: ForgeKind::Gitlab, url: format!("{base}/{path}"), path, id: None });
        }
        let (host, path) = if let Some(rest) = s.strip_prefix("git@") {
            rest.split_once(':')?
        } else if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
            rest.split_once('/')?
        } else {
            ("github.com", s)
        };
        let host = host.to_ascii_lowercase();
        let (forge, host) = match host.as_str() {
            "github.com" | "www.github.com" => (ForgeKind::Github, "github.com"),
            "gitlab.com" | "www.gitlab.com" => (ForgeKind::Gitlab, "gitlab.com"),
            _ => return None,
        };
        let parts: Vec<&str> = path.split('/').collect();
        let valid = |p: &str| {
            !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        // GitHub: owner/name. GitLab: a project in a group and up to 20 levels of subgroups; `-` starts GitLab's own
        // pages (`…/-/merge_requests/1`), never a group or project.
        let shape = match forge {
            ForgeKind::Github => parts.len() == 2,
            ForgeKind::Gitlab => (2..=21).contains(&parts.len()) && !parts.contains(&"-"),
        };
        if !shape || !parts.iter().all(|p| valid(p)) {
            return None;
        }
        let path = parts.join("/");
        Some(Self { forge, url: format!("https://{host}/{path}"), path, id: None })
    }

    /// The repository a project links to. A GitLab project can be on any host (a self-managed instance).
    #[must_use]
    pub fn of(project: &crate::models::_entities::projects::Model) -> Option<Self> {
        let url = project.repository_url.as_deref()?;
        if project.forge.as_deref() == Some(ForgeKind::Gitlab.as_str()) {
            return Self::parse_gitlab(url);
        }
        Self::parse(url).filter(|r| project.forge.as_deref() == Some(r.forge.as_str()))
    }

    /// A GitLab project's web URL on any host: gitlab.com, or a self-managed instance at the root of its host
    /// (`https://gitlab.example.com/group/sub/project`). For URLs already known to be GitLab's (a project linked to
    /// GitLab, a GitLab webhook's payload, a host an organization registered).
    #[must_use]
    pub fn parse_gitlab(input: &str) -> Option<Self> {
        let s = input.trim().trim_end_matches('/');
        let s = s.strip_suffix(".git").unwrap_or(s);
        let (scheme, rest) = s.split_once("://").filter(|(scheme, _)| matches!(*scheme, "https" | "http"))?;
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit_once('@').map_or(host, |(_, h)| h).to_ascii_lowercase();
        if host.is_empty() || host.contains(['/', ' ']) {
            return None;
        }
        let parts: Vec<&str> = path.split('/').collect();
        let valid = |p: &str| {
            !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !(2..=21).contains(&parts.len()) || parts.contains(&"-") || !parts.iter().all(|p| valid(p)) {
            return None;
        }
        let path = parts.join("/");
        let scheme = if host == "gitlab.com" || host == "www.gitlab.com" { "https" } else { scheme };
        let host = host.strip_prefix("www.").filter(|h| *h == "gitlab.com").unwrap_or(&host);
        Some(Self { forge: ForgeKind::Gitlab, url: format!("{scheme}://{host}/{path}"), path, id: None })
    }

    /// The base URL of the site the repository is on: `https://gitlab.example.com`.
    #[must_use]
    pub fn site_url(&self) -> &str {
        let after_scheme = self.url.find("://").map_or(0, |i| i + 3);
        self.url[after_scheme..].find('/').map_or(self.url.as_str(), |i| &self.url[..after_scheme + i])
    }
}

/// What the forge says about a repository: whether it's public, and its licence (for open source projects).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visibility {
    /// The forge's permanent ID for the repository.
    pub id: Option<String>,
    pub public: bool,
    /// The SPDX id of the licence the forge detected, if any.
    pub licence: Option<String>,
}

/// Someone who signed in with a forge.
#[derive(Debug, Clone)]
pub struct Identity {
    pub forge: ForgeKind,
    /// The forge's permanent user ID.
    pub id: String,
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// Verified addresses, primary first, lowercased.
    pub verified_emails: Vec<String>,
    /// Where the account lives: '' for github.com and gitlab.com, a self-managed GitLab's base URL otherwise.
    pub site: String,
}

impl Identity {
    /// The addresses this sign-in proves the person owns. Only github.com, gitlab.com and the server's configured
    /// GitLab count: a self-managed instance is added by any organization's admin and says whatever it likes about its
    /// accounts, so its addresses never find an existing account, become a new account's address, or accept an
    /// invitation.
    #[must_use]
    pub fn trusted_emails(&self) -> &[String] {
        if self.site.is_empty() { &self.verified_emails } else { &[] }
    }
}

/// What a sign-in learns: who it is and what they can reach.
#[derive(Debug, Clone)]
pub struct SignIn {
    pub identity: Identity,
    /// Every repository the forge app can see that this person has a permission on.
    pub repositories: Vec<(Repository, Permission)>,
}

/// A webhook delivery, normalised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeEvent {
    /// A pull request merged: its approvals become the base branch's at the merge commit.
    Merged { repository: Repository, head: String, base: String, merge_commit: String },
    /// A pull request closed without merging (`why` "pull_request"), or a branch deleted ("branch_deleted"): the
    /// branch's builds waiting for review stop waiting (`closed`).
    Closed { repository: Repository, branch: String, why: &'static str },
    /// A closed pull request reopened: its branch's newest closed build waits for review again.
    Reopened { repository: Repository, branch: String },
    /// The forge app was installed on these repositories (`installation` set) or removed from them (`None`).
    Installation { installation: Option<String>, previous: Option<String>, repositories: Vec<Repository> },
    /// These people's access may have changed (forge user IDs).
    Access { people: Vec<String> },
    /// Anyone's access through this installation may have changed (a team's repositories changed).
    AccessAll { installation: String },
    /// A repository was made private (`private`), or made public or edited: projects linked to it are checked again.
    RepositoryChanged { repository: Repository, private: bool },
    /// Nothing VisualCI acts on.
    Ignored,
}

/// A check on a pull request's commit.
#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub head_sha: String,
    /// `queued`, `in_progress` or `completed`.
    pub status: String,
    /// With `completed`: `success`, `failure`, `neutral` or `action_required`.
    pub conclusion: Option<String>,
    pub details_url: String,
    pub title: String,
    pub summary: String,
}

/// A configured forge.
#[derive(Debug, Clone)]
pub enum Forge {
    Github(crate::settings::GithubSettings),
    Gitlab(crate::settings::GitlabSettings),
}

impl Forge {
    /// The forge, when its credentials are configured.
    #[must_use]
    pub fn configured(settings: &Settings, kind: ForgeKind) -> Option<Self> {
        match kind {
            ForgeKind::Github => settings.github.clone().map(Self::Github),
            ForgeKind::Gitlab => settings.gitlab.clone().map(Self::Gitlab),
        }
    }

    /// Every configured forge.
    #[must_use]
    pub fn all(settings: &Settings) -> Vec<Self> {
        ForgeKind::ALL.into_iter().filter_map(|k| Self::configured(settings, k)).collect()
    }

    /// A self-managed GitLab instance's forge: its OAuth application, and (for one project's calls) that project's
    /// access token in place of the bot's.
    #[must_use]
    pub fn gitlab_instance(
        instance: &crate::models::_entities::gitlab_instances::Model,
        client_secret: String,
        token: Option<String>,
    ) -> Self {
        Self::Gitlab(crate::settings::GitlabSettings {
            base_url: instance.base_url.clone(),
            client_id: instance.client_id.clone(),
            client_secret,
            bot_token: token,
            bot_username: None,
            site: instance.base_url.clone(),
        })
    }

    /// Where its accounts live: '' for github.com and gitlab.com, a self-managed GitLab's base URL.
    #[must_use]
    pub fn site(&self) -> &str {
        match self {
            Self::Github(_) => "",
            Self::Gitlab(s) => &s.site,
        }
    }

    /// The forge a linked project's calls go through, with its repository and installation: the configured forge, or
    /// for a project on a self-managed GitLab, that instance with the project's own access token. `None` when the
    /// project isn't linked, or its forge or instance isn't set up.
    ///
    /// # Errors
    /// On a database error.
    pub async fn for_project(
        db: &impl sea_orm::ConnectionTrait,
        settings: &Settings,
        project: &crate::models::_entities::projects::Model,
    ) -> Result<Option<(Self, Repository, String)>> {
        let (Some(repository), Some(installation)) = (Repository::of(project), project.forge_installation.clone())
        else {
            return Ok(None);
        };
        let configured = Self::configured(settings, repository.forge);
        let on_configured = match &configured {
            Some(Self::Gitlab(s)) => repository.site_url().eq_ignore_ascii_case(s.base_url.trim_end_matches('/')),
            Some(Self::Github(_)) => true,
            None => false,
        };
        if on_configured {
            return Ok(configured.map(|f| (f, repository, installation)));
        }
        if repository.forge != ForgeKind::Gitlab {
            return Ok(None);
        }
        let Some(instance) =
            crate::models::gitlab_instances::for_site(db, project.organization_id, repository.site_url()).await?
        else {
            return Ok(None);
        };
        let secret = crate::secrets::decrypt(settings, &instance.client_secret_enc);
        let token = project.forge_token_enc.as_deref().and_then(|t| crate::secrets::decrypt(settings, t));
        let (Some(secret), Some(token)) = (secret, token) else { return Ok(None) };
        Ok(Some((Self::gitlab_instance(&instance, secret, Some(token)), repository, installation)))
    }

    #[must_use]
    pub const fn kind(&self) -> ForgeKind {
        match self {
            Self::Github(_) => ForgeKind::Github,
            Self::Gitlab(_) => ForgeKind::Gitlab,
        }
    }

    /// Where sign-in starts.
    #[must_use]
    pub fn authorize_url(&self, redirect_uri: &str, state: &str) -> String {
        match self {
            Self::Github(s) => github::authorize_url(s, redirect_uri, state),
            Self::Gitlab(s) => gitlab::authorize_url(s, redirect_uri, state),
        }
    }

    /// Finish sign-in with the forge's code (`redirect_uri` is the one sign-in started with).
    ///
    /// # Errors
    /// When the code is invalid or the forge can't be reached.
    pub async fn sign_in(&self, code: &str, redirect_uri: &str) -> Result<SignIn> {
        match self {
            Self::Github(s) => github::sign_in(s, code).await,
            Self::Gitlab(s) => gitlab::sign_in(s, code, redirect_uri).await,
        }
    }

    /// A person's permission on a project's repository, through the project's installation. `None` when they have
    /// none (or the forge doesn't know them).
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    /// The person is named by their permanent forge user ID: a login can be renamed and then taken by someone else,
    /// who would otherwise lend their access to the account that had it before.
    pub async fn permission(
        &self,
        repository: &Repository,
        installation: &str,
        forge_user_id: &str,
    ) -> Result<Option<Permission>> {
        match self {
            Self::Github(s) => github::permission(s, &repository.path, installation, forge_user_id).await,
            Self::Gitlab(s) => {
                gitlab::permission(s, &repository.path, gitlab::token(s, installation)?, forge_user_id).await
            }
        }
    }

    /// The forge app's installation that reaches a repository, if it's installed there.
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    pub async fn installation_for(&self, repository: &Repository) -> Result<Option<String>> {
        match self {
            Self::Github(s) => github::installation_for(s, &repository.path).await,
            Self::Gitlab(s) => gitlab::installation_for(s, &repository.path).await,
        }
    }

    /// Whether a repository is public and which licence it has, through the project's installation.
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    pub async fn visibility(&self, repository: &Repository, installation: &str) -> Result<Option<Visibility>> {
        match self {
            Self::Github(s) => github::visibility(s, &repository.path, installation).await,
            Self::Gitlab(s) => gitlab::visibility(s, &repository.path, gitlab::token(s, installation)?).await,
        }
    }

    /// Whether a branch still exists (`None` when the repository can't be seen).
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    pub async fn branch_exists(
        &self,
        repository: &Repository,
        installation: &str,
        branch: &str,
    ) -> Result<Option<bool>> {
        match self {
            Self::Github(s) => github::branch_exists(s, &repository.path, installation, branch).await,
            Self::Gitlab(s) => {
                gitlab::branch_exists(s, &repository.path, gitlab::token(s, installation)?, branch).await
            }
        }
    }

    /// How someone gives VisualCI access to a repository: install the GitHub App, invite the GitLab bot.
    #[must_use]
    pub fn install_hint(&self, repository: &Repository) -> String {
        match self {
            Self::Github(_) => {
                format!("install the VisualCI GitHub App on it at {}, then link it", github::INSTALL_URL)
            }
            Self::Gitlab(s) => gitlab::install_hint(s, &repository.path),
        }
    }

    /// Verify and read a webhook delivery. `Ok(None)` when the forge has no webhook secret configured. GitLab's hooks
    /// have a secret per project, so `controllers::forge_webhooks` checks those itself.
    ///
    /// # Errors
    /// A bad signature or an unreadable body.
    pub fn parse_webhook(&self, headers: &axum::http::HeaderMap, body: &[u8]) -> Result<Option<ForgeEvent>> {
        match self {
            Self::Github(s) => github::parse_webhook(s, headers, body),
            Self::Gitlab(_) => Ok(None),
        }
    }

    /// Create or update VisualCI's comment on a pull request (`existing` is the one it made before; when that's gone it
    /// makes a new one). Returns the comment's ID.
    ///
    /// # Errors
    /// When the forge refuses it.
    pub async fn upsert_pr_comment(
        &self,
        repository: &Repository,
        installation: &str,
        pr_number: i32,
        existing: Option<&str>,
        body: &str,
    ) -> Result<String> {
        match self {
            Self::Github(s) => {
                github::upsert_pr_comment(s, &repository.path, installation, pr_number, existing, body).await
            }
            Self::Gitlab(s) => {
                gitlab::upsert_mr_note(s, &repository.path, gitlab::token(s, installation)?, pr_number, existing, body)
                    .await
            }
        }
    }

    /// Create or update a check on a commit; returns its ID for the next update.
    ///
    /// # Errors
    /// When the forge refuses it.
    pub async fn report_check(
        &self,
        repository: &Repository,
        installation: &str,
        existing: Option<&str>,
        check: &Check,
    ) -> Result<String> {
        match self {
            Self::Github(s) => github::report_check(s, &repository.path, installation, existing, check).await,
            Self::Gitlab(s) => {
                let _ = existing;
                gitlab::report_status(s, &repository.path, gitlab::token(s, installation)?, check).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repository_urls() {
        let web = Repository::parse("https://github.com/Acme/web").unwrap();
        assert_eq!(
            (web.forge, web.url.as_str(), web.path.as_str()),
            (ForgeKind::Github, "https://github.com/Acme/web", "Acme/web")
        );
        for input in [
            "https://github.com/Acme/web/",
            "https://github.com/Acme/web.git",
            "git@github.com:Acme/web.git",
            "https://x-access-token:abc@github.com/Acme/web.git",
            "Acme/web",
        ] {
            assert_eq!(Repository::parse(input).as_ref(), Some(&web), "{input}");
        }
        for bad in
            ["https://bitbucket.org/a/b", "https://github.com/a", "https://github.com/a/b/c", "a/..", "", "a/b c"]
        {
            assert_eq!(Repository::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn parses_gitlab_projects() {
        let app = Repository::parse("https://gitlab.com/acme/web/app").unwrap();
        assert_eq!(
            (app.forge, app.url.as_str(), app.path.as_str()),
            (ForgeKind::Gitlab, "https://gitlab.com/acme/web/app", "acme/web/app")
        );
        for input in ["git@gitlab.com:acme/web/app.git", "https://gitlab-ci-token:x@gitlab.com/acme/web/app.git"] {
            assert_eq!(Repository::parse(input).as_ref(), Some(&app), "{input}");
        }
        assert_eq!(Repository::parse("https://gitlab.com/acme/app").unwrap().path, "acme/app");
        for bad in
            ["https://gitlab.com/acme", "https://gitlab.com/acme/app/-/merge_requests/1", "https://gitlab.com/a/../b"]
        {
            assert_eq!(Repository::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn maps_permissions_to_roles() {
        assert_eq!(Permission::Admin.role(), Role::Admin);
        assert_eq!(Permission::Maintain.role(), Role::Admin);
        assert_eq!(Permission::Write.role(), Role::Member);
        assert_eq!(Permission::Triage.role(), Role::Read);
        assert_eq!(Permission::Read.role(), Role::Read);
    }
}
