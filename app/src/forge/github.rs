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

/// How many of a listing's GitHub calls are in flight at once: a sign-in's wait is its slowest chain of calls, not their
/// sum, and four stays well inside GitHub's secondary rate limit on concurrent requests.
const CONCURRENT_CALLS: usize = 4;

/// List what the person's token reaches ([`Reach`]): at most one page of installations and
/// [`SIGN_IN_REPOSITORY_PAGES`] pages of repositories. The first page of each installation's repositories is read at
/// once (each says its total), then the pages left are shared out in installation order and read at once too, so the
/// wait is about three calls long however many it makes.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn reachable(token: &str) -> laravel::Result<Reach> {
    use futures_util::{StreamExt as _, TryStreamExt as _};

    let (installations, _) = page(token, "/user/installations", "installations", 1).await?;
    if installations.len() >= 100 {
        tracing::warn!(shown = SIGN_IN_INSTALLATIONS, "a sign-in can reach more installations than it lists");
    }
    let mut found = Vec::new();
    let mut ids = Vec::new();
    for item in &installations {
        let Some(installation) = item["id"].as_i64() else { continue };
        if let Some(account) = installation_account(installation.to_string(), item) {
            found.push(account);
        }
        ids.push(installation);
    }
    let paths: Vec<String> = ids.iter().map(|id| format!("/user/installations/{id}/repositories")).collect();

    // Each installation's first page, up to the cap: what's past it gets none
    let firsts = usize::try_from(SIGN_IN_REPOSITORY_PAGES).unwrap_or(usize::MAX).min(ids.len());
    // Collected first: a stream over a closure isn't `Send` enough for a job's future
    let calls: Vec<_> = paths[..firsts]
        .iter()
        .cloned()
        .map(|path| async move { page(token, &path, "repositories", 1).await })
        .collect();
    let first_pages: Vec<(Vec<Value>, Option<i64>)> =
        futures_util::stream::iter(calls).buffered(CONCURRENT_CALLS).try_collect().await?;

    // The pages left, shared out in installation order: as many as each one's total needs, up to its own cap
    let mut left = SIGN_IN_REPOSITORY_PAGES - u32::try_from(firsts).unwrap_or(SIGN_IN_REPOSITORY_PAGES);
    let mut more_pages: Vec<(usize, u32)> = Vec::new();
    for (i, (items, total)) in first_pages.iter().enumerate() {
        if items.len() < 100 {
            continue;
        }
        let needed =
            total.map_or(SIGN_IN_PAGES_PER_INSTALLATION, |t| u32::try_from((t + 99) / 100).unwrap_or(u32::MAX));
        let more = needed.min(SIGN_IN_PAGES_PER_INSTALLATION).saturating_sub(1).min(left);
        left -= more;
        more_pages.extend((2..2 + more).map(|n| (i, n)));
    }
    let calls: Vec<_> = more_pages
        .iter()
        .map(|&(i, n)| {
            let path = paths[i].clone();
            async move { page(token, &path, "repositories", n).await }
        })
        .collect();
    let rest: Vec<(Vec<Value>, Option<i64>)> =
        futures_util::stream::iter(calls).buffered(CONCURRENT_CALLS).try_collect().await?;
    let mut by_installation: Vec<Vec<Value>> = first_pages.iter().map(|(items, _)| items.clone()).collect();
    for (&(i, _), (items, _)) in more_pages.iter().zip(rest) {
        by_installation[i].extend(items);
    }

    let mut listings = Vec::new();
    let mut out = Vec::new();
    let mut reachable = Vec::new();
    for (i, installation) in ids.iter().enumerate() {
        let Some(repos) = by_installation.get_mut(i).map(std::mem::take) else {
            listings.push(Listing { installation_id: installation.to_string(), listed: 0, total: None });
            continue;
        };
        let total = first_pages[i].1;
        listings.push(Listing {
            installation_id: installation.to_string(),
            listed: i32::try_from(repos.len()).unwrap_or(i32::MAX),
            total: total.map(|t| i32::try_from(t).unwrap_or(i32::MAX)),
        });
        if total.is_some_and(|t| i64::try_from(repos.len()).unwrap_or(i64::MAX) < t) {
            tracing::warn!(
                installation,
                listed = repos.len(),
                "a sign-in listed only some of an installation's repositories"
            );
        }
        for repo in repos {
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
    if ids.len() > firsts {
        tracing::warn!(
            installations = ids.len() - firsts,
            "a sign-in listed no repositories of some installations: past its page cap"
        );
    }
    Ok(Reach { installations: found, repositories: out, reachable, listings })
}

/// An installation from GitHub's installation object (on `/user/installations`, and `installation` in its webhooks):
/// its `account`, and its `repository_selection`.
#[must_use]
pub fn installation_account(id: String, installation: &Value) -> Option<Installation> {
    let account = &installation["account"];
    Some(Installation {
        id,
        account_id: account["id"].as_i64()?.to_string(),
        account_login: account["login"].as_str()?.to_string(),
        account_type: account["type"].as_str().unwrap_or("User").to_string(),
        repository_selection: repository_selection(installation),
    })
}

/// GitHub's `repository_selection` on an installation object, when it's one of the two it documents.
#[must_use]
pub fn repository_selection(installation: &Value) -> Option<String> {
    installation["repository_selection"].as_str().filter(|s| matches!(*s, "all" | "selected")).map(str::to_string)
}

/// Page `n` of a paged list (`key` in its object, 100 a page), and GitHub's `total_count` when it says.
async fn page(token: &str, path: &str, key: &str, n: u32) -> laravel::Result<(Vec<Value>, Option<i64>)> {
    let response = client::get(format!("{}{path}", api()))
        .token(token)
        .accept_json()
        .query([("per_page", 100), ("page", n)])
        .await?;
    if response.status() == 401 {
        // The person's token: revoked, or expired before it was forgotten
        return Err(laravel::abort_with(401, format!("GitHub {path}: HTTP 401, the token isn't valid")));
    }
    if !response.successful() {
        return Err(laravel::Error::msg(format!("GitHub {path}: HTTP {}", response.status())));
    }
    let body: Value = response.json()?;
    Ok((body[key].as_array().cloned().unwrap_or_default(), body["total_count"].as_i64()))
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
