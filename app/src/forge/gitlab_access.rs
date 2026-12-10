//! How VisualCI reaches a linked GitLab project (sc-12318): as its bot on VisualCI's GitLab (`forge_installation` is
//! `gitlab::BOT`), or, on a GitLab an organization added (`forge::instances`), with the project's own access token,
//! which its admin pasted when linking (`forge_installation` is [`TOKEN`], the token sealed in `forge_token_enc`).
//! Statuses, notes, the webhook and the merged-commit lookup all ask [`access`], so neither kind is special-cased there.
//!
//! A pasted token is a customer's secret: it's sealed with the app key, never returned by any read (the project's
//! settings say only when it expires), and refused when GitLab says it carries more scopes than VisualCI needs.

use super::Repository;
use super::gitlab;
use crate::config::Gitlab;
use crate::models::Project;

/// `forge_installation` for a project linked with its own access token.
pub const TOKEN: &str = "token";

/// Where and as whom VisualCI calls a project's GitLab.
#[derive(Debug, Clone)]
pub struct Access {
    /// The GitLab's base URL, `https://gitlab.example.com`.
    pub base: String,
    pub token: String,
    /// The project there.
    pub repository: Repository,
    /// Whether it's VisualCI's bot (else the project's own token).
    pub bot: bool,
}

impl Access {
    /// Whom to make a Maintainer for VisualCI to add the webhook, in a sentence.
    #[must_use]
    pub fn maintainer_hint(&self) -> String {
        if self.bot {
            let username = laravel::config().get::<Gitlab>().map(|g| g.bot_username.clone()).unwrap_or_default();
            format!("make @{username} a Maintainer of {}", self.repository.path)
        } else {
            format!("give the project's access token the Maintainer role on {}", self.repository.path)
        }
    }
}

/// How VisualCI reaches the project, when it's linked to a GitLab project it can reach: `None` for any other project,
/// for one linked through the bot when the bot isn't configured, and for a token that doesn't open with this server's
/// key.
#[must_use]
pub fn access(project: &Project) -> Option<Access> {
    let repository = project.repository_url.as_deref().and_then(Repository::parse_gitlab)?;
    let repository = repository.with_id(project.repository_id.clone());
    match project.forge_installation.as_deref()? {
        gitlab::BOT => {
            let config = laravel::config();
            let gitlab = config.get::<Gitlab>()?;
            let base = gitlab.url.trim_end_matches('/').to_string();
            let token = gitlab.bot_token.clone().filter(|t| !t.is_empty())?;
            repository.site_url().eq_ignore_ascii_case(&base).then_some(Access { base, token, repository, bot: true })
        }
        TOKEN => {
            let token = laravel::crypt::decrypt_string(project.forge_token_enc.as_deref()?)
                .inspect_err(|_| tracing::warn!(project_id = project.id, "a project's GitLab token doesn't open"))
                .ok()?;
            Some(Access { base: repository.site_url().to_string(), token, repository, bot: false })
        }
        _ => None,
    }
}

/// The scopes a project's token may carry: `api` for statuses, notes and the webhook, and the read scopes it
/// includes anyway.
const SCOPES: [&str; 4] = ["api", "read_api", "read_user", "read_repository"];

/// What GitLab says about a pasted token, once it's acceptable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// `2027-12-01`, when it has an expiry date.
    pub expires_on: Option<String>,
}

/// Check a token before linking with it: an error, for the person, when GitLab says it's revoked or expired, lacks the
/// `api` scope, or carries one VisualCI doesn't need (`sudo`, `write_repository`, an admin's). A GitLab too old to say
/// (no `/personal_access_tokens/self`) passes, and the project check that follows still needs the token to reach it.
///
/// # Errors
/// That message; connection errors.
pub async fn check_token(base: &str, token: &str) -> laravel::Result<Result<Checked, String>> {
    let Some(me) = gitlab::get(base, token, "/personal_access_tokens/self").await? else {
        return Ok(Ok(Checked { expires_on: None }));
    };
    if me["active"] == false || me["revoked"] == true {
        return Ok(Err("that access token is revoked or expired".into()));
    }
    let scopes: Vec<&str> =
        me["scopes"].as_array().map(|s| s.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    if !scopes.contains(&"api") {
        return Ok(Err("the access token needs the api scope, for commit statuses, notes and the webhook".into()));
    }
    let extra: Vec<&str> = scopes.iter().copied().filter(|s| !SCOPES.contains(s)).collect();
    if !extra.is_empty() {
        return Ok(Err(format!(
            "the access token has scopes VisualCI doesn't need ({}): make one with the api scope alone",
            extra.join(", ")
        )));
    }
    Ok(Ok(Checked { expires_on: me["expires_at"].as_str().map(str::to_string) }))
}

/// How many days before a project's token expires its organization's admins are told, and again at the second.
pub const WARN_DAYS: (i32, i32) = (14, 2);

/// Tell the admins of each project whose own GitLab token expires within [`WARN_DAYS`] (an email, once at each
/// mark), from the hourly GitLab sync. Returns how many were told.
///
/// # Errors
/// On a database error, or when an email can't be queued.
pub async fn warn_expiring() -> laravel::Result<usize> {
    let (first, second, token) = (WARN_DAYS.0, WARN_DAYS.1, TOKEN);
    let due = laravel::db::query!(
        "SELECT id, organization_id, slug, repository_url, forge_token_expires_on::text AS expires_on, \
           forge_token_expires_on - current_date AS days \
         FROM projects WHERE deleted_at IS NULL AND forge_installation = {token} \
           AND forge_token_expires_on - current_date BETWEEN 0 AND {first} \
           AND (forge_token_warned_on IS NULL \
             OR (forge_token_expires_on - current_date <= {second} AND forge_token_warned_on < forge_token_expires_on - {second}))"
    )
    .select()
    .await?;
    for row in &due {
        let (id, org): (i64, i64) = (row.try_get("id")?, row.try_get("organization_id")?);
        let (expires_on, days): (String, i32) = (row.try_get("expires_on")?, row.try_get("days")?);
        let url: String = row.try_get("repository_url")?;
        let repository = Repository::parse_gitlab(&url).map_or(url, |r| r.path);
        let kind = crate::notify::Kind::ForgeTokenExpiring {
            project: row.try_get("slug")?,
            repository,
            expires_on: expires_on.clone(),
            days: i64::from(days),
        };
        let stage = if days <= second { "last" } else { "first" };
        let key = format!("forge_token_expiring:{id}:{expires_on}:{stage}");
        crate::notify::queue(&kind, crate::notify::To::Admins(org), None, &key).await?;
        laravel::db::query!("UPDATE projects SET forge_token_warned_on = current_date WHERE id = {id}")
            .update()
            .await?;
    }
    Ok(due.len())
}
