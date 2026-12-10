//! README badges (sc-8901): two badges about a public project's default branch, where everything shown is approved.
//!
//! - **Coverage** (`/badge/<org>/<project>.svg`): how many snapshots its approved baselines hold, `visual tests |
//!   1,284 snapshots`. A project of documents only counts their pages (`312 PDF pages`), and one of text only reads
//!   `snapshots | 13,005`.
//! - **Status** (`/badge/<org>/<project>/status.svg`): `passing`, or `failing` when the newest finished
//!   default-branch build of a suite failed (a render or upload error, or never finalized: timed out). A rejected
//!   change isn't a failure.
//!
//! A private or unknown project gets the same neutral `visual tests | unknown`, byte for byte and with the same
//! headers, so a badge never tells whether a private project exists. The SVGs are drawn by the `shields` crate in
//! shields.io's styles and widths; `.json` gives shields.io's endpoint format. Nothing here costs credits: Cloudflare
//! keeps each answer until a default-branch build changes (`jobs::purge_gallery` purges [`urls`]).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use laravel::db;
use laravel::db::Json;

use super::environments::SHARED;
use visualci_core::thousands;

use crate::models::{Build, Organization, Project, Render};

/// Which badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Coverage,
    Status,
}

/// A badge's two halves and its colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub label: String,
    pub message: String,
    pub color: &'static str,
}

/// VisualCI's cobalt, for a count.
const BLUE: &str = "#2b4fd8";
const GREEN: &str = "#3c9a3f";
const RED: &str = "#d73a2f";
const GREY: &str = "#8a8a8a";

/// The label every badge has, but a text-only project's coverage.
const LABEL: &str = "visual tests";

/// VisualCI's mark: two overlapping pages, white outlines on the label's grey (shields.io's `#555`).
const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="5 5 22 22" fill="none"><rect x="7" y="6" width="11" height="15" rx="1.5" stroke="#fff" stroke-width="2"/><rect x="14" y="11" width="11" height="15" rx="1.5" fill="#555" stroke="#fff" stroke-width="2"/></svg>"##;

/// The styles a badge comes in, as shields.io names them (`?style=`). `flat` is the default.
pub const STYLES: [&str; 3] = ["flat", "flat-square", "for-the-badge"];

impl Badge {
    fn new(label: &str, message: impl Into<String>, color: &'static str) -> Self {
        Self { label: label.to_string(), message: message.into(), color }
    }

    /// What a private or unknown project gets.
    #[must_use]
    pub fn unknown() -> Self {
        Self::new(LABEL, "unknown", GREY)
    }

    /// The SVG in a style from [`STYLES`] (anything else draws `flat`).
    #[must_use]
    pub fn svg(&self, style: &str) -> String {
        let style = match style {
            "flat-square" => shields::BadgeStyle::FlatSquare,
            "for-the-badge" => shields::BadgeStyle::ForTheBadge,
            _ => shields::BadgeStyle::Flat,
        };
        shields::render_badge_svg(&shields::BadgeParams {
            style,
            message_color: Some(self.color),
            logo: Some(LOGO),
            ..shields::BadgeParams::new(&self.label, &self.message)
        })
    }

    /// shields.io's endpoint format (`img.shields.io/endpoint?url=…`), for anyone who wants another of its styles.
    #[must_use]
    pub fn endpoint(&self) -> serde_json::Value {
        serde_json::json!({
            "schemaVersion": 1,
            "label": self.label,
            "message": self.message,
            "color": self.color.trim_start_matches('#'),
            "logoSvg": LOGO,
        })
    }
}

fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// What a project's approved baselines hold: screenshots, documents and their pages, and texts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub images: i64,
    pub documents: i64,
    pub pages: i64,
    pub texts: i64,
}

impl Counts {
    /// The coverage badge for these counts.
    #[must_use]
    pub fn badge(&self) -> Badge {
        let snapshots = self.images + self.documents + self.texts;
        if self.images == 0 && self.documents > 0 && self.texts == 0 {
            Badge::new(LABEL, plural(self.pages, "PDF page", "PDF pages"), BLUE)
        } else if self.images == 0 && self.documents == 0 && self.texts > 0 {
            Badge::new("snapshots", thousands(self.texts), BLUE)
        } else {
            Badge::new(LABEL, plural(snapshots, "snapshot", "snapshots"), BLUE)
        }
    }
}

/// The newest default-branch CI build of each suite in these states, oldest suite name first.
async fn newest(project: &Project, finished: bool) -> laravel::Result<Vec<Build>> {
    let (project_id, branch) = (project.id, project.default_branch.clone());
    db::query!(
        "SELECT DISTINCT ON (name) * FROM builds WHERE project_id = {project_id} AND branch = {branch} \
           AND mode = 'ci' AND (state = 'completed' OR ({finished} AND state = 'failed')) ORDER BY name, id DESC"
    )
    .select_as()
    .await
}

