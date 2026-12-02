//! What the forge says about a project's repository (sc-8619), and what follows from it:
//!
//! - Only a project whose repository is public can be public here: a private repository's screenshots stay private.
//!   When a public project's repository goes private (or it's unlinked), the project is made private, with a notice
//!   for its members.
//! - A public repository with an OSI-approved licence is open source. While the project is also public here (its
//!   builds are part of the deal), its builds draw from the organization's open source pool
//!   (`organizations::OPEN_SOURCE_POOL` a month) before the plan. One that stops qualifying uses the plan's credits
//!   from then on, with a notice on the billing page.
//!
//! Nobody applies. Linking a repository checks it at once, GitHub's `repository` webhook (made public or private,
//! edited) applies a change straight away, and every linked project is checked again once a day, in an hour of its
//! own so the checks spread over the day ([`recheck_due`], from the hourly `forge:sync`). When the forge doesn't answer,
//! nothing changes. Staff can withdraw the pool from a project for misuse (`open_source_withdrawn`, the admin MCP).

use std::future::Future;

use loco_rs::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};

use crate::{
    forge::{Forge, Repository, Visibility},
    models::{
        _entities::{organizations as org_entity, projects as project_entity},
        projects,
    },
    settings::Settings,
};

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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    pub repository_public: bool,
    pub open_source: bool,
    pub note: String,
}

impl Status {
    fn no(repository_public: bool, note: impl Into<String>) -> Self {
        Self { repository_public, open_source: false, note: note.into() }
    }

    /// What the forge's answer about a repository means for a project.
    #[must_use]
    pub fn of(v: &Visibility) -> Self {
        if !v.public {
            return Self::no(false, "Its repository is private.");
        }
        match v.licence.as_deref() {
            Some(l) if OSI_LICENCES.contains(&l) => {
                Self { repository_public: true, open_source: true, note: format!("Public, {l}.") }
            }
            Some("NOASSERTION") => Self::no(true, "Its forge can't tell which licence its repository has."),
            Some(l) => Self::no(true, format!("Its licence ({l}) isn't OSI-approved.")),
            None => Self::no(true, "Its repository has no licence its forge recognises."),
        }
    }
}

/// Check one project with `lookup` (the forge, or a stand-in in tests). `None` when the forge couldn't answer: the
/// project keeps whatever it had.
pub async fn check_with<F, Fut>(project: &project_entity::Model, lookup: F) -> Option<Status>
where
    F: FnOnce(Repository, String) -> Fut,
    Fut: Future<Output = Result<Option<Visibility>>>,
{
    let Some(repo) = Repository::of(project) else {
        return Some(Status::no(false, "It isn't linked to a repository."));
    };
    let hosted = url::Url::parse(&repo.url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "github.com" || h == "gitlab.com");
    let Some(installation) = project.forge_installation.clone() else {
        return Some(Status::no(false, "VisualCI's app or bot doesn't have access to its repository."));
    };
    match lookup(repo, installation).await {
        Err(e) => {
            tracing::warn!(project_id = project.id, error = %e, "couldn't check a project's repository");
            None
        }
        Ok(None) => Some(Status::no(false, "VisualCI can't see its repository.")),
        // A self-managed GitLab answers for itself, and anyone can run one: only github.com and gitlab.com
        // repositories draw on the pool (a self-managed one can still be public).
        Ok(Some(v)) if !hosted => Some(Status::no(
            v.public,
            "Only github.com and gitlab.com repositories count as open source; this one is on a self-managed GitLab.",
        )),
        Ok(Some(v)) => Some(Status::of(&v)),
    }
}

/// Check a project through its forge (a self-managed GitLab through its own instance).
pub async fn check(db: &DatabaseConnection, settings: &Settings, project: &project_entity::Model) -> Option<Status> {
    let forge = match Forge::for_project(db, settings, project).await {
        Ok(f) => f.map(|(forge, _, _)| forge),
        Err(e) => {
            tracing::warn!(project_id = project.id, error = %e, "couldn't reach a project's forge");
            return None;
        }
    };
    check_with(project, |repo, installation| async move {
        match forge {
            Some(f) => f.visibility(&repo, &installation).await,
            None => Err(Error::string("the forge isn't configured")),
        }
    })
    .await
}

