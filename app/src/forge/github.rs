//! GitHub, as a sign-in sees it (ported from today's server). Laravel's social login does the OAuth dance with the
//! GitHub App's client ID and hands over the person's token; with it, [`sign_in`] reads every verified email address
//! and the repositories the person can reach through the app's installations, with their permission on each.

use laravel::http::client;
use serde::Deserialize;
use serde_json::Value;

use super::{ForgeKind, Identity, Permission, Repository, SignIn};

fn api() -> String {
    super::github_api()
}

/// Everything a GitHub sign-in learns, from the profile Laravel's social login fetched and the person's token.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn sign_in(profile: &laravel::auth::social::User) -> laravel::Result<SignIn> {
    let token = profile.token.access.as_str();
    // The GitHub username: the profile's nickname, or the `/user` payload's `login`
    let login =
        profile.nickname.clone().or_else(|| profile.raw["login"].as_str().map(str::to_string)).unwrap_or_default();
    Ok(SignIn {
        identity: Identity {
            forge: ForgeKind::Github,
            id: profile.id.clone(),
            login,
            name: profile.name.clone(),
            avatar_url: profile.avatar.clone(),
            verified_emails: verified_emails(token).await?,
            site: String::new(),
        },
        repositories: repositories(token).await?,
    })
}

/// The person's verified addresses, primary first, lowercased.
async fn verified_emails(token: &str) -> laravel::Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Email {
        email: String,
        primary: bool,
        verified: bool,
    }
    let response = client::get(format!("{}/user/emails", api())).token(token).accept_json().await?;
    if !response.successful() {
        // Without the email scope the list isn't readable: the sign-in still works, with no verified address
        return Ok(Vec::new());
    }
    let mut emails: Vec<Email> = response.json().unwrap_or_default();
    emails.retain(|e| e.verified);
    emails.sort_by_key(|e| !e.primary);
    Ok(emails.into_iter().map(|e| e.email.to_lowercase()).collect())
}

/// Every repository the GitHub App can see through its installations that the person has a permission on.
async fn repositories(token: &str) -> laravel::Result<Vec<(Repository, Permission)>> {
    let mut out = Vec::new();
    for installation in all_pages(token, "/user/installations", "installations").await? {
        let Some(installation) = installation["id"].as_i64() else { continue };
        let path = format!("/user/installations/{installation}/repositories");
        for repo in all_pages(token, &path, "repositories").await? {
            let (Some(repository), Some(permission)) =
                (repo["full_name"].as_str().and_then(Repository::parse), permission_from_flags(&repo["permissions"]))
            else {
                continue;
            };
            out.push((repository.with_id(repo["id"].as_i64().map(|i| i.to_string())), permission));
        }
    }
    Ok(out)
}

/// Every item of a paged list (`key` in each page's object), 100 a page, up to 50 pages.
async fn all_pages(token: &str, path: &str, key: &str) -> laravel::Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=50 {
        let response = client::get(format!("{}{path}", api()))
            .token(token)
            .accept_json()
            .query([("per_page", 100), ("page", page)])
            .await?;
        if !response.successful() {
            return Err(laravel::Error::msg(format!("GitHub {path}: HTTP {}", response.status())));
        }
        let body: Value = response.json()?;
        let list = body[key].as_array().cloned().unwrap_or_default();
        let done = list.len() < 100;
        items.extend(list);
        if done {
            break;
        }
    }
    Ok(items)
}

/// The highest permission GitHub's flags give (`{"admin": false, "push": true, …}`).
fn permission_from_flags(flags: &Value) -> Option<Permission> {
    [
        ("admin", Permission::Admin),
        ("maintain", Permission::Maintain),
        ("push", Permission::Write),
        ("triage", Permission::Triage),
        ("pull", Permission::Read),
    ]
    .into_iter()
    .find(|(flag, _)| flags[*flag] == true)
    .map(|(_, p)| p)
}
