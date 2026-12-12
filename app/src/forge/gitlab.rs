//! GitLab sign-in, ported from today's server: gitlab.com, or the one GitLab instance `VISUALCI_GITLAB_URL` names.
//! Laravel's social login runs the OAuth dance through [`Driver`]; [`sign_in`] then reads the projects the person can
//! reach and their access level on each. Self-managed instances that organizations register come later: their OAuth
//! applications are in the database, while social login's providers are fixed at boot.

use laravel::auth::social::{self, Email, Profile, Tokens};
use laravel::http::client;
use serde_json::Value;

use super::{ForgeKind, Identity, Permission, Repository, SignIn};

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

/// The most pages (100 items each) a GitLab sign-in reads, so it makes a fixed number of calls however many projects
/// the person can reach. Past it the log says the list was cut short.
pub const SIGN_IN_PAGES: u32 = 20;

/// The items of a paged API list, 100 a page, up to [`SIGN_IN_PAGES`] pages.
async fn all_pages(base: &str, token: &str, path: &str) -> laravel::Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=SIGN_IN_PAGES {
        let sep = if path.contains('?') { '&' } else { '?' };
        let request =
            client::get(format!("{base}/api/v4{path}{sep}per_page=100&page={page}")).token(token).accept_json();
        let (status, batch) = super::outbound::send_json(request, base).await?;
        if !(200..300).contains(&status) {
            return Err(laravel::Error::msg(format!("GitLab {path}: HTTP {status}")));
        }
        let batch: Vec<Value> = serde_json::from_value(batch).map_err(|e| laravel::Error::msg(e.to_string()))?;
        let done = batch.len() < 100;
        items.extend(batch);
        if done {
            return Ok(items);
        }
    }
    tracing::warn!(path, listed = items.len(), "a GitLab sign-in listed only some of a paged list");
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

/// The `installation` of a project VisualCI reaches through its bot.
pub const BOT: &str = "bot";

/// A project's ID for the API: its path, URL-encoded (`group%2Fsub%2Fproject`).
fn project_id(path: &str) -> String {
    url::form_urlencoded::byte_serialize(path.as_bytes()).collect()
}

/// GET an API path (`/projects/...`) as JSON, through `forge::outbound` (an organization's instance is guarded); `None`
/// on 404.
pub(crate) async fn get(base: &str, token: &str, path: &str) -> laravel::Result<Option<Value>> {
    let base = base.trim_end_matches('/');
    let (status, body) = super::outbound::get_json(base, token, &format!("/api/v4{path}")).await?;
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(laravel::Error::msg(format!("GitLab GET {path}: HTTP {status}")));
    }
    Ok(Some(body))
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

/// What VisualCI keeps of a GitLab project: its permanent ID, and whether it's public (`visibility` "public"; an
/// "internal" project is visible only to the instance's users, so it counts as private).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFacts {
    pub id: String,
    pub public: bool,
    /// The project's default branch (empty for a project with no commits yet).
    pub default_branch: String,
}

/// A project's ID, visibility and default branch (`None` when the token can't see it).
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn project_facts(base: &str, token: &str, path: &str) -> laravel::Result<Option<ProjectFacts>> {
    Ok(get(base, token, &format!("/projects/{}", project_id(path))).await?.and_then(|p| {
        let id = p["id"].as_i64()?.to_string();
        let default_branch = p["default_branch"].as_str().unwrap_or_default().to_string();
        Some(ProjectFacts { id, public: p["visibility"] == "public", default_branch })
    }))
}

/// A project as GitLab describes it, with its licence (`?license=true`: `license.key`, and `license_url` for the file it
/// read it from), for the open source check (`open_source`, sc-12722). `None` when the token can't see it.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn project_with_licence(base: &str, token: &str, reference: &str) -> laravel::Result<Option<Value>> {
    get(base, token, &format!("/projects/{}?license=true", project_id(reference))).await
}

/// The names of the files at the root of a project's `branch`, at most 100.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn root_files(base: &str, token: &str, reference: &str, branch: &str) -> laravel::Result<Vec<String>> {
    let branch = project_id(branch);
    let tree =
        get(base, token, &format!("/projects/{}/repository/tree?ref={branch}&per_page=100", project_id(reference)))
            .await?;
    Ok(tree
        .and_then(|t| t.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|f| f["type"] == "blob")
        .filter_map(|f| f["name"].as_str().map(str::to_string))
        .collect())
}

