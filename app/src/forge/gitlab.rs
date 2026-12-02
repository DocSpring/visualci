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

/// The most a paged list may read in all, across its pages: an organization's own instance answers these.
const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;

/// Every item of a paged API list, 100 a page, up to 50 pages and [`MAX_LIST_BYTES`] in all.
async fn all_pages(base: &str, token: &str, path: &str) -> laravel::Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut read = 0;
    for page in 1..=50 {
        let sep = if path.contains('?') { '&' } else { '?' };
        let url = format!("{}/api/v4{path}{sep}per_page=100&page={page}", base.trim_end_matches('/'));
        let (status, body) = super::outbound::send(client::get(url).token(token).accept_json(), base).await?;
        if !(200..300).contains(&status) {
            return Err(laravel::Error::msg(format!("GitLab {path}: HTTP {status}")));
        }
        read += body.len();
        if read > MAX_LIST_BYTES {
            return Err(laravel::Error::msg(format!("GitLab {path}: more than {MAX_LIST_BYTES} bytes in all")));
        }
        let batch: Vec<Value> = serde_json::from_str(&body).map_err(|e| laravel::Error::msg(e.to_string()))?;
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

/// VisualCI's bot user on the GitLab of [`GitlabConfig`] (`VISUALCI_GITLAB_BOT_TOKEN`, a personal access token with
/// the `api` scope). GitLab has no app installations: a project gives VisualCI access by adding the bot as a member,
/// and every server-side call about it (access checks, commit statuses, merge request notes) uses the bot's token.
#[derive(Clone, laravel::config::Section)]
pub struct GitlabBot {
    #[env("VISUALCI_GITLAB_BOT_TOKEN")]
    pub token: Option<String>,
    /// The bot's username, for telling people whom to invite.
    #[env("VISUALCI_GITLAB_BOT_USERNAME", default = "visualci")]
    pub username: String,
}

/// The `installation` of a project VisualCI reaches through its bot.
pub const BOT: &str = "bot";

/// A project's ID for the API: its path, URL-encoded (`group%2Fsub%2Fproject`).
fn project_id(path: &str) -> String {
    url::form_urlencoded::byte_serialize(path.as_bytes()).collect()
}

/// GET an API path (`/projects/...`) as JSON; `None` on 404.
async fn get(base: &str, token: &str, path: &str) -> laravel::Result<Option<Value>> {
    let (status, body) = super::outbound::get_json(base, token, &format!("/api/v4{path}")).await?;
    match status {
        404 => Ok(None),
        200..300 => Ok(Some(body)),
        _ => Err(laravel::Error::msg(format!("GitLab GET {path}: HTTP {status}"))),
    }
}

/// A project's members, inherited ones included (a group's), by its ID.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn members(base: &str, token: &str, project_id: &str) -> laravel::Result<Vec<Value>> {
    all_pages(base, token, &format!("/projects/{project_id}/members/all")).await
}

/// Days until a personal access token expires (`None`: it never does).
///
/// # Errors
/// When the token is unknown to GitLab, revoked or already expired, or GitLab can't be reached.
pub async fn token_days_left(base: &str, token: &str) -> laravel::Result<Option<i64>> {
    let me = get(base, token, "/personal_access_tokens/self")
        .await?
        .ok_or_else(|| laravel::Error::msg("it isn't known to GitLab"))?;
    if me["active"] == false || me["revoked"] == true {
        return Err(laravel::Error::msg("it's revoked or expired"));
    }
    let Some(expires) = me["expires_at"].as_str() else { return Ok(None) };
    let day = days_since_epoch(expires).ok_or_else(|| laravel::Error::msg(format!("an expiry date {expires:?}")))?;
    let today = laravel::now().timestamp().as_second().div_euclid(86_400);
    Ok(Some(day - today))
}

/// Days from 1970-01-01 to a `YYYY-MM-DD` date (the proleptic Gregorian calendar).
fn days_since_epoch(date: &str) -> Option<i64> {
    let mut parts = date.splitn(3, '-').map(str::parse::<i64>);
    let (y, m, d) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// A project (`group/sub/project`, or its ID) with the licence GitLab detected; `None` when the token can't see it.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn project_with_licence(base: &str, token: &str, path: &str) -> laravel::Result<Option<Value>> {
    get(base, token, &format!("/projects/{}?license=true", project_id(path))).await
}

/// The bot's access level on a project (`group/sub/project`), when it's a member.
///
/// # Errors
/// When GitLab can't be reached or refuses the bot's token.
pub async fn bot_level(base: &str, token: &str, path: &str) -> laravel::Result<Option<i64>> {
    Ok(get(base, token, &format!("/projects/{}", project_id(path))).await?.map(|p| level_of(&p)).filter(|l| *l > 0))
}

/// The bot's access to a project as an installation: a Developer or higher can post statuses and notes.
///
/// # Errors
/// When GitLab can't be reached or refuses the bot's token.
pub async fn installation_for(base: &str, token: &str, path: &str) -> laravel::Result<Option<String>> {
    Ok(bot_level(base, token, path).await?.filter(|l| *l >= 30).map(|_| BOT.to_string()))
}

/// A person's permission on a project, inherited access included, by their permanent GitLab user ID.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn permission(base: &str, token: &str, path: &str, user_id: &str) -> laravel::Result<Option<Permission>> {
    let Ok(user_id) = user_id.parse::<i64>() else { return Ok(None) };
    let member = get(base, token, &format!("/projects/{}/members/all/{user_id}", project_id(path))).await?;
    Ok(member.and_then(|m| m["access_level"].as_i64()).and_then(permission_from_level))
}

/// A project's permanent ID (`None` when the token can't see it).
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn repository_id(base: &str, token: &str, path: &str) -> laravel::Result<Option<String>> {
    Ok(get(base, token, &format!("/projects/{}", project_id(path)))
        .await?
        .and_then(|p| p["id"].as_i64())
        .map(|i| i.to_string()))
}

/// How a project gives VisualCI access: invite the bot as a Developer.
#[must_use]
pub fn install_hint(base: &str, bot: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    format!("invite @{bot} to {path} as a Developer ({base}/{path}/-/project_members), then link it")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_days_to_a_date() {
        assert_eq!(days_since_epoch("1970-01-01"), Some(0));
        assert_eq!(days_since_epoch("2000-03-01"), Some(11_017));
        assert_eq!(days_since_epoch("2026-12-03"), Some(20_790));
        assert_eq!(days_since_epoch("2026-13-01"), None);
        assert_eq!(days_since_epoch("soon"), None);
    }
}
