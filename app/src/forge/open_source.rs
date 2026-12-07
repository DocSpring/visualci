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
//! GitHub's `repository` webhook applies a change at once ([`visibility_changed`], in a queued job), and every linked project is
//! checked again once a day, in an hour of its own so the checks spread over the day ([`due_now`], from the
//! hourly sync). When GitHub doesn't answer, nothing changes. Self-managed GitLab instances follow with sc-8634.

use std::sync::LazyLock;

use laravel::db;
use laravel::event::{Event, listener};
use serde_json::Value;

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
pub(crate) fn osi(id: &str) -> bool {
    OSI_LICENCES.contains(&id) || spdx::license_id(id).is_some_and(|l| l.is_osi_approved())
}

/// The SPDX licence texts askalono matches against, loaded the first time a licence file needs reading.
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

/// What a licence file's text is. askalono's matcher finds the nearest licence, but only a word-for-word copy of that
/// licence's text counts ([`same_words`]): a near match isn't enough, since a licence changed to forbid commercial use
/// scores 0.98 against its original, as high as a real one with an unusual copyright line, and askalono's own
/// normalising drops copyright and title lines wherever they are, restrictions written into them included. `None` only
/// when the licence texts couldn't be loaded.
#[must_use]
pub fn detect(text: &str) -> Option<Detected> {
    use spdx::detection::{LicenseType, TextData};
    let store = STORE.as_ref()?;
    let found = store.analyze(&TextData::new(text));
    // Struck-out or hidden text (Markdown `~`, HTML `<del>`, `<s>`, `<strike>`, a comment) reads as a licence's words
    // but takes them back. No licence text has these.
    let lower = text.to_lowercase();
    if ["~", "<del", "<s>", "<strike", "<!--"].iter().any(|m| lower.contains(m)) {
        return Some(Detected { id: found.name, score: found.score, exact: false });
    }
    if found.license_type == LicenseType::Original
        && spdx::license_id(found.name).is_some_and(|l| same_words(text, l.text(), l))
    {
        return Some(Detected { id: found.name, score: found.score, exact: true });
    }
    // The nearest isn't it word for word, but an OSI licence may be: a licence derived from another can be nearer to a
    // trimmed copy of it (Apache-2.0 without its appendix is nearest to Pixar's).
    let osi_exact = spdx::identifiers::LICENSES
        .iter()
        .filter_map(|l| spdx::license_id(l.name))
        .filter(|l| l.is_osi_approved() && !l.is_deprecated())
        .find(|l| same_words(text, l.text(), *l));
    Some(match osi_exact {
        Some(l) => Detected { id: l.name, score: found.score, exact: true },
        None => Detected { id: found.name, score: found.score, exact: false },
    })
}

/// Whether a licence file is a licence's text word for word: the same words in the same order once case, punctuation,
/// whitespace and list markers (`1.`, `*`, `(a)`) are set aside, and each side's leading notices are
/// ([`without_notices`]: its title, copyright lines, "All rights reserved."). A file may stop at the licence's "END OF
/// TERMS AND CONDITIONS" (Apache-2.0 without its appendix on applying it).
#[must_use]
pub fn same_words(file: &str, licence: &str, id: spdx::LicenseId) -> bool {
    let file = words(&without_notices(file, id));
    let licence = words(&without_notices(licence, id));
    if file.is_empty() {
        return false;
    }
    if file == licence {
        return true;
    }
    let end = ["end", "of", "terms", "and", "conditions"];
    licence.windows(end.len()).position(|w| w == end).is_some_and(|at| file == licence[..at + end.len()])
}

