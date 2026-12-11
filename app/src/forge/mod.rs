//! Forges: where a project's repository lives (GitHub and GitLab), ported from today's server (sc-8900, the forge
//! side). These are the forge-neutral types: kinds, permissions, repository URLs, and what a sign-in learns. Each
//! forge's API calls are in its own module.

pub mod account_renames;
pub mod calls;
pub mod checks;
pub mod default_branch;
pub mod deliveries;
pub mod events;
pub mod forgejo;
pub mod forgejo_access;
pub mod forgejo_link;
pub mod forgejo_sync;
pub mod forgejo_webhook;
pub mod fork_uploads;
pub mod github;
pub mod github_app;
pub mod github_oidc;
pub mod gitlab;
pub mod gitlab_access;
pub mod gitlab_add;
pub mod gitlab_sync;
pub mod gitlab_webhook;
pub mod gnu_notice;
pub mod installations;
pub mod instances;
pub mod licence_bundled;
pub mod licence_choice;
pub mod licence_either;
pub mod licence_exception;
pub mod licence_manifest;
pub mod licence_parts;
pub mod licence_preamble;
pub mod link;
pub mod open_source;
pub mod open_source_grant;
pub mod open_source_refresh;
pub mod outbound;
pub mod pick_limits;
pub mod pr_comment;
mod pr_comment_images;
pub mod pr_text;
pub mod queue_notice;
pub mod reach;
pub mod report;
pub mod retries;
pub mod sign_in_sync;
pub mod spdx_notice;
pub mod sync;
pub mod upload_tokens;
pub mod visibility;
pub mod webhook_body;
pub mod webhook_senders;
pub mod webhooks;

use crate::auth::Role;

/// A forge's name as stored (`projects.forge`, `identities.forge`, `memberships.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ForgeKind {
    Github,
    Gitlab,
    /// Forgejo, and Gitea, which shares its API: Codeberg, or the one instance `VISUALCI_FORGEJO_URL` names.
    Forgejo,
}

impl ForgeKind {
    pub const ALL: [Self; 3] = [Self::Github, Self::Gitlab, Self::Forgejo];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Forgejo => "forgejo",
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
            Self::Forgejo => "Forgejo",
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
    /// GitHub's name for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Triage => "triage",
            Self::Write => "write",
            Self::Maintain => "maintain",
            Self::Admin => "admin",
        }
    }

    /// From GitHub's name for it ([`Permission::as_str`]).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Read, Self::Triage, Self::Write, Self::Maintain, Self::Admin].into_iter().find(|p| p.as_str() == name)
    }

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

/// Codeberg, the Forgejo most people mean.
pub const CODEBERG: &str = "https://codeberg.org";

/// GitHub's web address: the framework's `GITHUB_URL` (its social login signs in there), github.com unless the
/// journeys point it at their stub (refused in production, [`check_github`]).
#[must_use]
pub fn github_web() -> String {
    laravel::config().social.github_url.trim().trim_end_matches('/').to_string()
}

/// GitHub's API, as the framework's social login finds it: api.github.com for github.com, else the server's `/api/v3`.
#[must_use]
pub fn github_api() -> String {
    let web = github_web();
    if web.eq_ignore_ascii_case("https://github.com") {
        "https://api.github.com".to_string()
    } else {
        format!("{web}/api/v3")
    }
}

/// Boot check: only testing and local may point `GITHUB_URL` anywhere but github.com (the journeys' GitHub stub), so
/// production can never sign people in against another server.
///
/// # Errors
/// When `GITHUB_URL` isn't github.com outside testing and local.
pub fn check_github(config: &laravel::config::Config) -> laravel::Result<()> {
    let web = config.social.github_url.trim().trim_end_matches('/');
    let development =
        matches!(config.app.env, laravel::config::app::Environment::Local | laravel::config::app::Environment::Testing);
    if web.eq_ignore_ascii_case("https://github.com") || development {
        return Ok(());
    }
    Err(laravel::Error::msg(format!(
        "GITHUB_URL is {web}: only testing and local may use a GitHub other than github.com"
    )))
}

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