/// The status badge: from each suite's newest finished default-branch build.
///
/// # Errors
/// On a database error.
pub async fn status(project: &Project) -> laravel::Result<Badge> {
    let builds = newest(project, true).await?;
    if builds.is_empty() {
        return Ok(Badge::new(LABEL, "no builds", GREY));
    }
    let failing = builds.iter().any(|b| matches!(super::builds::result(b), "failed" | "timed_out"));
    Ok(if failing { Badge::new(LABEL, "failing", RED) } else { Badge::new(LABEL, "passing", GREEN) })
}

/// Counts worked out before, by project: kept while the project's suites' newest builds and its approvals are the
/// same (a purge is followed by a request for each style, and working the counts out resolves every baseline).
fn cache() -> &'static Mutex<HashMap<i64, (String, Counts)>> {
    static CACHE: OnceLock<Mutex<HashMap<i64, (String, Counts)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the counts depend on: each suite's newest completed build and the project's approvals.
async fn fingerprint(project: &Project, builds: &[Build]) -> laravel::Result<String> {
    let project_id = project.id;
    let row = db::query!(
        "SELECT COUNT(*)::BIGINT AS n, COALESCE(MAX(id), 0)::BIGINT AS last FROM baselines WHERE project_id = {project_id}"
    )
    .select()
    .await?;
    let (n, last): (i64, i64) = match row.first() {
        Some(r) => (r.try_get("n")?, r.try_get("last")?),
        None => (0, 0),
    };
    let ids: Vec<String> = builds.iter().map(|b| format!("{}:{}", b.id, b.review_state)).collect();
    Ok(format!("{n}/{last}/{}", ids.join(",")))
}

/// The coverage badge: what the next build of each suite on the default branch would compare with.
///
/// # Errors
/// On a database error.
pub async fn coverage(project: &Project) -> laravel::Result<Badge> {
    let builds = newest(project, false).await?;
    if builds.is_empty() {
        return Ok(Badge::new(LABEL, "no builds", GREY));
    }
    let key = fingerprint(project, &builds).await?;
    if let Some((k, counts)) = cache().lock().unwrap_or_else(|e| e.into_inner()).get(&project.id)
        && *k == key
    {
        return Ok(counts.badge());
    }
    let counts = count(project, &builds).await?;
    let mut cached = cache().lock().unwrap_or_else(|e| e.into_inner());
    if cached.len() > 10_000 {
        cached.clear();
    }
    cached.insert(project.id, (key, counts));
    Ok(counts.badge())
}

async fn count(project: &Project, builds: &[Build]) -> laravel::Result<Counts> {
    let mut counts = Counts::default();
    let mut renders = Vec::new();
    for newest in builds {
        // As the gallery does: resolve as a build just after the newest.
        let mut next = newest.clone();
        next.id = i64::MAX;
        next.parent_commits =
            Json(std::iter::once(newest.commit_sha.clone()).chain(newest.parent_commits.iter().cloned()).collect());
        let (resolved, _) = super::baselines::resolve(&next, project).await?;
        for r in resolved.values() {
            let s = &r.snapshot;
            if s.environment != next.environment && s.environment != SHARED {
                continue;
            }
            match s.kind.as_str() {
                "image" => counts.images += 1,
                "document" => {
                    counts.documents += 1;
                    renders.extend(s.render_id);
                }
                "text" => counts.texts += 1,
                _ => {}
            }
        }
    }
    for chunk in renders.chunks(10_000) {
        for render in Render::query().filter(Render::id.is_in(chunk.to_vec())).get().await? {
            counts.pages += render.pages.as_array().map_or(1, |p| p.len().max(1)) as i64;
        }
    }
    Ok(counts)
}

/// The public project at these slugs: `None` for a private or unknown one, alike.
///
/// # Errors
/// On a database error.
pub async fn public_project(org: &str, project: &str) -> laravel::Result<Option<(Organization, Project)>> {
    Ok(super::gallery::project_at(org, project).await?.filter(|(_, p)| p.public))
}

/// A badge's URL: `.svg` or `.json`.
#[must_use]
pub fn url(app_url: &str, org: &str, project: &str, kind: Kind, extension: &str) -> String {
    let base = format!("{}/badge/{org}/{project}", app_url.trim_end_matches('/'));
    match kind {
        Kind::Coverage => format!("{base}.{extension}"),
        Kind::Status => format!("{base}/status.{extension}"),
    }
}

/// The Markdown for a project's two badges, each linking to its builds: what Settings and MCP's `get_project` give to
/// paste into a README. One per line, which a README still shows side by side (one paragraph), and which reads
/// better than one long wrapped line in a narrow code block.
#[must_use]
pub fn markdown(app_url: &str, org: &str, project: &str) -> String {
    let page = format!("{}/{org}/{project}", app_url.trim_end_matches('/'));
    let coverage = url(app_url, org, project, Kind::Coverage, "svg");
    let status = url(app_url, org, project, Kind::Status, "svg");
    format!("[![Visual tests]({coverage})]({page})\n[![Visual tests status]({status})]({page})")
}