/// A text's words, lowercased, without punctuation or a list marker at the start of a line. A link's `https` is `http`:
/// SPDX's matching guidelines leave a link's protocol free (alphaTab's MPL-2.0 has the Mozilla Foundation's
/// `http://mozilla.org/MPL/2.0/`, SPDX's text `https://`).
pub(crate) fn words(text: &str) -> Vec<String> {
    static MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(\d{1,2}[.)]|[*\-•]|\(([a-z]|[ivx]{1,4}|\d{1,2})\))\s+").expect("a valid pattern")
    });
    text.lines()
        .flat_map(|line| {
            MARKER
                .replace(line, "")
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(|w| if w == "https" { "http".to_string() } else { w.to_string() })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Words that never appear in a notice set aside: a line with one of them may carry terms, so it stays and has to
/// match the licence.
pub(crate) const TERMS: &[&str] = &[
    "use",
    "used",
    "using",
    "commercial",
    "commercially",
    "noncommercial",
    "non",
    "permit",
    "permits",
    "permitted",
    "permission",
    "prohibit",
    "prohibited",
    "forbid",
    "forbidden",
    "not",
    "no",
    "may",
    "must",
    "shall",
    "except",
    "only",
    "without",
    "unless",
    "until",
    "military",
    "sell",
    "sale",
    "purpose",
    "purposes",
    "restrict",
    "restricted",
    "allowed",
    "allow",
    "paid",
    "license",
    "licence",
    "licensed",
    "licenced",
    "terms",
    "condition",
    "conditions",
    "exclusively",
    "exclusive",
    "excluded",
    "exclude",
    "excluding",
    "individuals",
    "individual",
    "personal",
    "private",
    "companies",
    "company",
    "corporations",
    "corporate",
    "businesses",
    "business",
    "government",
    "governments",
    "ethical",
    "evil",
    "weapons",
    "weapon",
    "pay",
    "fee",
    "fees",
    "ai",
    "training",
    "hobbyists",
    "hobby",
    "nonprofit",
    "educational",
    "academic",
    "research",
    "except",
    "unless",
    "solely",
];

/// A licence text without the notices above it: blank lines, a title made only of the licence's own name (`MIT
/// License`, `The MIT License (MIT)`), copyright notices ([`copyright_notice`]: `Copyright (c) 2014-2015 bpampuch`),
/// a line of years and a name under one (`2016-2026 liborm85`), and "All rights reserved.". Anything else ends the
/// notices, so terms written above a licence, or into its copyright line, stay and have to match.
#[must_use]
pub fn without_notices(text: &str, id: spdx::LicenseId) -> String {
    let mut title_words: Vec<String> = words(&format!("{} {}", id.name, id.full_name));
    title_words.extend(["the", "version", "license", "licence"].map(String::from));
    let mut lines = text.lines().peekable();
    let mut after_copyright = false;
    while let Some(line) = lines.peek() {
        let w = words(line);
        let title = !w.is_empty() && w.len() <= 8 && w.iter().all(|w| title_words.contains(w));
        let copyright = copyright_notice(line);
        let notice = w.is_empty()
            || title
            || w == ["all", "rights", "reserved"]
            || copyright
            || (after_copyright && continuation(line));
        if !notice {
            break;
        }
        after_copyright = copyright || (after_copyright && !w.is_empty());
        lines.next();
    }
    lines.collect::<Vec<_>>().join("\n")
}

/// A copyright notice's shape, and nothing more: `Copyright`, `(c)` or `©`, years, and a name of at most twelve words
/// (letters, digits, spaces, `,&'-`, an initial's dot, a dot inside a word, a short part in brackets, an email address
/// or link, "Inc." and the like, "All rights reserved."), with none of the [`TERMS`] words. A sentence after the name
/// (`Acme. Commercial use is prohibited.`) isn't a notice.
///
/// What's left (a decision, 5 Dec 2026): a few words of terms that are none of the [`TERMS`] words, written into a
/// copyright line as if a name, still read as a notice. A name can't be told from such words by its shape. GitHub's
/// own licence detection sets aside every line that starts with "copyright", so this is stricter than GitHub; a
/// project counted wrongly is corrected by support.
#[must_use]
pub fn copyright_notice(line: &str) -> bool {
    static NOTICE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:(?:copyright|\(c\)|©)\s*)+(?:(?:(?:19|20)\d\d(?:\s*[-–]\s*(?:(?:19|20)\d\d|present))?|<year>)\s*,?\s*)*(?:by\s+)?(?P<name>.*)$",
        )
        .expect("a valid pattern")
    });
    let Some(name) = NOTICE.captures(&tidy(line)).and_then(|c| c.name("name")).map(|m| m.as_str().to_string()) else {
        return false;
    };
    plain_name(&name, 12)
}