/// A part of a repository's path: letters, digits, `-`, `_` and `.`, never `.` or `..` alone.
fn valid_part(p: &str) -> bool {
    !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// A Forgejo repository at `base`, from the rest of its URL: `owner/name` exactly.
fn forgejo_at(base: &str, path: &str) -> Option<Repository> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() != 2 || !parts.iter().all(|p| valid_part(p)) {
        return None;
    }
    let path = parts.join("/");
    Some(Repository { forge: ForgeKind::Forgejo, url: format!("{base}/{path}"), path, id: None })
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
            "codeberg.org" | "www.codeberg.org" => return forgejo_at(CODEBERG, path),
            _ => return None,
        };
        let parts: Vec<&str> = path.split('/').collect();
        let valid = |p: &str| {
            !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        // GitHub: owner/name. GitLab: a project in a group and up to 20 levels of subgroups; `-` starts GitLab's own
        // pages (`…/-/merge_requests/1`), never a group or project.
        let shape = match forge {
            ForgeKind::Github | ForgeKind::Forgejo => parts.len() == 2,
            ForgeKind::Gitlab => (2..=21).contains(&parts.len()) && !parts.contains(&"-"),
        };
        if !shape || !parts.iter().all(|p| valid(p)) {
            return None;
        }
        let path = parts.join("/");
        Some(Self { forge, url: format!("https://{host}/{path}"), path, id: None })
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

    /// A Forgejo or Gitea repository's web URL on any host (`https://forgejo.example.com/owner/name`), for URLs
    /// already known to be Forgejo's (a project linked to Forgejo, a webhook's payload, a server an organization added).
    #[must_use]
    pub fn parse_forgejo(input: &str) -> Option<Self> {
        let s = input.trim().trim_end_matches('/');
        let s = s.strip_suffix(".git").unwrap_or(s);
        let (scheme, rest) = s.split_once("://").filter(|(scheme, _)| matches!(*scheme, "https" | "http"))?;
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit_once('@').map_or(host, |(_, h)| h).to_ascii_lowercase();
        if host.is_empty() || host.contains(['/', ' ']) {
            return None;
        }
        let host = host.strip_prefix("www.").filter(|h| *h == "codeberg.org").unwrap_or(&host);
        let scheme = if host == "codeberg.org" { "https" } else { scheme };
        forgejo_at(&format!("{scheme}://{host}"), path)
    }

    /// Where GitHub's API serves it: by its permanent ID when known, so a renamed repository or organization doesn't
    /// break the call (`github_app::repo_api`).
    #[must_use]
    pub fn github_api_path(&self) -> String {
        github_app::repo_api(self.id.as_deref(), &self.path)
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

/// What a GitLab sign-in learns: who it is and what they can reach. (A GitHub sign-in lists what it can reach after
/// the callback: `sign_in_sync`.)
#[derive(Debug, Clone)]
pub struct SignIn {
    pub identity: Identity,
    /// Every project this person has a permission on.
    pub repositories: Vec<(Repository, Permission)>,
}

/// How many of an installation's repositories a sign-in listed (`reachable`), of how many GitHub has: `total` is
/// `None` when it read none (past its page cap). Past the cap, the picker's search goes to GitHub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub installation_id: String,
    pub listed: i32,
    pub total: Option<i32>,
}

/// A repository someone can reach through an installation of the GitHub App, and their permission on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reachable {
    pub installation_id: String,
    /// With GitHub's ID for it.
    pub repository: Repository,
    pub permission: Permission,
    pub private: bool,
    pub archived: bool,
}

/// An installation of the VisualCI GitHub App, and the account it's installed on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    /// GitHub's ID for the installation.
    pub id: String,
    /// GitHub's permanent ID for the account.
    pub account_id: String,
    pub account_login: String,
    /// `User` or `Organization`.
    pub account_type: String,
    /// GitHub's `repository_selection`: `all`, or `selected` (only the repositories picked on GitHub's install page),
    /// when the listing said.
    pub repository_selection: Option<String>,
}
