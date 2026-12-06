//! Changing who reviews in a project (sc-10232): an organization admin sets the mode and replaces either list from the
//! project's settings. A change is refused whole when anything in it is wrong, and when it would leave nobody able to
//! approve (an admin can take themselves off a list, but not everyone). Every change is recorded in `approval_audit`
//! (who, when, before and after), and each person whose ability to review changed gets an email, like a membership
//! change ([`ApprovalChanged`]).

use laravel::db;
use serde_json::json;

use super::approvers::{Entry, MODES, Rules, allowed, rules};
use crate::models::Project;

/// A change to who reviews: the mode, and either list replaced whole. Lists name people by their GitHub or GitLab
/// login (members of the organization, admins included), and, on the approvers list, GitHub teams as `@org/team`.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub mode: Option<String>,
    pub cant_approve: Option<Vec<String>>,
    pub approvers: Option<Vec<String>>,
}

/// Someone's ability to review in a project changed, for their email.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct ApprovalChanged {
    pub project_id: i64,
    pub user_id: i64,
    pub can_review: bool,
    /// The admin who changed it.
    pub by: Option<i64>,
    /// When (milliseconds), fixed at dispatch: the email's dedupe key.
    pub changed_at: i64,
}

/// Check and save a change to the project's rules, made by `by` (an organization admin). Nothing is saved when
/// anything is refused, or when nothing changes.
///
/// # Errors
/// On a database error, or when GitHub can't be reached to check a team.
pub async fn change(project: &Project, by: Option<i64>, change: Change) -> laravel::Result<Result<(), String>> {
    if let Some(mode) = &change.mode
        && !MODES.contains(&mode.as_str())
    {
        return Ok(Err(
            "approvers_mode must be except (everyone with Write or Admin except the cant_approve list) or \
                       only (only the approvers)"
                .into(),
        ));
    }
    let before = rules(project).await?;
    let mut after = Rules { mode: change.mode.clone().unwrap_or_else(|| before.mode.clone()), ..before.clone() };
    for (blocked, names) in [(true, &change.cant_approve), (false, &change.approvers)] {
        let Some(names) = names else { continue };
        let mut entries: Vec<Entry> = Vec::new();
        for raw in names {
            let name = raw.trim();
            if name.is_empty() {
                continue;
            }
            let entry = match name.strip_prefix('@').filter(|t| t.contains('/')) {
                Some(team) if blocked => {
                    return Ok(Err(format!(
                        "@{team}: a team can only be on the approvers list; cant_approve names people"
                    )));
                }
                Some(team) if !is_team_name(team) => {
                    return Ok(Err(format!(
                        "@{team}: write a GitHub team as @org/team-slug (letters, digits, hyphens; the slug as GitHub \
                         shows it in the team's address)"
                    )));
                }
                Some(team) => match team_refused(project, team).await? {
                    Some(refused) => return Ok(Err(refused)),
                    None => Entry { user_id: None, name: format!("@{}", team.to_lowercase()) },
                },
                None => match member(project, name.trim_start_matches('@')).await? {
                    Ok((user_id, login)) => Entry { user_id: Some(user_id), name: login },
                    Err(refused) => return Ok(Err(refused)),
                },
            };
            if !entries.iter().any(|e| e == &entry || (e.user_id.is_some() && e.user_id == entry.user_id)) {
                entries.push(entry);
            }
        }
        if blocked { after.blocked = entries } else { after.approvers = entries }
    }
    if after == before {
        return Ok(Ok(()));
    }
    let writers = writers(project).await?;
    if !writers.iter().any(|u| allowed(&after, *u) != Some(false)) {
        return Ok(Err(
            "that would leave nobody able to approve in this project: keep at least one member with Write or Admin \
             (or a GitHub team, in only mode) able to"
                .into(),
        ));
    }
    save(project, by, &before, &after).await?;
    let changed_at = laravel::now().timestamp().as_millisecond();
    for user_id in writers {
        if let (Some(was), Some(now)) = (allowed(&before, user_id), allowed(&after, user_id))
            && was != now
        {
            ApprovalChanged { project_id: project.id, user_id, can_review: now, by, changed_at }.dispatch().await?;
        }
    }
    Ok(Ok(()))
}

/// Whether `org/team-slug` is spelled as GitHub spells them, so it can go into an API path as it is.
fn is_team_name(team: &str) -> bool {
    let part = |p: &str, more: &str| {
        p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || more.contains(c))
    };
    team.split_once('/').is_some_and(|(org, slug)| part(org, "") && part(slug, "_."))
}

/// The rules as the audit log keeps them.
fn shown(rules: &Rules) -> serde_json::Value {
    let names = |v: &[Entry]| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    json!({ "mode": rules.mode, "cant_approve": names(&rules.blocked), "approvers": names(&rules.approvers) })
}

