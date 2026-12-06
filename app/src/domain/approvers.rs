//! Who may review in a project (sc-10232): one check that every way of reviewing goes through (the web app's review
//! and page actions, MCP `review` and `review_page`, and carried approvals).
//!
//! - **Everyone except** (`approvers_mode = 'except'`, the default): every member with Write or Admin reviews,
//!   except the people an organization admin named on the project's "can't approve" list. On that project they read
//!   and comment, like a read-only member.
//! - **Approvers only** (`only`): only the project's approvers review: people, and GitHub teams (`@org/team`, checked
//!   live with the App's installation). Every other member reads and comments until an admin adds them.
//!
//! The lists apply to everyone, organization admins included: GitHub's Maintain makes a VisualCI admin, and most open
//! source maintainers have it, so "5 maintainers, 3 approve" needs admins on the lists. Admins still manage the lists
//! (`approver_lists`), which never leave a project with nobody able to approve. Staff on the admin endpoint always
//! review. A project token approves only when the project's `tokens_can_approve` is on
//! (off by default); rejecting stays open to it, so CI can't approve its own changes but can still turn a build down.
//!
//! The lists are kept per project and per mode, by user and team, never on the membership: a forge sync that rewrites
//! a person's role (or removes and re-adds them) doesn't touch them.

use laravel::db;

use crate::auth::Role;
use crate::models::Project;

/// The project's mode: `except` (everyone with Write, minus its "can't approve" list) or `only` (its approvers).
pub const MODES: [&str; 2] = ["except", "only"];

/// One entry on a list: a person (their forge login, or their name when they have none) or a GitHub team.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    /// The person's row ID; `None` for a team.
    #[serde(skip)]
    pub user_id: Option<i64>,
    /// `alice`, or `@acme/visual-reviewers` for a team.
    pub name: String,
}

/// A project's rules: its mode and both lists (the one the mode doesn't use is kept for when it's switched back).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub mode: String,
    pub blocked: Vec<Entry>,
    pub approvers: Vec<Entry>,
}

/// Who is reviewing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    /// A person (in the web app, or an agent with their OAuth or personal token), with their role in the project's
    /// organization.
    Person { user_id: i64, role: Role },
    /// The project's own token.
    ProjectToken,
    /// Staff on the admin endpoint.
    Staff,
}

/// Whether a review action approves something (approve, accept a variant, ignore a change) rather than turn it down.
#[must_use]
pub fn approves(action: &str) -> bool {
    matches!(action, "approve" | "variant" | "ignore")
}

/// The project's rules, with each person's login.
///
/// # Errors
/// On a database error.
pub async fn rules(project: &Project) -> laravel::Result<Rules> {
    let project_id = project.id;
    let rows = db::query!(
        "SELECT r.list, r.user_id, \
           COALESCE('@' || r.team, \
             (SELECT i.login FROM identities i WHERE i.user_id = u.id ORDER BY i.forge = 'github' DESC, i.id LIMIT 1), \
             u.name) AS name \
         FROM approval_rules r LEFT JOIN users u ON u.id = r.user_id \
         WHERE r.project_id = {project_id} ORDER BY r.team IS NOT NULL, lower(COALESCE(r.team, u.name)), r.id"
    )
    .select()
    .await?;
    let mut rules = Rules { mode: project.approvers_mode.clone(), ..Rules::default() };
    for r in rows {
        let list: String = r.try_get("list")?;
        let entry = Entry { user_id: r.try_get("user_id")?, name: r.try_get("name")? };
        if list == "blocked" { rules.blocked.push(entry) } else { rules.approvers.push(entry) }
    }
    Ok(rules)
}

