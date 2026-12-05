//! What GitHub says about a project's repository (sc-8619; sc-8900, the forge side, ported from today's server), and
//! what follows from it:
//!
//! - Only a project whose repository is public can be public here: a private repository's screenshots stay private.
//!   When a public project's repository goes private (or VisualCI can't see it), the project is made private, with a
//!   notice for its members and an email to its admins.
//! - A public repository with an OSI-approved licence is open source (GitHub's name for it, or, when GitHub can't name
//!   it, what its licence file's text matches: [`detect`]); while the project is also public here, its
//!   builds draw from the organization's open source pool (the domain's credits read `projects.open_source`). One
//!   that stops qualifying uses the plan's credits from then on, with a notice on the billing page and an email.
//!
//! GitHub's `repository` webhook applies a change at once ([`visibility_changed`]), and every linked project is
//! checked again once a day, in an hour of its own so the checks spread over the day ([`recheck_due`], from the
//! hourly sync). When GitHub doesn't answer, nothing changes. Self-managed GitLab instances follow with sc-8634.

use std::sync::LazyLock;

use laravel::db;
use laravel::event::{Event, listener};
use serde_json::Value;

use super::Repository;
use super::events::RepositoryVisibilityChanged;
use super::github_app;
use crate::config::GithubApp;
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

/// How close a licence file's text must be to a licence's own text to count as it (askalono's own "confident" mark):
/// a copyright line or a reflowed paragraph still matches; a licence with changed terms doesn't.
pub const MATCH_SCORE: f32 = 0.8;

/// Whether a licence (an SPDX id) is OSI-approved: the ids GitHub reports, or the SPDX list's own flag.
fn osi(id: &str) -> bool {
    OSI_LICENCES.contains(&id) || spdx::license_id(id).is_some_and(|l| l.is_osi_approved())
}

/// The SPDX licence texts, loaded the first time a licence file needs reading.
static STORE: LazyLock<Option<spdx::detection::Store>> = LazyLock::new(|| {
    spdx::detection::Store::load_inline()
        .inspect_err(|e| tracing::error!(error = %e, "couldn't load the SPDX licence texts"))
        .ok()
});

/// The licence a licence file's text is nearest to (an SPDX id) and how near, 0 to 1. `None` only when the licence
/// texts couldn't be loaded.
#[must_use]
pub fn detect(text: &str) -> Option<(&'static str, f32)> {
    let store = STORE.as_ref()?;
    let found = store.analyze(&spdx::detection::TextData::new(text));
    Some((found.name, found.score))
}

/// A repository's licence file: its path and text.
#[derive(Debug, Clone)]
pub struct LicenceFile {
    pub path: String,
    pub text: String,
}

/// Whether GitHub's answer leaves the licence to read from its file: a public repository whose licence GitHub
/// couldn't name (`NOASSERTION`) or found none it knows.
#[must_use]
pub fn needs_file(repo: &Value) -> bool {
    is_public(repo) && matches!(repo["license"]["spdx_id"].as_str(), None | Some("NOASSERTION"))
}