/// Write the new rules and the audit row, in one transaction.
async fn save(project: &Project, by: Option<i64>, before: &Rules, after: &Rules) -> laravel::Result<()> {
    let (project_id, mode) = (project.id, after.mode.clone());
    let (was, now) = (shown(before), shown(after));
    let lists = [("blocked", after.blocked.clone()), ("approvers", after.approvers.clone())];
    db::transaction(async |_| {
        db::query!("UPDATE projects SET approvers_mode = {mode}, updated_at = now() WHERE id = {project_id}")
            .update()
            .await?;
        for (list, entries) in &lists {
            let list = *list;
            db::query!("DELETE FROM approval_rules WHERE project_id = {project_id} AND list = {list}").update().await?;
            for e in entries {
                let (user_id, team) = (e.user_id, e.user_id.is_none().then(|| e.name[1..].to_string()));
                db::query!(
                    "INSERT INTO approval_rules (project_id, list, user_id, team, created_by) \
                     VALUES ({project_id}, {list}, {user_id}, {team}, {by})"
                )
                .insert()
                .await?;
            }
        }
        db::query!(
            "INSERT INTO approval_audit (project_id, user_id, before, after) VALUES ({project_id}, {by}, {was}, {now})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// The organization's members who could review by role (Write or Admin).
async fn writers(project: &Project) -> laravel::Result<Vec<i64>> {
    let org = project.organization_id;
    Ok(db::query!("SELECT user_id FROM memberships WHERE organization_id = {org} AND role IN ('member', 'admin')")
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get("user_id").ok())
        .collect())
}

/// The organization's member with this forge login (any case), optionally written `github:login` or `gitlab:login`:
/// their row ID and login as the forge spells it. A read-only member can be named too (on a list, it only matters once
/// their role changes). A login two different members hold (one on GitHub, one on GitLab, or a stale one after a
/// rename) is refused rather than guessed.
async fn member(project: &Project, name: &str) -> laravel::Result<Result<(i64, String), String>> {
    let org = project.organization_id;
    let (forge, login) = match name.split_once(':') {
        Some((forge, login)) if ["github", "gitlab"].contains(&forge.to_lowercase().as_str()) => {
            (Some(forge.to_lowercase()), login)
        }
        _ => (None, name),
    };
    let rows = db::query!(
        // `shown` is the login the lists show for them (approvers::rules), so an unchanged list compares equal
        "SELECT DISTINCT m.user_id, i.forge, (SELECT s.login FROM identities s WHERE s.user_id = m.user_id \
           ORDER BY s.forge = 'github' DESC, s.id LIMIT 1) AS shown \
         FROM memberships m JOIN identities i ON i.user_id = m.user_id \
         WHERE m.organization_id = {org} AND lower(i.login) = lower({login}) AND ({forge}::text IS NULL OR i.forge = {forge})"
    )
    .select()
    .await?;
    let mut found: Vec<(i64, String, String)> = Vec::new();
    for row in rows {
        let user_id: i64 = row.try_get("user_id")?;
        if !found.iter().any(|(u, _, _)| *u == user_id) {
            found.push((user_id, row.try_get("shown")?, row.try_get("forge")?));
        }
    }
    match found.as_slice() {
        [] => Ok(Err(format!(
            "{name} isn't a member of this project's organization: name members by their GitHub or GitLab login"
        ))),
        [(user_id, login, _)] => Ok(Ok((*user_id, login.clone()))),
        _ if forge.is_none() => Ok(Err(format!(
            "{login} is the login of more than one member of this organization: write github:{login} or gitlab:{login}"
        ))),
        _ => Ok(Err(format!(
            "{name} is the login of more than one member of this organization (one may have renamed their account): \
             ask them to sign in to VisualCI again, which updates it"
        ))),
    }
}

/// Why a GitHub team (`org/team`) can't be an approver here, or `None` when it can: the project must be linked to
/// GitHub through the VisualCI App, which must see the team.
async fn team_refused(project: &Project, team: &str) -> laravel::Result<Option<String>> {
    let app = laravel::config().get::<crate::config::GithubApp>().cloned();
    let (Some(installation), Some(app)) = (project.forge_installation.as_deref(), app) else {
        return Ok(Some(format!(
            "@{team}: teams need the project linked to a GitHub repository through the VisualCI GitHub App"
        )));
    };
    let token = crate::forge::github_app::installation_token(&app, installation).await?;
    if crate::forge::github_app::team_exists(&token, team).await? {
        return Ok(None);
    }
    Ok(Some(format!(
        "@{team}: no such team that the VisualCI GitHub App can see (name it as @org/team-slug, in the organization \
         the App is installed on)"
    )))
}
