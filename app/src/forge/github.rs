//! GitHub, as a sign-in sees it (ported from today's server). Laravel's social login does the OAuth dance with the
//! GitHub App's client ID and hands over the person's token. The callback takes who they are from the profile
//! ([`identity`]), reading their verified addresses ([`verified_emails`]) only when it needs them to find an account;
//! after it, a queued job lists the repositories they can reach through the App's installations, with their permission
//! on each ([`reachable`], `sign_in_sync`).

use laravel::http::client;
use serde::Deserialize;
use serde_json::Value;

use super::{ForgeKind, Identity, Installation, Listing, Permission, Repository};

fn api() -> String {
    super::github_api()
}

/// Who a GitHub sign-in is, from the profile Laravel's social login fetched: no GitHub call. Their verified addresses
/// are left empty; [`verified_emails`] reads them.
#[must_use]
pub fn identity(profile: &laravel::auth::social::User) -> Identity {
    // The GitHub username: the profile's nickname, or the `/user` payload's `login`
    let login =
        profile.nickname.clone().or_else(|| profile.raw["login"].as_str().map(str::to_string)).unwrap_or_default();
    Identity {
        forge: ForgeKind::Github,
        id: profile.id.clone(),
        login,
        name: profile.name.clone(),
        avatar_url: profile.avatar.clone(),
        verified_emails: Vec::new(),
        site: String::new(),
    }
}

/// The person's verified addresses, primary first, lowercased: one GitHub call.
///
/// # Errors
/// When GitHub can't be reached.
pub async fn verified_emails(token: &str) -> laravel::Result<Vec<String>> {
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
/// of GitHub calls however many repositories the person can reach (sc-9124, `calls::SIGN_IN_SYNC_BUDGET`).
pub const SIGN_IN_REPOSITORY_PAGES: u32 = 20;

/// The most pages of repositories a sign-in reads for one installation: 1,000 repositories, so one installation with
/// many (anyone's, the App being public) can't use up the pages the others need.
pub const SIGN_IN_PAGES_PER_INSTALLATION: u32 = 10;

/// What a GitHub sign-in can reach: the App's installations, every repository the App can see through them that the
/// person has a permission on, the same repositories by installation (with whether each is private or archived), and
/// how many of each installation's repositories were listed, up to the caps above. What's past a cap isn't listed, and
/// the log says so.
pub struct Reach {
    pub installations: Vec<Installation>,
    pub repositories: Vec<(Repository, Permission)>,
    pub reachable: Vec<super::Reachable>,
    pub listings: Vec<Listing>,
}

/// List what the person's token reaches ([`Reach`]): at most one page of installations and
/// [`SIGN_IN_REPOSITORY_PAGES`] pages of repositories.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn reachable(token: &str) -> laravel::Result<Reach> {
    let mut listings = Vec::new();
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
            listings.push(Listing { installation_id: installation.to_string(), listed: 0, total: None });
            continue;
        }
        let path = format!("/user/installations/{installation}/repositories");
        let repos = pages(token, &path, "repositories", pages_left.min(SIGN_IN_PAGES_PER_INSTALLATION)).await?;
        pages_left -= repos.read;
        listings.push(Listing {
            installation_id: installation.to_string(),
            listed: i32::try_from(repos.items.len()).unwrap_or(i32::MAX),
            total: repos.total.map(|t| i32::try_from(t).unwrap_or(i32::MAX)),
        });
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
    Ok(Reach { installations: found, repositories: out, reachable, listings })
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
    /// GitHub's `total_count` on the first page, when it says.
    total: Option<i64>,
    /// Pages read (GitHub calls made).
    read: u32,
    more: bool,
}