/// A line of years and a name under a copyright notice (`2016-2026 liborm85`): years first, then at most three words
/// of name, no commas.
#[must_use]
pub fn continuation(line: &str) -> bool {
    static YEARS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(?:19|20)\d\d(?:\s*[-–,]\s*(?:19|20)\d\d)*\s+(?P<name>.*)$").expect("a valid pattern")
    });
    let Some(name) = YEARS.captures(&tidy(line)).and_then(|c| c.name("name")).map(|m| m.as_str().to_string()) else {
        return false;
    };
    !name.contains(',') && plain_name(&name, 3)
}

/// A notice line with what a name may carry set aside: email addresses, links, a short part's brackets (its words are
/// checked as the name's), the dot of "Inc." or an initial, a dot inside a word, a closing "All rights reserved.".
fn tidy(line: &str) -> String {
    static EXTRAS: LazyLock<[regex::Regex; 7]> = LazyLock::new(|| {
        [
            regex::Regex::new(r"<[^<>\s]+@[^<>\s]+>|\S+@\S+\.\S+|\(?https?://\S+\)?").expect("a valid pattern"),
            // A letter in brackets after the start (`Acme (R)`): never terms. A first `(c)` stays for the pattern.
            regex::Regex::new(r"(\S)\s*\(\p{L}\)").expect("a valid pattern"),
            regex::Regex::new(r"\((\p{L}{2,}(?:\s\p{L}+)?)\)").expect("a valid pattern"),
            regex::Regex::new(r"(?i)\b(inc|ltd|llc|co|corp|jr|sr|gmbh|bv|ag|pty|plc|\p{L})\.")
                .expect("a valid pattern"),
            regex::Regex::new(r"(\w)\.(\w)").expect("a valid pattern"),
            regex::Regex::new(r"(?i)[.,]?\s*all rights reserved\.?\s*$").expect("a valid pattern"),
            regex::Regex::new(r"\.\s*$").expect("a valid pattern"),
        ]
    });
    let mut line = line.trim().to_string();
    for (i, pattern) in EXTRAS.iter().enumerate() {
        let with = match i {
            1 => "$1 ",
            2 | 3 => "$1",
            4 => "$1$2",
            _ => "",
        };
        line = pattern.replace_all(&line, with).trim().to_string();
    }
    line
}