/// A file's text on `branch` (at most 200 KB: a larger one is no licence), or `None` when it isn't there.
///
/// # Errors
/// When GitLab can't be reached or refuses the token, or the file isn't base64.
pub async fn file_text(
    base: &str,
    token: &str,
    reference: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    use base64::Engine;
    let (id, file, branch) = (project_id(reference), project_id(path), project_id(branch));
    let Some(answer) = get(base, token, &format!("/projects/{id}/repository/files/{file}?ref={branch}")).await? else {
        return Ok(None);
    };
    if answer["size"].as_u64().is_some_and(|s| s > 200_000) {
        return Ok(None);
    }
    let Some(content) = answer["content"].as_str() else { return Ok(None) };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content.split_whitespace().collect::<String>())
        .map_err(|e| laravel::Error::msg(format!("GitLab file {path}: {e}")))?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// How a project gives VisualCI access: invite the bot as a Developer.
#[must_use]
pub fn install_hint(base: &str, bot: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    format!("invite @{bot} to {path} as a Developer ({base}/{path}/-/project_members), then link it")
}

/// Add the project's webhook for VisualCI (`url`, `secret`), or set the secret on the hook with that URL it already
/// has. Returns the hook's ID (when GitLab names it), or the HTTP status GitLab refused it with (400, 403, 422: a
/// setting or a rule of the project's). Its token failing (401), a rate limit (429) and the rest are errors.
///
/// # Errors
/// When GitLab can't be reached or fails.
pub async fn ensure_hook(
    base: &str,
    token: &str,
    path: &str,
    url: &str,
    secret: &str,
) -> laravel::Result<Result<Option<i64>, u16>> {
    let base = base.trim_end_matches('/');
    let hooks = format!("/projects/{}/hooks", project_id(path));
    let existing = get(base, token, &format!("{hooks}?per_page=100"))
        .await?
        .and_then(|list| list.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .find(|h| h["url"].as_str() == Some(url))
        .and_then(|h| h["id"].as_i64());
    let body = serde_json::json!({
        "url": url, "token": secret, "merge_requests_events": true, "push_events": true,
        "enable_ssl_verification": true,
    });
    let response = match existing {
        Some(hook) => client::put(format!("{base}/api/v4{hooks}/{hook}")).token(token).json(&body).await?,
        None => client::post(format!("{base}/api/v4{hooks}")).token(token).json(&body).await?,
    };
    let status = response.status().as_u16();
    if matches!(status, 400 | 403 | 422) {
        return Ok(Err(status));
    }
    if !response.successful() {
        return Err(laravel::Error::msg(format!("GitLab {hooks}: HTTP {status}")));
    }
    let made: Value = response.json()?;
    Ok(Ok(existing.or_else(|| made["id"].as_i64())))
}

/// Ask GitLab to send the hook a test push delivery, so `gitlab_webhook::receive` records that it works. A project
/// without commits can't send one; that's only logged.
pub async fn test_hook(base: &str, token: &str, path: &str, hook: i64) {
    let base = base.trim_end_matches('/');
    let test = format!("{base}/api/v4/projects/{}/hooks/{hook}/test/push_events", project_id(path));
    match client::post(test).token(token).await {
        Ok(r) if r.successful() => {}
        Ok(r) => tracing::info!(path, status = r.status().as_u16(), "GitLab sent no test delivery"),
        Err(e) => tracing::info!(path, error = %e, "GitLab sent no test delivery"),
    }
}

/// The commit a merged merge request (`iid`, in the project `reference`: its ID or path) merged as: GitLab's
/// `merged_commit_sha`, which a fast-forward merge sets and its webhook doesn't carry.
///
/// # Errors
/// When GitLab can't be reached or refuses the bot's token.
pub async fn merged_commit(base: &str, token: &str, reference: &str, iid: i64) -> laravel::Result<Option<String>> {
    let mr = merge_request(base, token, reference, iid).await?;
    Ok(mr.and_then(|m| m["merged_commit_sha"].as_str().filter(|s| !s.is_empty()).map(str::to_string)))
}

/// A merge request (`iid`, in the project `reference`: its ID or path), as GitLab's API answers; `None` on 404.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn merge_request(base: &str, token: &str, reference: &str, iid: i64) -> laravel::Result<Option<Value>> {
    get(base, token, &format!("/projects/{}/merge_requests/{iid}", project_id(reference))).await
}