/// The items of a paged list (`key` in each page's object), 100 a page, up to `max_pages` pages.
async fn pages(token: &str, path: &str, key: &str, max_pages: u32) -> laravel::Result<Paged> {
    let mut paged = Paged { items: Vec::new(), total: None, read: 0, more: false };
    for page in 1..=max_pages {
        let response = client::get(format!("{}{path}", api()))
            .token(token)
            .accept_json()
            .query([("per_page", 100), ("page", page)])
            .await?;
        paged.read += 1;
        if response.status() == 401 {
            // The person's token: revoked, or expired before it was forgotten
            return Err(laravel::abort_with(401, format!("GitHub {path}: HTTP 401, the token isn't valid")));
        }
        if !response.successful() {
            return Err(laravel::Error::msg(format!("GitHub {path}: HTTP {}", response.status())));
        }
        let body: Value = response.json()?;
        if page == 1 {
            paged.total = body["total_count"].as_i64();
        }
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

/// The cache key of a person's GitHub token, for the picker's search.
fn user_token_key(user_id: i64) -> String {
    format!("github:user-token:{user_id}")
}

/// Keep a person's GitHub token from their sign-in, encrypted with `APP_KEY` in the cache store, until five minutes
/// before it expires (8 hours when GitHub didn't say): the repository picker's search uses it for installations whose
/// repositories the sign-in didn't list completely. A GitHub App's user token reaches only what both the person and
/// the App's installations can.
pub async fn remember_user_token(user_id: i64, token: &laravel::auth::social::Token) {
    use laravel::time::ToSpan;
    let now = laravel::now().timestamp().as_second();
    let seconds = token.expires_at.map_or(8 * 3600, |t| t.as_second() - now - 300);
    if seconds < 60 {
        return;
    }
    let stored = async {
        let sealed = laravel::crypt::encrypt_string(&token.access).map_err(|e| laravel::Error::msg(e.to_string()))?;
        laravel::cache::put(&user_token_key(user_id), sealed, seconds.seconds()).await
    };
    if let Err(e) = stored.await {
        tracing::warn!(user_id, error = %e, "couldn't keep a GitHub token for the picker's search");
    }
}

/// Forget the person's kept GitHub token (they signed out).
pub async fn forget_user_token(user_id: i64) {
    if let Err(e) = laravel::cache::forget(&user_token_key(user_id)).await {
        tracing::warn!(user_id, error = %e, "couldn't forget a kept GitHub token");
    }
}

/// The person's GitHub token from their last sign-in, while it lasts.
pub async fn user_token(user_id: i64) -> Option<String> {
    let sealed = laravel::cache::get::<String>(&user_token_key(user_id)).await.ok().flatten()?;
    laravel::crypt::decrypt_string(&sealed).ok()
}

/// A repository GitHub's search found.
pub struct Found {
    pub repository: Repository,
    pub owner: String,
    pub permission: Permission,
    pub private: bool,
    pub archived: bool,
}

/// Search the repositories of these accounts (logins, with whether each is an organization) whose names match
/// `query`, as the person (`token`): one call. Only repositories they have a permission on come back.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn search_repositories(token: &str, query: &str, accounts: &[(String, bool)]) -> laravel::Result<Vec<Found>> {
    let scope: Vec<String> = accounts
        .iter()
        .map(|(login, organization)| format!("{}:{login}", if *organization { "org" } else { "user" }))
        .collect();
    let words: String = query.chars().filter(|c| !matches!(c, ':' | '"')).take(100).collect();
    let q = format!("{} in:name {}", words.trim(), scope.join(" "));
    let response = client::get(format!("{}/search/repositories", api()))
        .token(token)
        .accept_json()
        .query([("q", q), ("per_page", "50".to_string())])
        .await?;
    if !response.successful() {
        return Err(laravel::Error::msg(format!("GitHub repository search: HTTP {}", response.status())));
    }
    let body: Value = response.json()?;
    Ok(body["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            let repository = r["full_name"].as_str().and_then(Repository::parse)?;
            let repository = repository.with_id(Some(r["id"].as_i64()?.to_string()));
            Some(Found {
                owner: r["owner"]["login"].as_str()?.to_string(),
                permission: permission_from_flags(&r["permissions"])?,
                private: r["private"].as_bool().unwrap_or(false),
                archived: r["archived"].as_bool().unwrap_or(false),
                repository,
            })
        })
        .collect())
}
