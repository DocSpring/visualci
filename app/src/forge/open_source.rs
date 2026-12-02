//! What GitHub says about a project's repository (sc-8619; sc-8900, the forge side, ported from today's server), and
//! what follows from it:
//!
//! - Only a project whose repository is public can be public here: a private repository's screenshots stay private.
//!   When a public project's repository goes private (or VisualCI can't see it), the project is made private, with a
//!   notice for its members and an email to its admins.
//! - A public repository with an OSI-approved licence is open source; while the project is also public here, its
//!   builds draw from the organization's open source pool (the domain's credits read `projects.open_source`). One
//!   that stops qualifying uses the plan's credits from then on, with a notice on the billing page and an email.
//!
//! GitHub's `repository` webhook applies a change at once ([`visibility_changed`]), and every linked project is
//! checked again once a day, in an hour of its own so the checks spread over the day ([`recheck_due`], from the
//! hourly sync). When GitHub doesn't answer, nothing changes. Self-managed GitLab instances follow with sc-8634.

use laravel::db;
use laravel::event::{Event, listener};
use serde_json::Value;

use super::Repository;
use super::events::RepositoryVisibilityChanged;
use super::github_app::{self, GithubApp};
use crate::notify::{self, Kind, To};

/// OSI-approved licences, by the SPDX ids GitHub reports (the common ones; GitHub names only licences it recognises).
pub const OSI_LICENCES: &[&str] = &[
    "0BSD",
    "AFL-3.0",
    "AGPL-3.0",
    "AGPL-3.0-only",
    "AGPL-3.0-or-later",
    "Apache-2.0",
    "Artistic-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-3-Clause-Clear",
    "BSD-4-Clause",
    "BSL-1.0",
    "CECILL-2.1",
    "ECL-2.0",
    "EPL-1.0",
    "EPL-2.0",
    "EUPL-1.1",
    "EUPL-1.2",
    "GPL-2.0",
    "GPL-2.0-only",
    "GPL-2.0-or-later",
    "GPL-3.0",
    "GPL-3.0-only",
    "GPL-3.0-or-later",
    "ISC",
    "LGPL-2.1",
    "LGPL-2.1-only",
    "LGPL-2.1-or-later",
    "LGPL-3.0",
    "LGPL-3.0-only",
    "LGPL-3.0-or-later",
    "LPPL-1.3c",
    "MIT",
    "MIT-0",
    "MPL-2.0",
    "MS-PL",
    "MS-RL",
    "MulanPSL-2.0",
    "NCSA",
    "OFL-1.1",
    "OSL-3.0",
    "PostgreSQL",
    "UPL-1.0",
    "Unlicense",
    "Zlib",
];

/// What a check found: whether the repository is public, whether the project is open source, and why not (or its
/// licence when it is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub repository_public: bool,
    pub open_source: bool,
    pub note: String,
}

impl Status {
    fn no(repository_public: bool, note: impl Into<String>) -> Self {
        Self { repository_public, open_source: false, note: note.into() }
    }

    /// What GitHub's answer about a repository (`GET /repos/{path}`) means for a project.
    #[must_use]
    pub fn of(repo: &Value) -> Self {
        let public = repo["private"] == false && repo["visibility"].as_str().is_none_or(|s| s == "public");
        if !public {
            return Self::no(false, "Its repository is private.");
        }
        match repo["license"]["spdx_id"].as_str() {
            Some(l) if OSI_LICENCES.contains(&l) => {
                Self { repository_public: true, open_source: true, note: format!("Public, {l}.") }
            }
            Some("NOASSERTION") => Self::no(true, "Its forge can't tell which licence its repository has."),
            Some(l) => Self::no(true, format!("Its licence ({l}) isn't OSI-approved.")),
            None => Self::no(true, "Its repository has no licence its forge recognises."),
        }
    }
}

/// A project as a check needs it.
struct Project {
    id: i64,
    organization_id: i64,
    slug: String,
    public: bool,
    counts: bool,
    repository_url: Option<String>,
    repository_id: Option<String>,
    installation: Option<String>,
    gitlab: bool,
}

