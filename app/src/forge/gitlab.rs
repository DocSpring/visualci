//! GitLab sign-in, ported from today's server: gitlab.com, or the one GitLab instance `VISUALCI_GITLAB_URL` names.
//! Laravel's social login runs the OAuth dance through [`Driver`]; [`sign_in`] then reads the projects the person can
//! reach and their access level on each. Self-managed instances that organizations register come later: their OAuth
//! applications are in the database, while social login's providers are fixed at boot.

use laravel::auth::social::{self, Email, Profile, Tokens};
use laravel::http::client;
use serde_json::Value;

use super::{ForgeKind, Identity, Permission, Repository, SignIn};

/// The GitLab VisualCI's own OAuth application is on (`VISUALCI_GITLAB_URL`, default gitlab.com). Its client ID and
/// secret are `GITLAB_CLIENT_ID` and `GITLAB_CLIENT_SECRET`, as social login reads them for the `gitlab` provider.
#[derive(Clone, Debug, laravel::config::Section)]
pub struct GitlabConfig {
    #[env("VISUALCI_GITLAB_URL", default = "https://gitlab.com")]
    pub url: String,
}

/// Social login's `gitlab` provider.
pub struct Driver {
    pub url: String,
}

impl Driver {
    fn base(&self) -> &str {
        self.url.trim_end_matches('/')
    }
}

impl social::Driver for Driver {
    fn authorize_url(&self) -> String {
        format!("{}/oauth/authorize", self.base())
    }

    fn token_url(&self) -> String {
        format!("{}/oauth/token", self.base())
    }

    fn scopes(&self) -> &[&str] {
        &["read_user", "read_api"]
    }

    async fn user(&self, tokens: &Tokens<'_>) -> Result<Profile, social::Error> {
        let user: Value = client::get(format!("{}/api/v4/user", self.base()))
            .token(tokens.access_token())
            .ensure_successful()
            .await
            .and_then(|response| response.json())
            .map_err(|error| social::Error::Provider(error.to_string()))?;
        // GitLab lists a person's addresses only once their account is confirmed, so the primary one counts then
        let confirmed = !user["confirmed_at"].is_null();
        Ok(Profile {
            id: user["id"].as_i64().map(|i| i.to_string()).unwrap_or_default(),
            name: user["name"].as_str().map(str::to_owned),
            nickname: user["username"].as_str().map(str::to_owned),
            email: user["email"].as_str().map(|address| Email { address: address.to_owned(), verified: confirmed }),
            avatar: user["avatar_url"].as_str().map(str::to_owned),
            raw: user,
        })
    }
}

/// Everything a GitLab sign-in learns, from the profile social login fetched and the person's token.
///
/// # Errors
/// When GitLab can't be reached or refuses.
pub async fn sign_in(base: &str, profile: &social::User) -> laravel::Result<SignIn> {
    let base = base.trim_end_matches('/');
    let raw = &profile.raw;
    let confirmed = !raw["confirmed_at"].is_null();
    let verified_emails = [raw["email"].as_str(), raw["commit_email"].as_str()]
        .into_iter()
        .flatten()
        .filter(|_| confirmed)
        .map(str::to_lowercase)
        .fold(Vec::new(), |mut v, e| {
            if !e.is_empty() && !v.contains(&e) {
                v.push(e);
            }
            v
        });
    let mut repositories = Vec::new();
    let token = profile.token.access.as_str();
    for project in all_pages(base, token, "/projects?membership=true&min_access_level=20&simple=false").await? {
        let repository = project["web_url"]
            .as_str()
            .and_then(Repository::parse_gitlab)
            .filter(|r| r.site_url().eq_ignore_ascii_case(base));
        if let (Some(repository), Some(permission)) = (repository, permission_from_level(level_of(&project))) {
            repositories.push((repository.with_id(project["id"].as_i64().map(|i| i.to_string())), permission));
        }
    }
    Ok(SignIn {
        identity: Identity {
            forge: ForgeKind::Gitlab,
            id: profile.id.clone(),
            login: raw["username"].as_str().unwrap_or_default().to_string(),
            name: profile.name.clone(),
            avatar_url: profile.avatar.clone(),
            verified_emails,
            site: site_of(base),
        },
        repositories,
    })
}

/// An identity's `site`: empty for gitlab.com, whose confirmed addresses are trusted to match an account by email,
/// and the base URL for any other instance, whose addresses its own admins can set, so they never match an account
/// (`Identity::trusted_emails`).
#[must_use]
pub fn site_of(base: &str) -> String {
    let base = base.trim().trim_end_matches('/').to_ascii_lowercase();
    if base == "https://gitlab.com" { String::new() } else { base }
}

/// Every item of a paged API list, 100 a page, up to 50 pages.
async fn all_pages(base: &str, token: &str, path: &str) -> laravel::Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=50 {
        let sep = if path.contains('?') { '&' } else { '?' };
        let response =
            client::get(format!("{base}/api/v4{path}{sep}per_page=100&page={page}")).token(token).accept_json().await?;
        if !response.successful() {
            return Err(laravel::Error::msg(format!("GitLab {path}: HTTP {}", response.status())));
        }
        let batch: Vec<Value> = response.json()?;
        let done = batch.len() < 100;
        items.extend(batch);
        if done {
            break;
        }
    }
    Ok(items)
}

/// GitLab's access level as a permission: Owner (50) → admin, Maintainer (40) → maintain, Developer (30) → write,
/// Reporter (20) → read. Guests, planners and minimal access get nothing.
#[must_use]
pub const fn permission_from_level(level: i64) -> Option<Permission> {
    match level {
        50.. => Some(Permission::Admin),
        40..=49 => Some(Permission::Maintain),
        30..=39 => Some(Permission::Write),
        20..=29 => Some(Permission::Read),
        _ => None,
    }
}

/// The higher of a project's direct and group access levels.
fn level_of(project: &Value) -> i64 {
    let p = &project["permissions"];
    [&p["project_access"]["access_level"], &p["group_access"]["access_level"]]
        .into_iter()
        .filter_map(Value::as_i64)
        .max()
        .unwrap_or(0)
}
