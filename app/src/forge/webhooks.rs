//! The GitHub App's webhook, `POST /webhooks/github` on the API host (sc-8900, the forge side), ported from today's
//! server. A delivery is checked against `X-Hub-Signature-256` and read into a [`ForgeEvent`]:
//!
//! - merges, closed or reopened pull requests, deleted branches and repository visibility changes are dispatched to
//!   the domain as `forge::events`, once per linked project;
//! - installation changes attach or detach the App's installation on linked projects, so checks stop without errors,
//!   and recheck the access of the people whose memberships those organizations' repositories decide;
//! - membership changes (collaborators, teams, organization members) recheck the people they name ([`RecheckAccess`]).
//!
//! Every event is safe to receive twice. GitLab's project hooks come with the self-managed instances' port.

use std::collections::{HashMap, HashSet};

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use serde_json::{Value, json};
use sha2::Sha256;

use super::events::{BranchClosed, BranchReopened, PullRequestMerged, RepositoryVisibilityChanged};
use super::github_app::{self, GithubApp};
use super::{ForgeKind, Permission, Repository};

/// One delivery, as VisualCI acts on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeEvent {
    Merged {
        repository: Repository,
        head: String,
        base: String,
        merge_commit: String,
    },
    Closed {
        repository: Repository,
        branch: String,
        why: &'static str,
    },
    Reopened {
        repository: Repository,
        branch: String,
    },
    /// The App was installed on these repositories (`installation` set) or removed from them (`None`).
    Installation {
        installation: Option<String>,
        previous: Option<String>,
        repositories: Vec<Repository>,
    },
    /// These people's access may have changed (GitHub user IDs).
    Access {
        people: Vec<String>,
    },
    /// Anyone's access through this installation may have changed (a team's repositories changed).
    AccessAll {
        installation: String,
    },
    RepositoryChanged {
        repository: Repository,
        private: bool,
    },
    Ignored,
}

