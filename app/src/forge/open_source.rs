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

/// What a licence file's text is: the licence it's nearest to (an SPDX id), how near (0 to 1), and whether it's that
/// licence word for word.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detected {
    pub id: &'static str,
    pub score: f32,
    pub exact: bool,
}

/// What a licence file's text is. Only a word-for-word licence text counts (`exact`): askalono's normalising (case,
/// punctuation, whitespace, quotes, its own copyright lines) and, failing that, the file without its leading notices
/// ([`without_notices`]). A near match isn't enough: a licence changed to forbid commercial use, or Apache-2.0 under a
/// Commons Clause, scores 0.98 against its original, as high as a real one with an unusual copyright line. `None` only
/// when the licence texts couldn't be loaded.
#[must_use]
pub fn detect(text: &str) -> Option<Detected> {
    use spdx::detection::{LicenseType, TextData};
    let store = STORE.as_ref()?;
    let whole = TextData::new(text);
    let found = store.analyze(&whole);
    let mut detected = Detected {
        id: found.name,
        score: found.score,
        exact: found.license_type == LicenseType::Original && whole.ngram_matches(found.data),
    };
    if !detected.exact {
        let body = TextData::new(&without_notices(text));
        let again = store.analyze(&body);
        if again.license_type == LicenseType::Original && body.ngram_matches(again.data) {
            detected = Detected { id: again.name, score: again.score, exact: true };
        }
    }
    Some(detected)
}

/// A licence file's text without the notices above the licence: blank lines, copyright lines (and their
/// continuations, such as a second line of years and names), "All rights reserved." and a short title that names a
/// licence ("The MIT License (MIT)"). Anything else stops it, so a line of extra terms above a licence stays.
#[must_use]
pub fn without_notices(text: &str) -> String {
    static YEAR: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\b(19|20)\d\d\b").expect("a valid pattern"));
    let mut lines = text.lines();
    let mut rest = Vec::new();
    for line in lines.by_ref() {
        let t = line.trim();
        let lower = t.to_lowercase();
        let words = t.split_whitespace().count();
        let notice = lower.starts_with("copyright") || lower.starts_with("(c)") || t.starts_with('©');
        let title = words <= 6 && (lower.contains("licen") || lower == "all rights reserved.");
        if t.is_empty() || title || ((notice || YEAR.is_match(t)) && words <= 16) {
            continue;
        }
        rest.push(line);
        break;
    }
    rest.extend(lines);
    rest.join("\n")
}

/// A repository's licence file: its path and text.
#[derive(Debug, Clone)]
pub struct LicenceFile {
    pub path: String,
    pub text: String,
}

/// A licence file, read: its path and what its text is.
#[derive(Debug, Clone)]
pub struct Read {
    pub path: String,
    pub found: Detected,
}

impl LicenceFile {
    /// Read it ([`detect`]). `None` only when the licence texts couldn't be loaded.
    #[must_use]
    pub fn read(&self) -> Option<Read> {
        detect(&self.text).map(|found| Read { path: self.path.clone(), found })
    }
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
    pub fn of(repo: &Value, file: Option<&Read>) -> Self {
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
    fn from_file(said_noassertion: bool, file: Option<&Read>) -> Self {
        let github = if said_noassertion {
            "GitHub can't tell which licence its repository has (it says NOASSERTION)"
        } else {
            "GitHub finds no licence in its repository"
        };
        let Some(file) = file else {
            return Self::no(true, format!("{github}, and VisualCI found no licence file to read."));
        };
        let (path, Detected { id, score, exact }) = (&file.path, file.found);
        match (exact, osi(id)) {
            (true, true) => {
                Self { repository_public: true, open_source: true, note: format!("Public, {id}, read from {path}.") }
            }
            (true, false) => Self::no(true, format!("Its {path} is the {id} licence, which isn't OSI-approved.")),
            (false, _) => Self::no(
                true,
                format!(
                    "{github}, and its {path} isn't word for word a licence VisualCI knows (nearest: {id}, {:.0}% \
                     alike). A changed licence can restrict use, so it doesn't count as open source; contact support \
                     if it should.",
                    (score * 100.0).floor()
                ),
            ),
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
            // Matching a text against every licence takes a moment: off the async threads. When the licence texts
            // couldn't be loaded, the project keeps what it had.
            let read = tokio::task::spawn_blocking(move || match file {
                Some(file) => file.read().map(|read| (repo, Some(read))),
                None => Some((repo, None)),
            })
            .await;
            match read {
                Ok(Some((repo, read))) => Some(Status::of(&repo, read.as_ref())),
                Ok(None) => None,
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

    fn read(path: &str, text: &str) -> Read {
        LicenceFile { path: path.into(), text: text.into() }.read().expect("the licence texts load")
    }

    const MIT: &str = "MIT License\n\nCopyright (c) 2021 Jane Doe\n\nPermission is hereby granted, free of charge, \
        to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to \
        deal in the Software without restriction, including without limitation the rights to use, copy, modify, \
        merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the \
        Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this \
        permission notice shall be included in all copies or substantial portions of the Software.\n\nTHE SOFTWARE \
        IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE \
        WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE \
        AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF \
        CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER \
        DEALINGS IN THE SOFTWARE.\n";

    /// pdfmake's LICENSE is MIT with a two-line copyright, and GitHub says NOASSERTION for it: read from the file, it's
    /// open source. Only a word-for-word licence counts: one with changed terms scores as high against its original.
    #[test]
    fn a_licence_github_cant_name_is_read_from_its_file() {
        let noassertion = json!({ "private": false, "license": { "key": "other", "spdx_id": "NOASSERTION" } });
        assert!(needs_file(&noassertion));
        assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "MIT" } })));
        assert!(!needs_file(&json!({ "private": false, "license": { "spdx_id": "BUSL-1.1" } })));
        assert!(!needs_file(&json!({ "private": true, "license": { "spdx_id": "NOASSERTION" } })));