/// A name and nothing else: at most `most` words of letters, digits and `,&'’<>-` (a placeholder such as `<copyright
/// holders>` included), with none of the [`TERMS`] words.
fn plain_name(name: &str, most: usize) -> bool {
    static NAME: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[\p{L}\p{N} ,&'’<>\-]*$").expect("a valid pattern"));
    let w = words(name);
    NAME.is_match(name) && w.len() <= most && !w.iter().any(|w| TERMS.contains(&w.as_str()))
}

/// A repository's licence file: its path and text.
#[derive(Debug, Clone)]
pub struct LicenceFile {
    pub path: String,
    pub text: String,
}

/// A licence file, read: its path and what its text is, and for a notice that isn't a licence's text (a GNU notice,
/// [`super::gnu_notice`], or an SPDX summary, [`super::spdx_notice`]) what it was read from, for the note.
#[derive(Debug, Clone)]
pub struct Read {
    pub path: String,
    pub found: Detected,
    pub via: Option<String>,
}

impl LicenceFile {
    /// Read it ([`detect`]). `None` only when the licence texts couldn't be loaded.
    #[must_use]
    pub fn read(&self) -> Option<Read> {
        self.read_with(&[], None, None)
    }

    /// Read it, and when it isn't a licence word for word, as a GNU notice or SPDX summary with texts `beside` it, several
    /// licences, one under a line naming the repository `repo`, a choice, or the licence the manifest names (`manifest`:
    /// its file and licence) with bundled code's notices: the `super::licence_*`, gnu and spdx readers below.
    #[must_use]
    pub fn read_with(
        &self,
        beside: &[LicenceFile],
        repo: Option<&str>,
        manifest: Option<(&str, &str)>,
    ) -> Option<Read> {
        let found = detect(&self.text)?;
        let path = &self.path;
        if !found.exact
            && let Some((id, via)) = super::gnu_notice::read(self, beside)
                .or_else(|| super::spdx_notice::read(self, beside))
                .or_else(|| super::licence_parts::read(self))
                .or_else(|| super::licence_exception::read(self))
                .or_else(|| super::licence_preamble::read(self, repo?))
                .or_else(|| super::licence_choice::read(self, beside))
                .or_else(|| manifest.and_then(|(name, id)| super::licence_bundled::read(self, repo?, name, id)))
        {
            return Some(Read {
                path: path.clone(),
                found: Detected { id, score: found.score, exact: true },
                via: Some(via),
            });
        }
        Some(Read { path: path.clone(), found, via: None })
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
                let from = file.via.as_ref().unwrap_or(path);
                Self { repository_public: true, open_source: true, note: format!("Public, {id}, read from {from}.") }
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
        let Some(repo_api) = github_app::linked_repo_api(p.repository_id.as_deref(), Some(url)) else {
            return Ok(None);
        };
        let Some(repo) = github_app::repository(&token, &repo_api).await? else { return Ok(None) };
        let file = if needs_file(&repo) {
            github_app::licence_file(&token, &repo_api).await?.map(|(path, text)| LicenceFile { path, text })
        } else {
            None
        };
        let (beside, manifest) = match &file {
            Some(f) => super::licence_manifest::companions(&token, &repo_api, &repo, f).await?,
            None => (Vec::new(), None),
        };
        Ok::<_, laravel::Error>(Some((repo, file, beside, manifest)))
    };
    match answer.await {
        Ok(Some((repo, file, beside, manifest))) => {
            // Matching a text against every licence takes a moment: off the async threads. When the licence texts
            // couldn't be loaded, the project keeps what it had.
            let read = tokio::task::spawn_blocking(move || match file {
                Some(file) => {
                    let manifest = manifest.as_ref().map(|(name, id)| (name.as_str(), *id));
                    file.read_with(&beside, repo["name"].as_str(), manifest).map(|read| (repo, Some(read)))
                }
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
        // Its gallery manifest stops linking to its builds (sc-10006). After the notice, which a failed purge mustn't
        // lose: the next check sees the project private already and wouldn't send it.
        if let Err(e) = crate::domain::gallery::purge_manifest(id).await {
            tracing::error!(project_id = id, error = %e, "couldn't purge the gallery manifest of a project made private");
        }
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
/// The check is a queued job ([`super::open_source_refresh`]): it makes more GitHub calls than a request may.
#[listener]
pub async fn visibility_changed(event: Event<RepositoryVisibilityChanged>) -> laravel::Result<()> {
    if event.private {
        if let Some(p) = project(event.project_id).await? {
            record(&p, &Status::no(false, "Its repository is private.")).await?;
        }
    } else {
        super::open_source_refresh::RefreshOpenSource { project_id: event.project_id }.dispatch().await?;
    }
    Ok(())
}

/// Projects checked once a day: the hour (UTC) a project is due in, from its id, so the checks spread over the day.
const HOURS: i64 = 24;

/// The projects due for their daily check now (linked to a repository, or still marked open source or public, in this
/// hour's share and not checked in the last hour, or not checked for over a day), longest unchecked first. The hourly
/// sync checks them with [`refresh`] (`sync::recheck_due`).
///
/// # Errors
/// On a database error.
pub async fn due_now() -> laravel::Result<Vec<i64>> {
    let hour = laravel::now().timestamp().as_second().div_euclid(3600).rem_euclid(HOURS);
    let (day, share) = (HOURS + 1, HOURS);
    db::query!(
        "SELECT id FROM projects WHERE (forge = 'github' OR forge IS NULL) AND deleted_at IS NULL \
           AND (repository_url IS NOT NULL OR open_source OR repository_public) \
           AND (repository_checked_at IS NULL \
             OR repository_checked_at < now() - make_interval(hours => {day}::int) \
             OR (id % {share} = {hour} AND repository_checked_at < now() - interval '1 hour')) \
         ORDER BY repository_checked_at NULLS FIRST, id"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get("id"))
    .collect::<Result<_, _>>()
}

#[cfg(test)]
#[path = "open_source_tests.rs"]
mod tests;