async fn project(id: i64) -> laravel::Result<Option<Project>> {
    let Some(r) = db::query!(
        "SELECT id, organization_id, slug, public, repository_url, repository_id, forge_installation, \
           (open_source AND public AND NOT open_source_withdrawn) AS counts, forge = 'gitlab' AS gitlab \
         FROM projects WHERE id = {id} AND (forge IN ('github', 'gitlab') OR forge IS NULL)"
    )
    .select_one()
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(Project {
        id: r.try_get("id")?,
        organization_id: r.try_get("organization_id")?,
        slug: r.try_get("slug")?,
        public: r.try_get("public")?,
        counts: r.try_get("counts")?,
        repository_url: r.try_get("repository_url")?,
        repository_id: r.try_get("repository_id")?,
        installation: r.try_get("forge_installation")?,
        gitlab: r.try_get::<Option<bool>>("gitlab")?.unwrap_or(false),
    }))
}

/// Ask GitHub about a project's repository. `None` when GitHub couldn't answer: the project keeps what it had.
async fn check(app: &GithubApp, p: &Project) -> Option<Status> {
    let Some(url) = p.repository_url.as_deref() else {
        return Some(Status::no(false, "It isn't linked to a repository."));
    };
    let Some(installation) = p.installation.as_deref() else {
        return Some(Status::no(false, "VisualCI's app or bot doesn't have access to its repository."));
    };
    if p.gitlab {
        return check_gitlab(p).await;
    }
    let answer = async {
        let token = github_app::installation_token(app, installation).await?;
        // By GitHub's ID when known, so a rename can't mislead it
        let path = match p.repository_id.as_deref() {
            Some(id) => github_app::repository_path(&token, id).await?,
            None => Repository::parse(url).map(|r| r.path),
        };
        match path {
            Some(path) => github_app::repository(&token, &path).await,
            None => Ok(None),
        }
    };
    match answer.await {
        Ok(Some(repo)) => Some(Status::of(&repo)),
        Ok(None) => Some(Status::no(false, "VisualCI can't see its repository.")),
        Err(e) => {
            tracing::warn!(project_id = p.id, error = %e, "couldn't check a project's repository");
            None
        }
    }
}

/// Record a check, and tell the organization what changed: a public project whose repository isn't public any more
/// is made private (a notice on the project, an email to its admins); one that was drawing from the pool and stops
/// qualifying leaves a notice on the billing page and emails the billing contact. Returns whether it changed either.
///
/// # Errors
/// On a database error.
/// A GitLab project, through its bot or access token. A self-managed GitLab answers for itself, and anyone can run
/// one: only github.com and gitlab.com repositories draw on the pool (a self-managed one can still be public).
async fn check_gitlab(p: &Project) -> Option<Status> {
    let answer = async {
        let Some(project) = crate::models::Project::find(p.id).await? else { return Ok(None) };
        let Some((base, token, repository)) = super::gitlab_hooks::access(&project).await? else {
            return Ok(Some(None));
        };
        let path = repository.id.clone().unwrap_or_else(|| repository.path.clone());
        let repo = super::gitlab::project_with_licence(&base, &token, &path).await?;
        Ok::<_, laravel::Error>(Some(Some((base, repo))))
    };
    match answer.await {
        Ok(None) => None,
        Ok(Some(None)) => Some(Status::no(false, "VisualCI's app or bot doesn't have access to its repository.")),
        Ok(Some(Some((_, None)))) => Some(Status::no(false, "VisualCI can't see its repository.")),
        Ok(Some(Some((base, Some(repo))))) => {
            let public = repo["visibility"] == "public";
            if !base.eq_ignore_ascii_case("https://gitlab.com") {
                return Some(Status::no(
                    public,
                    "Only github.com and gitlab.com repositories count as open source; this one is on a self-managed \
                     GitLab.",
                ));
            }
            // GitLab names licences by a lowercase key (`mit`, `apache-2.0`): as an SPDX id where it's one we know
            let licence = repo["license"]["key"].as_str().map(|key| {
                OSI_LICENCES
                    .iter()
                    .find(|l| l.eq_ignore_ascii_case(key))
                    .map_or_else(|| key.to_string(), |l| (*l).to_string())
            });
            Some(Status::of(&serde_json::json!({
                "private": !public, "visibility": repo["visibility"], "license": { "spdx_id": licence },
            })))
        }
        Err(e) => {
            tracing::warn!(project_id = p.id, error = %e, "couldn't check a project's repository");
            None
        }
    }
}