fn is_public(repo: &Value) -> bool {
    repo["private"] == false && repo["visibility"].as_str().is_none_or(|s| s == "public")
}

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

    /// What GitHub's answer about a repository (`GET /repos/{path}`) means for a project, with its licence file when
    /// GitHub couldn't name the licence ([`needs_file`]).
    #[must_use]
    pub fn of(repo: &Value, file: Option<&LicenceFile>) -> Self {
        if !is_public(repo) {
            return Self::no(false, "Its repository is private.");
        }
        let named = repo["license"]["spdx_id"].as_str();
        match named {
            Some(l) if l != "NOASSERTION" && osi(l) => {
                Self { repository_public: true, open_source: true, note: format!("Public, {l}.") }
            }
            Some(l) if l != "NOASSERTION" => Self::no(true, format!("Its licence ({l}) isn't OSI-approved.")),
            _ => Self::from_file(named.is_some(), file),
        }
    }

    /// GitHub couldn't name the licence (`said_noassertion`) or found none: what its licence file's text matches.
    fn from_file(said_noassertion: bool, file: Option<&LicenceFile>) -> Self {
        let github = if said_noassertion {
            "GitHub can't tell which licence its repository has (it says NOASSERTION)"
        } else {
            "GitHub finds no licence in its repository"
        };
        let Some(file) = file else {
            return Self::no(true, format!("{github}, and VisualCI found no licence file to read."));
        };
        let path = &file.path;
        match detect(&file.text) {
            Some((id, score)) if score >= MATCH_SCORE && osi(id) => {
                Self { repository_public: true, open_source: true, note: format!("Public, {id}, read from {path}.") }
            }
            Some((id, score)) if score >= MATCH_SCORE => {
                Self::no(true, format!("Its {path} is the {id} licence, which isn't OSI-approved."))
            }
            Some((id, score)) => Self::no(
                true,
                format!(
                    "{github}, and its {path} doesn't match a known licence closely enough (nearest: {id}, {:.0}% alike).",
                    score * 100.0
                ),
            ),
            None => Self::no(true, format!("{github}, and VisualCI couldn't read its {path}.")),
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
}

async fn project(id: i64) -> laravel::Result<Option<Project>> {
    let Some(r) = db::query!(
        "SELECT id, organization_id, slug, public, repository_url, repository_id, forge_installation, \
           (open_source AND public AND NOT open_source_withdrawn) AS counts \
         FROM projects WHERE id = {id} AND (forge = 'github' OR forge IS NULL)"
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
    let answer = async {
        let token = github_app::installation_token(app, installation).await?;
        // By GitHub's ID when known, so a rename can't mislead it
        let path = match p.repository_id.as_deref() {
            Some(id) => github_app::repository_path(&token, id).await?,
            None => Repository::parse(url).map(|r| r.path),
        };
        let Some(path) = path else { return Ok(None) };
        let Some(repo) = github_app::repository(&token, &path).await? else { return Ok(None) };
        let file = if needs_file(&repo) {
            github_app::licence_file(&token, &path).await?.map(|(path, text)| LicenceFile { path, text })
        } else {
            None
        };
        Ok::<_, laravel::Error>(Some((repo, file)))
    };
    match answer.await {
        Ok(Some((repo, file))) => {
            // Matching a text against every licence takes a moment: off the async threads
            let status = tokio::task::spawn_blocking(move || Status::of(&repo, file.as_ref())).await;
            match status {
                Ok(status) => Some(status),
                Err(e) => {
                    tracing::error!(project_id = p.id, error = %e, "couldn't read a project's licence");
                    None
                }
            }
        }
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
        "SELECT id FROM projects WHERE (forge = 'github' OR forge IS NULL) AND deleted_at IS NULL \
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
        let s = Status::of(&json!({ "private": false, "visibility": "public", "license": { "spdx_id": "MIT" } }), None);
        assert!(s.repository_public && s.open_source);
        let s = Status::of(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } }), None);
        assert!(s.repository_public && !s.open_source && s.note.contains("BUSL-1.1"));
        let s = Status::of(&json!({ "private": false, "license": null }), None);
        assert!(!s.open_source);
        assert_eq!(s.note, "GitHub finds no licence in its repository, and VisualCI found no licence file to read.");
        let s = Status::of(&json!({ "private": true, "license": { "spdx_id": "MIT" } }), None);
        assert!(!s.repository_public && !s.open_source);
        let s = Status::of(&json!({ "private": false, "visibility": "internal" }), None);
        assert!(!s.repository_public);
    }

    fn file(path: &str, text: &str) -> LicenceFile {
        LicenceFile { path: path.into(), text: text.into() }
    }

    /// pdfmake's LICENSE is MIT with a two-line copyright, and GitHub says NOASSERTION for it: read from the file, it's
    /// open source.
    #[test]
    fn a_licence_github_cant_name_is_read_from_its_file() {
        let noassertion = json!({ "private": false, "license": { "key": "other", "spdx_id": "NOASSERTION" } });
        assert!(needs_file(&noassertion));
        assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "MIT" } })));
        assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } })));
        assert!(!needs_file(&json!({ "private": true, "license": { "spdx_id": "NOASSERTION" } })));

        let pdfmake = file("LICENSE", include_str!("licences/pdfmake-LICENSE"));
        let (id, score) = detect(&pdfmake.text).unwrap();
        assert_eq!(id, "MIT");
        assert!(score >= MATCH_SCORE, "{score}");
        let s = Status::of(&noassertion, Some(&pdfmake));
        assert!(s.repository_public && s.open_source, "{s:?}");
        assert_eq!(s.note, "Public, MIT, read from LICENSE.");

        // A licence that isn't OSI-approved, named from its file.
        let busl = "Business Source License 1.1\n\nParameters\n\nLicensor: Acme\nLicensed Work: Acme\n\n\
                    Terms\n\nThe Licensor hereby grants you the right to copy, modify, create derivative works, \
                    redistribute, and make non-production use of the Licensed Work.";
        let s = Status::of(&noassertion, Some(&file("LICENSE.md", busl)));
        assert!(!s.open_source, "{s:?}");

        // Text that's no licence: says what GitHub said, the file and the nearest licence.
        let s = Status::of(&noassertion, Some(&file("COPYING", "All rights reserved. Ask before using this.")));
        assert!(!s.open_source);
        assert!(
            s.note.starts_with(
                "GitHub can't tell which licence its repository has (it says NOASSERTION), and its COPYING doesn't \
                 match a known licence closely enough (nearest: "
            ),
            "{}",
            s.note
        );
        let s = Status::of(&noassertion, None);
        assert_eq!(
            s.note,
            "GitHub can't tell which licence its repository has (it says NOASSERTION), and VisualCI found no licence \
             file to read."
        );
    }
}