/// Every URL a project's badges answer at (each style's, and the endpoint JSON's): what a purge names, since
/// Cloudflare's cache key keeps the query string.
#[must_use]
pub fn urls(app_url: &str, org: &str, project: &str) -> Vec<String> {
    let mut out = Vec::new();
    for kind in [Kind::Coverage, Kind::Status] {
        let svg = url(app_url, org, project, kind, "svg");
        out.extend(STYLES.iter().map(|s| format!("{svg}?style={s}")));
        out.push(svg);
        out.push(url(app_url, org, project, kind, "json"));
    }
    out
}

/// Purge a project's badges under these organization and project slugs, in the background: after it's made private or
/// public, or renamed (for the old slugs). Does nothing when purges aren't configured.
///
/// # Errors
/// When the job can't be queued.
pub async fn purge(org: &str, project: &str) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let urls = urls(&crate::http::api::builds::app_url(), org, project);
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_as_the_story_shows() {
        let c = |images, documents, pages, texts| Counts { images, documents, pages, texts }.badge();
        assert_eq!(c(1284, 0, 0, 0), Badge::new(LABEL, "1,284 snapshots", BLUE));
        assert_eq!(c(0, 40, 312, 0), Badge::new(LABEL, "312 PDF pages", BLUE));
        assert_eq!(c(0, 0, 0, 13_005), Badge::new("snapshots", "13,005", BLUE));
        assert_eq!(c(1, 0, 0, 0).message, "1 snapshot");
        assert_eq!(c(10, 2, 9, 3).message, "15 snapshots", "a mix counts snapshots");
        assert_eq!(c(0, 0, 0, 0).message, "0 snapshots");
    }

    #[test]
    fn the_markdown_links_each_badge_to_the_builds() {
        assert_eq!(
            markdown("https://app.visualci.com/", "acme", "site"),
            "[![Visual tests](https://app.visualci.com/badge/acme/site.svg)](https://app.visualci.com/acme/site)\n\
             [![Visual tests status](https://app.visualci.com/badge/acme/site/status.svg)](https://app.visualci.com/acme/site)"
        );
    }

    #[test]
    fn every_url_a_purge_needs() {
        let urls = urls("https://app.visualci.com/", "acme", "site");
        assert_eq!(urls.len(), 10);
        assert!(urls.contains(&"https://app.visualci.com/badge/acme/site.svg".to_string()));
        assert!(urls.contains(&"https://app.visualci.com/badge/acme/site.svg?style=for-the-badge".to_string()));
        assert!(urls.contains(&"https://app.visualci.com/badge/acme/site/status.json".to_string()));
    }

    /// The docs' examples (`/docs/badges/`, in VisualCI's own screenshots of that page) are these badges: CI fails
    /// when they differ.
    #[test]
    fn the_docs_examples_are_these_badges() {
        let c = |images, documents, pages, texts| Counts { images, documents, pages, texts }.badge();
        let examples = [
            ("coverage", c(1284, 0, 0, 0), "flat"),
            ("coverage-pdf", c(0, 40, 312, 0), "flat"),
            ("coverage-text", c(0, 0, 0, 13_005), "flat"),
            ("passing", Badge::new(LABEL, "passing", GREEN), "flat"),
            ("failing", Badge::new(LABEL, "failing", RED), "flat"),
            ("unknown", Badge::unknown(), "flat"),
            ("coverage-flat-square", c(1284, 0, 0, 0), "flat-square"),
            ("passing-flat-square", Badge::new(LABEL, "passing", GREEN), "flat-square"),
            ("coverage-for-the-badge", c(1284, 0, 0, 0), "for-the-badge"),
            ("passing-for-the-badge", Badge::new(LABEL, "passing", GREEN), "for-the-badge"),
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/public/docs/badges");
        let update = std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1");
        for (name, badge, style) in examples {
            let (path, svg) = (dir.join(format!("{name}.svg")), badge.svg(style));
            if update {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &svg).unwrap();
                continue;
            }
            let committed = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(committed == svg, "{} differs: run app/'s tests with VISUALCI_GOLDEN_UPDATE=1", path.display());
        }
    }

    #[test]
    fn the_svg_is_accessible_and_marked() {
        let svg = Badge::new(LABEL, "passing", GREEN).svg("flat");
        assert!(svg.contains("<title>visual tests: passing</title>"), "{svg}");
        assert!(svg.contains("aria-label=\"visual tests: passing\""), "{svg}");
        assert!(svg.contains("data:image/svg+xml;base64,"), "the mark: {svg}");
    }
}
