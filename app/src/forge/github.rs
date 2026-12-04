//! GitHub, as a sign-in sees it (ported from today's server). Laravel's social login does the OAuth dance with the
//! GitHub App's client ID and hands over the person's token; with it, [`sign_in`] reads every verified email address
//! and the repositories the person can reach through the app's installations, with their permission on each.

use laravel::http::client;
use serde::Deserialize;
use serde_json::Value;

use super::{ForgeKind, Identity, Installation, Permission, Repository, SignIn};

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
    let (installations, repositories, reachable) = installations(token).await?;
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
        repositories,
        installations,
        reachable,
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

/// The most installations a sign-in lists: one page. Someone who can reach more (a member of over a hundred
/// organizations with the App) sees the first hundred GitHub lists.
pub const SIGN_IN_INSTALLATIONS: u32 = 100;

/// The most pages of repositories (100 each) a sign-in reads across all the installations, so it takes a fixed number
/// of GitHub calls however many repositories the person can reach (sc-9124, `calls::SIGN_IN_BUDGET`).
pub const SIGN_IN_REPOSITORY_PAGES: u32 = 20;

/// The most pages of repositories a sign-in reads for one installation: 1,000 repositories, so one installation with
/// many (anyone's, the App being public) can't use up the pages the others need.
pub const SIGN_IN_PAGES_PER_INSTALLATION: u32 = 10;

/// The App's installations the person can reach, every repository the App can see through them that the person has a
/// permission on, and the same repositories by installation (with whether each is private or archived), up to the caps
/// above. What's past a cap isn't listed, and the log says so.
async fn installations(
    token: &str,
) -> laravel::Result<(Vec<Installation>, Vec<(Repository, Permission)>, Vec<super::Reachable>)> {
    let mut found = Vec::new();
    let mut out = Vec::new();
    let mut reachable = Vec::new();
    let listed = pages(token, "/user/installations", "installations", 1).await?;
    if listed.more {
        tracing::warn!(shown = SIGN_IN_INSTALLATIONS, "a sign-in can reach more installations than it lists");
    }
    let mut pages_left = SIGN_IN_REPOSITORY_PAGES;
    let mut skipped = 0;
    for item in listed.items {
        let Some(installation) = item["id"].as_i64() else { continue };
        if let Some(account) = installation_account(installation.to_string(), &item["account"]) {
            found.push(account);
        }
        if pages_left == 0 {
            skipped += 1;
            continue;
        }
        let path = format!("/user/installations/{installation}/repositories");
        let repos = pages(token, &path, "repositories", pages_left.min(SIGN_IN_PAGES_PER_INSTALLATION)).await?;
        pages_left -= repos.read;
        if repos.more {
            tracing::warn!(
                installation,
                listed = repos.items.len(),
                "a sign-in listed only some of an installation's repositories"
            );
        }
        for repo in repos.items {
            let (Some(repository), Some(permission)) =
                (repo["full_name"].as_str().and_then(Repository::parse), permission_from_flags(&repo["permissions"]))
            else {
                continue;
            };
            let repository = repository.with_id(repo["id"].as_i64().map(|i| i.to_string()));
            if repository.id.is_some() {
                reachable.push(super::Reachable {
                    installation_id: installation.to_string(),
                    repository: repository.clone(),
                    permission,
                    private: repo["private"].as_bool().unwrap_or(false),
                    archived: repo["archived"].as_bool().unwrap_or(false),
                });
            }
            out.push((repository, permission));
        }
    }
    if skipped > 0 {
        tracing::warn!(
            installations = skipped,
            "a sign-in listed no repositories of some installations: past its page cap"
        );
    }
    Ok((found, out, reachable))
}

/// An installation from GitHub's `account` object (on `/user/installations` and the `installation` webhook).
#[must_use]
pub fn installation_account(id: String, account: &Value) -> Option<Installation> {
    Some(Installation {
        id,
        account_id: account["id"].as_i64()?.to_string(),
        account_login: account["login"].as_str()?.to_string(),
        account_type: account["type"].as_str().unwrap_or("User").to_string(),
    })
}

/// Items of a paged list, and whether GitHub has more past the pages read.
struct Paged {
    items: Vec<Value>,
    /// Pages read (GitHub calls made).
    read: u32,
    more: bool,
}

/// The items of a paged list (`key` in each page's object), 100 a page, up to `max_pages` pages.
async fn pages(token: &str, path: &str, key: &str, max_pages: u32) -> laravel::Result<Paged> {
    let mut paged = Paged { items: Vec::new(), read: 0, more: false };
    for page in 1..=max_pages {
        let response = client::get(format!("{}{path}", api()))
            .token(token)
            .accept_json()
            .query([("per_page", 100), ("page", page)])
            .await?;
        paged.read += 1;
        if !response.successful() {
            return Err(laravel::Error::msg(format!("GitHub {path}: HTTP {}", response.status())));
        }
        let body: Value = response.json()?;
        let list = body[key].as_array().cloned().unwrap_or_default();
        let full = list.len() >= 100;
        paged.items.extend(list);
        if !full {
            return Ok(paged);
        }
        paged.more = page == max_pages;
    }
    Ok(paged)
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