/// `X-Hub-Signature-256`: `sha256=` and the body's HMAC-SHA256 under the webhook's secret, compared in constant time.
#[must_use]
pub fn signed(secret: &str, header: &str, body: &[u8]) -> bool {
    let Some(hex_sig) = header.strip_prefix("sha256=") else { return false };
    let Ok(sig) = hex::decode(hex_sig) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

fn repositories(list: &Value) -> Vec<Repository> {
    list.as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| {
                    let id = r["id"].as_i64().map(|i| i.to_string());
                    r["full_name"].as_str().and_then(Repository::parse).map(|repo| repo.with_id(id))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The repository an event names, with GitHub's ID for it (which survives a rename).
fn repository(event: &Value) -> Option<Repository> {
    event["repository"]["full_name"]
        .as_str()
        .and_then(Repository::parse)
        .map(|r| r.with_id(event["repository"]["id"].as_i64().map(|i| i.to_string())))
}

/// A pull request's branch: a fork's goes by its head label (`octocat:main`), as the CLI names it, so a fork's `main`
/// isn't taken for the base repository's.
fn pr_branch(event: &Value) -> Option<&str> {
    let pr = &event["pull_request"];
    let head_repo = pr["head"]["repo"]["full_name"].as_str();
    let from_fork = head_repo.is_some() && head_repo != event["repository"]["full_name"].as_str();
    if from_fork { pr["head"]["label"].as_str() } else { pr["head"]["ref"].as_str() }
}

fn deleted_branch(event: &Value, branch: Option<&str>) -> ForgeEvent {
    match (repository(event), branch) {
        (Some(repository), Some(branch)) => {
            ForgeEvent::Closed { repository, branch: branch.to_string(), why: "branch_deleted" }
        }
        _ => ForgeEvent::Ignored,
    }
}

/// One delivery (`X-GitHub-Event` and its body) as a [`ForgeEvent`].
///
/// # Errors
/// A message for a merged pull request without its branches or merge commit.
pub fn read_event(kind: &str, event: &Value) -> Result<ForgeEvent, String> {
    let action = event["action"].as_str().unwrap_or_default();
    let installation = event["installation"]["id"].as_i64().map(|i| i.to_string());
    let person = |v: &Value| v["id"].as_i64().map(|i| vec![i.to_string()]).unwrap_or_default();
    Ok(match (kind, action) {
        ("pull_request", "closed") if event["pull_request"]["merged"] == true => {
            let pr = &event["pull_request"];
            let (Some(repository), Some(head), Some(base), Some(merge)) =
                (repository(event), pr_branch(event), pr["base"]["ref"].as_str(), pr["merge_commit_sha"].as_str())
            else {
                return Err("a merged pull request without its branches or merge commit".into());
            };
            ForgeEvent::Merged {
                repository,
                head: head.to_string(),
                base: base.to_string(),
                merge_commit: merge.to_string(),
            }
        }
        ("pull_request", "closed" | "reopened") => match (repository(event), pr_branch(event)) {
            (Some(repository), Some(branch)) if action == "closed" => {
                ForgeEvent::Closed { repository, branch: branch.to_string(), why: "pull_request" }
            }
            (Some(repository), Some(branch)) => ForgeEvent::Reopened { repository, branch: branch.to_string() },
            _ => ForgeEvent::Ignored,
        },
        // A branch deleted: GitHub sends `delete` (ref_type branch) and a `push` with `deleted: true`
        ("delete", _) if event["ref_type"] == "branch" => deleted_branch(event, event["ref"].as_str()),
        ("push", _) if event["deleted"] == true => {
            deleted_branch(event, event["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/")))
        }
        ("installation", "created" | "unsuspend") => ForgeEvent::Installation {
            installation,
            previous: None,
            repositories: repositories(&event["repositories"]),
        },
        ("installation", "deleted" | "suspend") => ForgeEvent::Installation {
            installation: None,
            previous: installation,
            repositories: repositories(&event["repositories"]),
        },
        ("installation_repositories", "added") => ForgeEvent::Installation {
            installation,
            previous: None,
            repositories: repositories(&event["repositories_added"]),
        },
        ("installation_repositories", "removed") => ForgeEvent::Installation {
            installation: None,
            previous: installation,
            repositories: repositories(&event["repositories_removed"]),
        },
        // Made public or private, or edited: projects linked to it follow at once
        ("repository", "publicized" | "privatized" | "edited") => match repository(event) {
            Some(repository) => ForgeEvent::RepositoryChanged { repository, private: action == "privatized" },
            None => ForgeEvent::Ignored,
        },
        // A collaborator added, removed or changed; someone joined or left a team
        ("member" | "membership", _) => ForgeEvent::Access { people: person(&event["member"]) },
        // Someone joined or left the organization
        ("organization", "member_added" | "member_removed") => {
            ForgeEvent::Access { people: person(&event["membership"]["user"]) }
        }
        // A team's repositories or permission changed, or it was deleted
        ("team", "added_to_repository" | "removed_from_repository" | "edited" | "deleted") => match installation {
            Some(installation) => ForgeEvent::AccessAll { installation },
            None => ForgeEvent::Ignored,
        },
        _ => ForgeEvent::Ignored,
    })
}

/// A project linked to a repository.
struct Linked {
    id: i64,
    organization_id: i64,
    installation: Option<String>,
}

/// The GitHub projects linked to a repository: by GitHub's permanent ID when the delivery has it (a renamed repository
/// is still the same one, and a new repository that took the old name isn't), and links whose ID isn't known yet by
/// URL.
async fn linked(repository: &Repository) -> laravel::Result<Vec<Linked>> {
    let (id, url) = (repository.id.clone(), repository.url.to_lowercase());
    let rows = db::query!(
        "SELECT id, organization_id, forge_installation FROM projects WHERE forge = 'github' AND ( \
           ({id}::text IS NOT NULL AND repository_id = {id}) \
           OR (({id}::text IS NULL OR repository_id IS NULL) AND lower(repository_url) = {url}))"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Linked {
                id: r.try_get("id")?,
                organization_id: r.try_get("organization_id")?,
                installation: r.try_get("forge_installation")?,
            })
        })
        .collect()
}

