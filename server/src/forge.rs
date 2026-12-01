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

use loco_rs::prelude::*;

use crate::{models::memberships::Role, settings::Settings};

/// A forge's name as stored (`projects.forge`, `identities.forge`, `memberships.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ForgeKind {
    Github,
}

impl ForgeKind {
    pub const ALL: [Self; 1] = [Self::Github];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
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

/// A repository on a forge, named by its web URL (`https://github.com/acme/web`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub forge: ForgeKind,
    /// `https://github.com/acme/web`: no trailing slash or `.git`.
    pub url: String,
    /// The forge's own path for it: `acme/web`.
    pub path: String,
}

impl Repository {
    /// A repository from its web or clone URL (`https://github.com/acme/web`, `…/web.git`,
    /// `git@github.com:acme/web.git`), or GitHub's `owner/name`. `None` for a forge VisualCI doesn't know yet.
    #[must_use]
    pub fn parse(input: &str) -> Option<Self> {
        let s = input.trim().trim_end_matches('/');
        let s = s.strip_suffix(".git").unwrap_or(s);
        let (host, path) = if let Some(rest) = s.strip_prefix("git@") {
            rest.split_once(':')?
        } else if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
            rest.split_once('/')?
        } else {
            ("github.com", s)
        };
        let host = host.to_ascii_lowercase();
        let forge = match host.as_str() {
            "github.com" | "www.github.com" => ForgeKind::Github,
            _ => return None,
        };
        let parts: Vec<&str> = path.split('/').collect();
        let valid = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if parts.len() != 2 || !parts.iter().all(|p| valid(p)) || parts[1] == "." || parts[1] == ".." {
            return None;
        }
        let path = parts.join("/");
        Some(Self { forge, url: format!("https://github.com/{path}"), path })
    }

    /// The repository a project links to.
    #[must_use]
    pub fn of(project: &crate::models::_entities::projects::Model) -> Option<Self> {
        Self::parse(project.repository_url.as_deref()?).filter(|r| project.forge.as_deref() == Some(r.forge.as_str()))
    }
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
    /// The forge app was installed on these repositories (`installation` set) or removed from them (`None`).
    Installation { installation: Option<String>, previous: Option<String>, repositories: Vec<Repository> },
    /// These people's access may have changed (forge user IDs).
    Access { people: Vec<String> },
    /// Anyone's access through this installation may have changed (a team's repositories changed).
    AccessAll { installation: String },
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
}

impl Forge {
    /// The forge, when its credentials are configured.
    #[must_use]
    pub fn configured(settings: &Settings, kind: ForgeKind) -> Option<Self> {
        match kind {
            ForgeKind::Github => settings.github.clone().map(Self::Github),
        }
    }

    /// Every configured forge.
    #[must_use]
    pub fn all(settings: &Settings) -> Vec<Self> {
        ForgeKind::ALL.into_iter().filter_map(|k| Self::configured(settings, k)).collect()
    }

    #[must_use]
    pub const fn kind(&self) -> ForgeKind {
        match self {
            Self::Github(_) => ForgeKind::Github,
        }
    }

    /// Where sign-in starts.
    #[must_use]
    pub fn authorize_url(&self, redirect_uri: &str, state: &str) -> String {
        match self {
            Self::Github(s) => github::authorize_url(s, redirect_uri, state),
        }
    }

    /// Finish sign-in with the forge's code.
    ///
    /// # Errors
    /// When the code is invalid or the forge can't be reached.
    pub async fn sign_in(&self, code: &str) -> Result<SignIn> {
        match self {
            Self::Github(s) => github::sign_in(s, code).await,
        }
    }

    /// A person's permission on a project's repository, through the project's installation. `None` when they have
    /// none (or the forge doesn't know them).
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    pub async fn permission(
        &self,
        repository: &Repository,
        installation: &str,
        login: &str,
    ) -> Result<Option<Permission>> {
        match self {
            Self::Github(s) => github::permission(s, &repository.path, installation, login).await,
        }
    }

    /// The forge app's installation that reaches a repository, if it's installed there.
    ///
    /// # Errors
    /// When the forge can't be reached or refuses the app's credentials.
    pub async fn installation_for(&self, repository: &Repository) -> Result<Option<String>> {
        match self {
            Self::Github(s) => github::installation_for(s, &repository.path).await,
        }
    }

    /// Where someone installs the forge app.
    #[must_use]
    pub fn install_url(&self) -> String {
        match self {
            Self::Github(_) => github::INSTALL_URL.to_string(),
        }
    }

    /// Verify and read a webhook delivery. `Ok(None)` when the forge has no webhook secret configured.
    ///
    /// # Errors
    /// A bad signature or an unreadable body.
    pub fn parse_webhook(&self, headers: &axum::http::HeaderMap, body: &[u8]) -> Result<Option<ForgeEvent>> {
        match self {
            Self::Github(s) => github::parse_webhook(s, headers, body),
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
        for bad in ["https://gitlab.com/a/b", "https://github.com/a", "https://github.com/a/b/c", "a/..", "", "a/b c"] {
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