/// Record a check on the project. A public project whose repository isn't public any more is made private, with a
/// notice for its members; a project that was drawing from the pool and stops qualifying leaves a notice on its
/// organization's billing page. Returns the project as saved.
///
/// # Errors
/// On a database error.
pub async fn apply(
    db: &DatabaseConnection,
    project: project_entity::Model,
    status: Option<Status>,
) -> Result<project_entity::Model> {
    let Some(status) = status else { return Ok(project) };
    let lost_pool = projects::counts_as_open_source(&project) && !status.open_source;
    let made_private = project.public && !status.repository_public;
    let mut a = project.clone().into_active_model();
    a.repository_public = Set(status.repository_public);
    a.repository_checked_at = Set(Some(chrono::Utc::now().into()));
    a.open_source = Set(status.open_source);
    a.open_source_note = Set(Some(status.note.clone()));
    if made_private {
        a.public = Set(false);
        a.notice = Set(Some(if project.repository_url.is_some() {
            format!("The repository for {} is private now, so its builds are no longer public.", project.slug)
        } else {
            format!("{} isn't linked to a repository now, so its builds are no longer public.", project.slug)
        }));
    }
    let project = a.update(db).await?;
    if made_private {
        tracing::info!(
            project_id = project.id,
            note = status.note,
            "project made private: its repository isn't public"
        );
    }
    // A project made private loses the pool too; the notice on the project says why.
    if lost_pool && !made_private {
        if let Some(org) = org_entity::Entity::find_by_id(project.organization_id).one(db).await? {
            let mut o = org.into_active_model();
            o.billing_problem = Set(Some(format!(
                "{} is no longer an open source project: {} Its builds use the plan's credits from now on.",
                project.slug, status.note
            )));
            o.update(db).await?;
        }
        tracing::info!(project_id = project.id, note = status.note, "project no longer open source");
    }
    Ok(project)
}

/// Check a project and record the result. See [`record`].
///
/// # Errors
/// On a database error.
pub async fn refresh(ctx: &AppContext, project: project_entity::Model) -> Result<project_entity::Model> {
    let settings = Settings::from_context(ctx)?;
    let status = check(&ctx.db, &settings, &project).await;
    record(ctx, project, status).await
}

/// Record a check ([`apply`]) and email the organization about what changed: its admins when the project was made
/// private, the billing email (or the admins) when it stopped drawing from the open source pool. Once per change.
///
/// # Errors
/// On a database error.
pub async fn record(
    ctx: &AppContext,
    project: project_entity::Model,
    status: Option<Status>,
) -> Result<project_entity::Model> {
    let (was_public, was_pool) = (project.public, projects::counts_as_open_source(&project));
    let project = apply(&ctx.db, project, status).await?;
    let made_private = was_public && !project.public;
    let lost_pool = was_pool && !project.open_source && !made_private;
    if !(made_private || lost_pool) {
        return Ok(project);
    }
    let Some(org) = org_entity::Entity::find_by_id(project.organization_id).one(&ctx.db).await? else {
        return Ok(project);
    };
    let now = chrono::Utc::now().timestamp();
    if made_private {
        let kind = crate::notify::Kind::MadePrivate { project: project.slug.clone() };
        let key = format!("made_private:{}:{now}", project.id);
        crate::notify::queue(ctx, &kind, crate::notify::To::Admins(&org), None, &key).await?;
    } else {
        let kind = crate::notify::Kind::OpenSourceLost {
            project: project.slug.clone(),
            reason: project.open_source_note.clone().unwrap_or_default(),
        };
        let key = format!("open_source_lost:{}:{now}", project.id);
        crate::notify::queue(ctx, &kind, crate::notify::To::Billing(&org), None, &key).await?;
    }
    Ok(project)
}

/// Projects checked once a day: the hour (UTC) a project is due in, from its id, so the checks spread over the day.
const HOURS: i64 = 24;

/// The projects due a check at `now`: every project linked to a repository or still marked open source (or public)
/// that's in this hour's share and wasn't checked in the last hour, or that hasn't been checked for over a day (never,
/// or its hour's sync didn't run).
///
/// # Errors
/// On a database error.
pub async fn due(db: &DatabaseConnection, now: chrono::DateTime<chrono::Utc>) -> Result<Vec<project_entity::Model>> {
    use chrono::Timelike;
    use project_entity::Column as C;
    use sea_orm::sea_query::Expr;
    let hour = i64::from(now.hour()) % HOURS;
    let checked_before = |hours: i64| C::RepositoryCheckedAt.lt(now - chrono::Duration::hours(hours));
    Ok(project_entity::Entity::find()
        .filter(
            sea_orm::Condition::any()
                .add(C::RepositoryUrl.is_not_null())
                .add(C::OpenSource.eq(true))
                .add(C::RepositoryPublic.eq(true)),
        )
        .filter(sea_orm::Condition::any().add(C::RepositoryCheckedAt.is_null()).add(checked_before(HOURS + 1)).add(
            sea_orm::Condition::all().add(Expr::cust(format!("projects.id % {HOURS} = {hour}"))).add(checked_before(1)),
        ))
        .all(db)
        .await?)
}

/// `forge:sync`'s part, each hour: check the projects due now ([`due`]). Returns how many were made private or stopped
/// being open source.
///
/// # Errors
/// On a database error.
pub async fn recheck_due(ctx: &AppContext) -> Result<usize> {
    let mut changed = 0;
    for project in due(&ctx.db, chrono::Utc::now()).await? {
        let (was_public, was_open) = (project.public, project.open_source);
        let after = refresh(ctx, project).await?;
        if (was_public && !after.public) || (was_open && !after.open_source) {
            changed += 1;
        }
    }
    Ok(changed)
}