/// The most pages (100 items each) the hourly sync reads of one list, so a run makes a bounded number of calls.
pub const SYNC_PAGES: u32 = 20;

/// The items of a paged API list, 100 a page, up to [`SYNC_PAGES`] pages; `None` on 404, and with `true` when the list
/// went on past them.
async fn pages(base: &str, token: &str, path: &str) -> laravel::Result<Option<(Vec<Value>, bool)>> {
    let mut items = Vec::new();
    let sep = if path.contains('?') { '&' } else { '?' };
    for page in 1..=SYNC_PAGES {
        let Some(batch) = get(base, token, &format!("{path}{sep}per_page=100&page={page}")).await? else {
            return Ok(None);
        };
        let batch = batch.as_array().cloned().unwrap_or_default();
        let done = batch.len() < 100;
        items.extend(batch);
        if done {
            return Ok(Some((items, false)));
        }
    }
    Ok(Some((items, true)))
}

/// The bot's own GitLab user ID, from its token.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn user_id(base: &str, token: &str) -> laravel::Result<String> {
    let user = get(base, token, "/user").await?.unwrap_or_default();
    user["id"].as_i64().map(|i| i.to_string()).ok_or_else(|| laravel::Error::msg("GitLab /user named no ID"))
}

/// Everyone with access to a project (`reference`: its ID or path), inherited and invited groups' members included, as
/// GitLab user ID and access level. `None` when the token can't see the project.
///
/// # Errors
/// When GitLab can't be reached or refuses, or the list is longer than the sync reads.
pub async fn members(base: &str, token: &str, reference: &str) -> laravel::Result<Option<Vec<(String, i64)>>> {
    let Some((list, more)) = pages(base, token, &format!("/projects/{}/members/all", project_id(reference))).await?
    else {
        return Ok(None);
    };
    if more {
        // A list cut short would take access from whoever is past its end
        return Err(laravel::Error::msg(format!("GitLab project {reference} has over {} members", SYNC_PAGES * 100)));
    }
    Ok(Some(list.iter().filter_map(|m| Some((m["id"].as_i64()?.to_string(), m["access_level"].as_i64()?))).collect()))
}

/// A project's merge requests merged and updated after `after` (RFC 3339), oldest update first. `None` when the token
/// can't see the project.
///
/// # Errors
/// When GitLab can't be reached or refuses.
pub async fn merged_since(
    base: &str,
    token: &str,
    reference: &str,
    after: &str,
) -> laravel::Result<Option<Vec<Value>>> {
    let after: String = url::form_urlencoded::byte_serialize(after.as_bytes()).collect();
    let path = format!(
        "/projects/{}/merge_requests?state=merged&updated_after={after}&order_by=updated_at&sort=asc",
        project_id(reference)
    );
    Ok(pages(base, token, &path).await?.map(|(list, _)| list))
}

/// Whether a project (`reference`), which the token can see, has a branch.
///
/// # Errors
/// When GitLab can't be reached or refuses.
pub async fn branch_exists(base: &str, token: &str, reference: &str, branch: &str) -> laravel::Result<bool> {
    let branch: String = branch
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let path = format!("/projects/{}/repository/branches/{branch}", project_id(reference));
    Ok(get(base, token, &path).await?.is_some())
}

/// When a token expires (`YYYY-MM-DD`), from GitLab's own record of it; `None` for a token that never expires.
///
/// # Errors
/// When GitLab doesn't know the token, it's revoked or expired, or GitLab can't be reached.
pub async fn token_expires_at(base: &str, token: &str) -> laravel::Result<Option<String>> {
    let me = get(base, token, "/personal_access_tokens/self")
        .await?
        .ok_or_else(|| laravel::Error::msg("GitLab doesn't know it"))?;
    if me["active"] == false || me["revoked"] == true {
        return Err(laravel::Error::msg("it's revoked or expired"));
    }
    Ok(me["expires_at"].as_str().map(str::to_string))
}