async fn record(p: &Project, status: &Status) -> laravel::Result<bool> {
    let made_private = p.public && !status.repository_public;
    let lost_pool = p.counts && !status.open_source && !made_private;
    let (id, public, open_source, note) = (p.id, status.repository_public, status.open_source, status.note.clone());
    let notice = made_private.then(|| match p.repository_url {
        Some(_) => format!("The repository for {} is private now, so its builds are no longer public.", p.slug),
        None => format!("{} isn't linked to a repository now, so its builds are no longer public.", p.slug),
    });
    db::query!(
        "UPDATE projects SET repository_public = {public}, repository_checked_at = now(), open_source = {open_source}, \
           open_source_note = {note}, public = public AND NOT {made_private}, notice = COALESCE({notice}, notice), \
           updated_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    let org = p.organization_id;
    let now = laravel::now().timestamp().as_second();
    if made_private {
        tracing::info!(project_id = id, note = status.note, "project made private: its repository isn't public");
        let kind = Kind::MadePrivate { project: p.slug.clone() };
        notify::queue(&kind, To::Admins(org), None, &format!("made_private:{id}:{now}")).await?;
    } else if lost_pool {
        let problem = format!(
            "{} is no longer an open source project: {} Its builds use the plan's credits from now on.",
            p.slug, status.note
        );
        db::query!("UPDATE organizations SET billing_problem = {problem}, updated_at = now() WHERE id = {org}")
            .update()
            .await?;
        tracing::info!(project_id = id, note = status.note, "project no longer open source");
        let kind = Kind::OpenSourceLost { project: p.slug.clone(), reason: status.note.clone() };
        notify::queue(&kind, To::Billing(org), None, &format!("open_source_lost:{id}:{now}")).await?;
    }
    Ok(made_private || lost_pool)
}

/// Check one project and record the result. Returns whether it was made private or stopped being open source.
///
/// # Errors
/// On a database error.
pub async fn refresh(app: &GithubApp, project_id: i64) -> laravel::Result<bool> {
    let Some(p) = project(project_id).await? else { return Ok(false) };
    match check(app, &p).await {
        Some(status) => record(&p, &status).await,
        None => Ok(false),
    }
}

/// GitHub's `repository` webhook: made private (GitHub's word is enough), or made public or edited (asked again).
#[listener]
pub async fn visibility_changed(
    event: Event<RepositoryVisibilityChanged>,
    app: laravel::config::Section<GithubApp>,
) -> laravel::Result<()> {
    if event.private {
        if let Some(p) = project(event.project_id).await? {
            record(&p, &Status::no(false, "Its repository is private.")).await?;
        }
    } else {
        refresh(&app, event.project_id).await?;
    }
    Ok(())
}

/// Projects checked once a day: the hour (UTC) a project is due in, from its id, so the checks spread over the day.
const HOURS: i64 = 24;

/// The hourly sync's part: check the projects due now (linked to a repository, or still marked open source or
/// public, in this hour's share and not checked in the last hour, or not checked for over a day). Returns how many
/// were made private or stopped being open source.
///
/// # Errors
/// On a database error.
pub async fn recheck_due(app: &GithubApp) -> laravel::Result<usize> {
    let hour = laravel::now().timestamp().as_second().div_euclid(3600).rem_euclid(HOURS);
    let (day, share) = (HOURS + 1, HOURS);
    let due: Vec<i64> = db::query!(
        "SELECT id FROM projects WHERE (forge IN ('github', 'gitlab') OR forge IS NULL) \
           AND (repository_url IS NOT NULL OR open_source OR repository_public) \
           AND (repository_checked_at IS NULL \
             OR repository_checked_at < now() - make_interval(hours => {day}::int) \
             OR (id % {share} = {hour} AND repository_checked_at < now() - interval '1 hour'))"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get("id"))
    .collect::<Result<_, _>>()?;
    let mut changed = 0;
    for id in due {
        changed += usize::from(refresh(app, id).await?);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_public_repository_with_an_osi_licence_is_open_source() {
        let s = Status::of(&json!({ "private": false, "visibility": "public", "license": { "spdx_id": "MIT" } }));
        assert!(s.repository_public && s.open_source);
        let s = Status::of(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } }));
        assert!(s.repository_public && !s.open_source && s.note.contains("BUSL-1.1"));
        let s = Status::of(&json!({ "private": false, "license": null }));
        assert!(!s.open_source);
        let s = Status::of(&json!({ "private": true, "license": { "spdx_id": "MIT" } }));
        assert!(!s.repository_public && !s.open_source);
        let s = Status::of(&json!({ "private": false, "visibility": "internal" }));
        assert!(!s.repository_public);
    }
}