        let pdfmake = read("LICENSE", include_str!("licences/pdfmake-LICENSE"));
        assert_eq!((pdfmake.found.id, pdfmake.found.exact), ("MIT", true), "{pdfmake:?}");
        let s = Status::of(&noassertion, Some(&pdfmake));
        assert!(s.repository_public && s.open_source, "{s:?}");
        assert_eq!(s.note, "Public, MIT, read from LICENSE.");

        // Word for word, whatever the notices above it.
        for text in [
            MIT.to_string(),
            MIT.replace("Jane Doe", "Jane Doe\nCopyright (c) 2023 John Roe and contributors"),
            MIT.replacen("MIT License", "The MIT License (MIT)", 1),
            MIT.split("\n\n").collect::<Vec<_>>().join("\n\n\n"),
        ] {
            let found = read("LICENSE", &text).found;
            assert_eq!((found.id, found.exact), ("MIT", true), "{text}");
        }

        // A changed licence scores high against its original, but isn't it.
        for (changed, text) in [
            ("non-commercial", MIT.replace("free of charge,", "free of charge, for non-commercial purposes only,")),
            ("no selling", MIT.replace(", and/or sell", " and/or")),
            ("a line of terms above it", format!("Non-commercial use only.\n\n{MIT}")),
            ("a sentence after it", format!("{MIT}\nThe Software may not be used for commercial purposes.\n")),
        ] {
            let r = read("LICENSE", &text);
            assert!(r.found.id == "MIT" && r.found.score > 0.9 && !r.found.exact, "{changed}: {r:?}");
            let s = Status::of(&noassertion, Some(&r));
            assert!(!s.open_source, "{changed}: {s:?}");
            assert!(
                s.note.starts_with(
                    "GitHub can't tell which licence its repository has (it says NOASSERTION), and its LICENSE isn't \
                     word for word a licence VisualCI knows (nearest: MIT, "
                ),
                "{}",
                s.note
            );
        }

        // Text that's no licence.
        let s = Status::of(&noassertion, Some(&read("COPYING", "All rights reserved. Ask before using this.")));
        assert!(!s.open_source && s.note.contains("its COPYING isn't word for word"), "{}", s.note);
        let s = Status::of(&noassertion, None);
        assert_eq!(
            s.note,
            "GitHub can't tell which licence its repository has (it says NOASSERTION), and VisualCI found no licence \
             file to read."
        );
    }

    /// BSD-4-Clause isn't OSI-approved (its advertising clause), named by GitHub or not.
    #[test]
    fn bsd_4_clause_is_not_open_source() {
        assert!(!osi("BSD-4-Clause"));
        let s = Status::of(&json!({ "private": false, "license": { "spdx_id": "BSD-4-Clause" } }), None);
        assert!(!s.open_source, "{s:?}");
        assert!(osi("BSD-3-Clause") && osi("Apache-2.0") && osi("ISC"));
    }
}