/// `POST /webhooks/github`.
pub async fn github(
    app: laravel::config::Section<GithubApp>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> laravel::Result<Json<Value>> {
    let Some(secret) = app.webhook_secret.as_deref().filter(|s| !s.is_empty()) else {
        return Err(laravel::abort(404));
    };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    if !signed(secret, &header("x-hub-signature-256"), &body) {
        return Err(laravel::abort_with(401, "bad signature"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    let (kind, delivery) = (header("x-github-event"), header("x-github-delivery"));
    let read = read_event(&kind, &event).map_err(|e| laravel::abort_with(400, e))?;
    let outcome = handle(read).await?;
    tracing::info!(forge = "github", kind, delivery, outcome = %outcome, "webhook");
    Ok(Json(outcome))
}

/// Act on one event; returns what happened, for the delivery's log on GitHub.
///
/// # Errors
/// On a database error.
pub async fn handle(event: ForgeEvent) -> laravel::Result<Value> {
    Ok(match event {
        ForgeEvent::Merged { repository, head, base, merge_commit } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                PullRequestMerged {
                    project_id: p.id,
                    head: head.clone(),
                    base: base.clone(),
                    merge_commit: merge_commit.clone(),
                }
                .dispatch()
                .await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Closed { repository, branch, why } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                BranchClosed { project_id: p.id, branch: branch.clone(), why: why.to_string() }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Reopened { repository, branch } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                BranchReopened { project_id: p.id, branch: branch.clone() }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::RepositoryChanged { repository, private } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                RepositoryVisibilityChanged { project_id: p.id, private }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Installation { installation, previous, repositories } => {
            let mut changed = 0;
            let mut affected = HashSet::new();
            for repository in &repositories {
                for p in linked(repository).await? {
                    // Removal only from the installation being removed; a project already on another keeps it
                    if previous.is_some() && p.installation != previous {
                        continue;
                    }
                    if p.installation == installation {
                        continue;
                    }
                    let (id, to) = (p.id, installation.clone());
                    db::query!("UPDATE projects SET forge_installation = {to}, updated_at = now() WHERE id = {id}")
                        .update()
                        .await?;
                    affected.insert(p.organization_id);
                    changed += 1;
                }
            }
            recheck_organizations(affected.into_iter().collect()).await?;
            if installation.is_some() { json!({ "linked": changed }) } else { json!({ "unlinked": changed }) }
        }
        ForgeEvent::Access { people } => {
            let mut users = Vec::new();
            for person in people {
                let found: Option<i64> = db::query!(
                    "SELECT user_id FROM identities WHERE forge = 'github' AND site = '' AND forge_user_id = {person}"
                )
                .scalar()
                .await?;
                users.extend(found);
            }
            let n = users.len();
            if n > 0 {
                RecheckAccess { user_ids: users }.dispatch().await?;
            }
            json!({ "rechecking": n })
        }
        ForgeEvent::AccessAll { installation } => {
            let orgs: Vec<i64> = db::query!(
                "SELECT DISTINCT organization_id FROM projects WHERE forge = 'github' AND forge_installation = {installation}"
            )
            .select()
            .await?
            .iter()
            .map(|r| r.try_get("organization_id"))
            .collect::<Result<_, _>>()?;
            recheck_organizations(orgs).await?;
            json!({ "rechecking": "installation" })
        }
        ForgeEvent::Ignored => json!({ "ignored": true }),
    })
}

/// Recheck everyone whose membership in these organizations GitHub decides.
async fn recheck_organizations(orgs: Vec<i64>) -> laravel::Result<()> {
    let mut users = HashSet::new();
    for org in orgs {
        let rows = db::query!("SELECT user_id FROM memberships WHERE organization_id = {org} AND source = 'github'")
            .select()
            .await?;
        for r in rows {
            users.insert(r.try_get::<i64>("user_id")?);
        }
    }
    if !users.is_empty() {
        RecheckAccess { user_ids: users.into_iter().collect() }.dispatch().await?;
    }
    Ok(())
}

/// Recheck people's memberships from GitHub through the App: their permission on every repository a project links
/// through an installation decides their role in its organization, as a sign-in does (`auth::memberships::apply`).
/// One person GitHub can't answer for is logged and skipped, so the others still update.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RecheckAccess {
    pub user_ids: Vec<i64>,
}

#[job]
impl RecheckAccess {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        for user_id in self.user_ids {
            if let Err(e) = recheck(&app, user_id).await {
                tracing::warn!(user_id, error = %e, "GitHub access recheck failed");
            }
        }
        Ok(())
    }
}

/// Recheck one person. Returns how many memberships changed.
///
/// # Errors
/// When GitHub can't answer, or on a database error.
pub async fn recheck(app: &GithubApp, user_id: i64) -> laravel::Result<usize> {
    let Some(github_id) = db::query!(
        "SELECT forge_user_id FROM identities WHERE user_id = {user_id} AND forge = 'github' AND site = '' \
         ORDER BY id LIMIT 1"
    )
    .scalar::<String>()
    .await?
    else {
        return Ok(0);
    };
    let rows = db::query!(
        "SELECT DISTINCT ON (lower(repository_url)) repository_url, forge_installation FROM projects \
         WHERE forge = 'github' AND repository_url IS NOT NULL AND forge_installation IS NOT NULL"
    )
    .select()
    .await?;
    let mut permissions: HashMap<String, (Repository, Permission)> = HashMap::new();
    for r in rows {
        let (url, installation): (String, String) = (r.try_get("repository_url")?, r.try_get("forge_installation")?);
        let Some(repository) = Repository::parse(&url) else { continue };
        if let Some(permission) = github_app::permission(app, &repository.path, &installation, &github_id).await? {
            permissions.insert(repository.url.to_lowercase(), (repository, permission));
        }
    }
    let list: Vec<(Repository, Permission)> = permissions.into_values().collect();
    crate::auth::memberships::apply(user_id, ForgeKind::Github, "", &list).await
}