fn names(entries: &[Entry]) -> String {
    entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Who can approve in the project, for a refusal: its approvers ("alice, @acme/visual-reviewers"), or "every member of
/// the organization with Write or Admin except carol".
#[must_use]
pub fn who_approves(rules: &Rules) -> String {
    if rules.mode == "only" {
        return names(&rules.approvers);
    }
    if rules.blocked.is_empty() {
        return "every member of the organization with Write or Admin".to_string();
    }
    format!("every member of the organization with Write or Admin except {}", names(&rules.blocked))
}

/// Whether `actor` may take this review `action` (approve, reject, variant, ignore) in the project; the refusal says
/// why and who can. Doesn't check the role a review needs (a member, not read-only): callers check that first.
///
/// # Errors
/// On a database error, or when GitHub can't be reached to check a team.
pub async fn may_review(project: &Project, actor: Actor, action: &str) -> laravel::Result<Result<(), String>> {
    match actor {
        Actor::Staff => Ok(Ok(())),
        Actor::ProjectToken => {
            if !approves(action) || project.tokens_can_approve {
                return Ok(Ok(()));
            }
            let who = who_approves(&rules(project).await?);
            Ok(Err(format!(
                "a project token can't approve, accept a variant or ignore a change in this project: it uploads, and \
                 people approve (an admin can turn on \"CI token can approve\" in the project's settings). Rejecting \
                 and commenting still work. Who can approve: {who}"
            )))
        }
        Actor::Person { user_id, .. } => {
            let rules = rules(project).await?;
            if rules.mode == "only" {
                if rules.approvers.iter().any(|e| e.user_id == Some(user_id))
                    || in_a_team(project, &rules.approvers, user_id).await?
                {
                    return Ok(Ok(()));
                }
                return Ok(Err(format!(
                    "only the project's approvers can review: {}. You can read and comment; an admin can add you",
                    who_approves(&rules)
                )));
            }
            if rules.blocked.iter().any(|e| e.user_id == Some(user_id)) {
                return Ok(Err(format!(
                    "an admin turned reviewing off for you in this project: you can read and comment. Who can \
                     approve: {}",
                    who_approves(&rules)
                )));
            }
            Ok(Ok(()))
        }
    }
}

/// Whether a carried approval (the same content approved earlier on the branch) still stands for the person or token
/// who approved it: they may still approve today. A person who's now on the "can't approve" list, or no longer one of
/// the approvers, or who left the organization or became read-only, carries nothing. Nor does someone who approves only
/// through a GitHub team: a conclusion doesn't call GitHub, so their change waits for a review again. With no approver,
/// the review says who it was: a project token's stands while tokens may approve, and any other (VisualCI approving an
/// unchanged or first build, or a review whose person's account is gone, which only a manual delete does) stands.
///
/// # Errors
/// On a database error.
pub async fn still_approves(
    project: &Project,
    approved_by: Option<i64>,
    review_id: Option<i64>,
) -> laravel::Result<bool> {
    let Some(user_id) = approved_by else {
        let Some(review_id) = review_id else { return Ok(true) };
        let source: Option<String> = db::query!("SELECT source FROM reviews WHERE id = {review_id}").scalar().await?;
        return Ok(source.as_deref() != Some("project_token") || project.tokens_can_approve);
    };
    let org = project.organization_id;
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
            .scalar()
            .await?;
    if role.as_deref().and_then(Role::parse).is_none_or(|r| r < Role::Member) {
        return Ok(false);
    }
    Ok(allowed(&rules(project).await?, user_id) == Some(true))
}

/// Whether an approval on the base branch may settle the same change in pull request builds
/// (`inherited::settle_on_approval`): its approver may still approve here, as [`may_review`] decides (a GitHub team
/// counts: this runs in a review's request), with Write or Admin. With no approver, as in [`still_approves`].
///
/// # Errors
/// On a database error, or when GitHub can't be reached to check a team.
pub async fn approval_settles(
    project: &Project,
    approved_by: Option<i64>,
    review_id: Option<i64>,
) -> laravel::Result<bool> {
    let Some(user_id) = approved_by else { return still_approves(project, None, review_id).await };
    let org = project.organization_id;
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
            .scalar()
            .await?;
    let Some(role) = role.as_deref().and_then(Role::parse).filter(|r| *r >= Role::Member) else { return Ok(false) };
    Ok(may_review(project, Actor::Person { user_id, role }, "approve").await?.is_ok())
}

/// Whether the rules let this member (with Write or Admin) review: `None` when only a GitHub team could, which takes a
/// call to GitHub to tell.
#[must_use]
pub fn allowed(rules: &Rules, user_id: i64) -> Option<bool> {
    if rules.mode != "only" {
        return Some(!rules.blocked.iter().any(|e| e.user_id == Some(user_id)));
    }
    if rules.approvers.iter().any(|e| e.user_id == Some(user_id)) {
        return Some(true);
    }
    if rules.approvers.iter().any(|e| e.user_id.is_none()) { None } else { Some(false) }
}

/// Whether the person is in one of the list's GitHub teams, checked live with the project's installation. `false`
/// when the list has no teams, the project isn't on GitHub through the App, or the person has no GitHub login.
async fn in_a_team(project: &Project, entries: &[Entry], user_id: i64) -> laravel::Result<bool> {
    let teams: Vec<&str> = entries.iter().filter(|e| e.user_id.is_none()).map(|e| &e.name[1..]).collect();
    if teams.is_empty() {
        return Ok(false);
    }
    let login: Option<String> =
        db::query!("SELECT login FROM identities WHERE user_id = {user_id} AND forge = 'github' LIMIT 1")
            .scalar()
            .await?;
    let (Some(login), Some(installation)) = (login, project.forge_installation.as_deref()) else { return Ok(false) };
    let Some(app) = laravel::config().get::<crate::config::GithubApp>().cloned() else { return Ok(false) };
    let token = crate::forge::github_app::installation_token(&app, installation).await?;
    for team in teams {
        if crate::forge::github_app::team_member(&token, team, &login).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> Entry {
        Entry { user_id: Some(1), name: name.into() }
    }

    #[test]
    fn a_refusal_names_who_approves() {
        let only = Rules {
            mode: "only".into(),
            approvers: vec![
                person("alice"),
                person("bob"),
                Entry { user_id: None, name: "@org/visual-reviewers".into() },
            ],
            ..Rules::default()
        };
        assert_eq!(who_approves(&only), "alice, bob, @org/visual-reviewers");
        assert_eq!(allowed(&only, 2), None, "maybe in the team");
        let except = Rules { mode: "except".into(), blocked: vec![person("carol")], ..Rules::default() };
        assert_eq!(who_approves(&except), "every member of the organization with Write or Admin except carol");
        assert_eq!((allowed(&except, 1), allowed(&except, 2)), (Some(false), Some(true)));
        assert!(approves("variant") && !approves("reject"));
    }
}
