//! VisualCI's comment on a pull request: one per project and pull request, edited in place as its builds change.
//! It gives each suite's newest build for the pull request: counts, the review state, before/after images of the
//! changed screenshots and pages (week-long signed URLs, since the forge shows them long after VisualCI could refresh
//! them), what was removed, and a link to the build. Posted through the forge interface (`Forge::upsert_pr_comment`).

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::{
    blobstore::BlobStore,
    controllers::api::BuildResponse,
    forge::Forge,
    models::{
        _entities::{blobs, organizations, pr_comments, snapshot_pages},
        builds, projects, snapshots,
    },
    settings::Settings,
};

pub struct PrCommentWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct PrCommentWorkerArgs {
    pub build_id: i64,
}

/// The comment's first line, so a person (or an agent) sees whose it is.
pub const MARKER: &str = "<!-- visualci:pr-comment -->";
/// At most this many changed snapshots get images; the rest are counted.
pub const MAX_IMAGES: usize = 8;
/// At most this many removed snapshots are named.
pub const MAX_REMOVED: usize = 20;

/// One changed snapshot, with its before and after images when it has them.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub name: String,
    pub state: String,
    /// `document`, `image` or `text`: a text snapshot has no images to show.
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// One suite's newest build for the pull request.
#[derive(Debug, Clone, Default)]
pub struct Suite {
    pub project: String,
    pub name: String,
    pub number: i32,
    pub url: String,
    pub state: String,
    pub review_state: String,
    pub stats: builds::Stats,
    pub error: Option<String>,
    pub changes: Vec<Change>,
    pub more_changes: usize,
    pub removed: Vec<String>,
    pub more_removed: usize,
    /// "This PR vs base", across all the PR's builds of the suite (`models::changeset`).
    pub pr_vs_base: Option<String>,
    /// The latest review: who made it ("Claude Code for Ada") and their note.
    pub review: Option<crate::models::reviews::Shown>,
}

fn status_line(s: &Suite) -> String {
    match (s.state.as_str(), s.review_state.as_str()) {
        ("failed", _) => format!("failed: {}", s.error.as_deref().unwrap_or("see the build")),
        ("receiving" | "processing", _) => "comparing…".to_string(),
        (_, "pending") => "waiting for review".to_string(),
        (_, "approved" | "rejected") if s.review.is_some() && s.stats.changes() > 0 => {
            s.review.as_ref().map(crate::models::reviews::Shown::line).unwrap_or_default()
        }
        (_, "approved" | "auto_approved") if s.stats.changes() > 0 => "approved".to_string(),
        (_, "rejected") => "rejected".to_string(),
        (_, "superseded") => "superseded by a newer build".to_string(),
        (_, "closed") => "closed without review".to_string(),
        _ if s.stats.changes() == 0 => "no changes".to_string(),
        _ => s.review_state.replace('_', " "),
    }
}

fn counts(stats: &builds::Stats) -> String {
    let parts: Vec<String> = [
        (stats.changed, "changed"),
        (stats.added, "added"),
        (stats.removed, "removed"),
        (stats.failed, "failed"),
        (stats.unchanged, "unchanged"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect();
    if parts.is_empty() { "nothing sent".to_string() } else { parts.join(", ") }
}

fn builds_word(n: usize) -> String {
    if n == 1 { "1 build".to_string() } else { format!("{n} builds") }
}

/// The comment's Markdown. `request` is the forge's short name for a pull request: `PR` (GitHub), `MR` (GitLab).
#[must_use]
pub fn render(suites: &[Suite], request: &str) -> String {
    let mut out = vec![MARKER.to_string(), "### VisualCI".to_string(), String::new()];
    for s in suites {
        let suite = if s.name == "default" { String::new() } else { format!(" · {}", s.name) };
        out.push(format!(
            "**{}**{suite} · [build #{}]({}) · {} · {}",
            s.project,
            s.number,
            s.url,
            counts(&s.stats),
            status_line(s)
        ));
        if let Some(note) = s.review.as_ref().and_then(|r| r.note.as_deref()) {
            out.push(String::new());
            out.push(format!("> {}", note.replace('\n', " ")));
        }
        if let Some(line) = &s.pr_vs_base {
            out.push(String::new());
            out.push(format!("This {request} vs base: {line}"));
        }
        out.push(String::new());
        if !s.changes.is_empty() {
            out.push("| Snapshot | Before | After |".to_string());
            out.push("| --- | --- | --- |".to_string());
            let img = |u: &Option<String>| {
                u.as_ref().map_or_else(|| "–".to_string(), |u| format!("<img src=\"{u}\" width=\"280\">"))
            };
            for c in &s.changes {
                let (before, after) = if c.kind == "text" {
                    ("text".to_string(), "text, see the build".to_string())
                } else {
                    (img(&c.before), img(&c.after))
                };
                out.push(format!("| `{}` ({}) | {before} | {after} |", c.name.replace('|', "\\|"), c.state));
            }
            if s.more_changes > 0 {
                out.push(format!("| and {} more in [the build]({}) | | |", s.more_changes, s.url));
            }
            out.push(String::new());
        }
        if !s.removed.is_empty() {
            let mut names: Vec<String> = s.removed.iter().map(|n| format!("`{n}`")).collect();
            if s.more_removed > 0 {
                names.push(format!("and {} more", s.more_removed));
            }
            out.push(format!("Removed: {}", names.join(", ")));
            out.push(String::new());
        }
    }
    out.push("<sub>Updated as builds change. Agents can review with VisualCI's MCP tools.</sub>".to_string());
    out.join("\n")
}

/// A week-long URL for an image, unless retention has deleted it.
async fn embed(db: &DatabaseConnection, store: &BlobStore, sha: Option<&String>) -> Result<Option<String>> {
    let Some(sha) = sha else { return Ok(None) };
    Ok(blobs::Entity::find_by_id(sha.clone()).one(db).await?.map(|_| store.embed_url(sha)))
}

/// Each suite's newest build for this pull request, ready to render.
/// Whether to post or update the pull request's comment: always when there's something to look at, or a comment to
/// update; when every suite is unchanged, only with the project's `comment_when_unchanged` on.
#[must_use]
pub fn posts(has_comment: bool, comment_when_unchanged: bool, suites: &[Suite]) -> bool {
    has_comment || comment_when_unchanged || !all_unchanged(suites)
}

/// Whether every suite's newest build has finished with nothing to look at: no changed, added, removed or failed
/// snapshots, and no error.
#[must_use]
pub fn all_unchanged(suites: &[Suite]) -> bool {
    suites.iter().all(|s| {
        s.state == "completed"
            && s.error.is_none()
            && s.stats.changed == 0
            && s.stats.added == 0
            && s.stats.removed == 0
            && s.stats.failed == 0
    })
}

async fn suites(ctx: &AppContext, project: &projects::Model, org: &str, pr_number: i32) -> Result<Vec<Suite>> {
    use crate::models::_entities::builds::Column as B;
    let db = &ctx.db;
    let settings = Settings::from_context(ctx)?;
    let store = BlobStore::from_context(ctx)?;
    let all = crate::models::_entities::builds::Entity::find()
        .filter(B::ProjectId.eq(project.id))
        .filter(B::PrNumber.eq(pr_number))
        .filter(B::Mode.eq("ci"))
        .order_by_desc(B::Id)
        .all(db)
        .await?;
    let changes =
        crate::models::changeset::changeset(db, project, &crate::models::changeset::Target::Pr(pr_number)).await?;
    let pr_vs_base = |name: &str| {
        let c = changes.iter().find(|c| c.name == name)?;
        let parts: Vec<String> = ["changed", "added", "removed"]
            .into_iter()
            .map(|k| (c.count(k), k))
            .filter(|(n, _)| *n > 0)
            .map(|(n, k)| format!("{n} {k}"))
            .collect();
        let since = c.base_build.map_or_else(String::new, |n| format!(" since #{n}"));
        let pending = c.entries.iter().filter(|e| e.review == "pending").count();
        Some(if parts.is_empty() {
            format!("nothing{since}, across {}", builds_word(c.builds))
        } else {
            let waiting = if pending > 0 { format!(" · {pending} not approved yet") } else { String::new() };
            format!("{}{since}, across {}{waiting}", parts.join(", "), builds_word(c.builds))
        })
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for build in all.into_iter().filter(|b| seen.insert(b.name.clone())) {
        let list = snapshots::Model::for_build(db, build.id).await?;
        let mut changed: Vec<&snapshots::Model> =
            list.iter().filter(|s| matches!(s.state.as_str(), "changed" | "added" | "failed")).collect();
        // Screenshots and PDFs first: they're what the images in the comment are for.
        changed.sort_by_key(|s| (s.kind == "text", s.state != "changed", s.name.clone()));
        let mut changes = Vec::new();
        for s in changed.iter().take(MAX_IMAGES) {
            let pages = snapshot_pages::Entity::find()
                .filter(snapshot_pages::Column::SnapshotId.eq(s.id))
                .order_by_asc(snapshot_pages::Column::Position)
                .all(db)
                .await?;
            let page = pages.iter().find(|p| p.state == "changed").or(pages.first());
            changes.push(Change {
                name: s.name.clone(),
                state: s.state.clone(),
                kind: s.kind.clone(),
                before: embed(db, &store, page.and_then(|p| p.base_image.as_ref())).await?,
                after: embed(db, &store, page.and_then(|p| p.head_image.as_ref())).await?,
            });
        }
        let removed: Vec<String> = list.iter().filter(|s| s.state == "removed").map(|s| s.name.clone()).collect();
        out.push(Suite {
            project: format!("{org}/{}", project.slug),
            name: build.name.clone(),
            number: build.number,
            url: BuildResponse::new(&build, project, org, &settings).url,
            state: build.state.clone(),
            review_state: build.review_state.clone(),
            stats: build.stats(),
            error: build.error.clone(),
            more_changes: changed.len().saturating_sub(MAX_IMAGES),
            changes,
            more_removed: removed.len().saturating_sub(MAX_REMOVED),
            removed: removed.into_iter().take(MAX_REMOVED).collect(),
            pr_vs_base: pr_vs_base(&build.name),
            review: crate::models::reviews::shown(db, build.id, 1).await?.into_iter().next(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[async_trait]
impl BackgroundWorker<PrCommentWorkerArgs> for PrCommentWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: PrCommentWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let build = builds::Model::find_by_id(db, args.build_id).await?;
        let Some(pr_number) = build.pr_number.filter(|_| build.mode == "ci") else { return Ok(()) };
        let project = projects::Model::find_by_id(db, build.project_id).await?;
        let settings = Settings::from_context(&self.ctx)?;
        let Some((forge, repository, installation)) = Forge::for_project(db, &settings, &project).await? else {
            return Ok(());
        };
        let org = organizations::Entity::find_by_id(project.organization_id).one(db).await?.ok_or(Error::NotFound)?;
        let request = if repository.forge == crate::forge::ForgeKind::Gitlab { "MR" } else { "PR" };
        let suites = suites(&self.ctx, &project, &org.slug, pr_number).await?;
        let existing = pr_comments::Entity::find()
            .filter(pr_comments::Column::ProjectId.eq(project.id))
            .filter(pr_comments::Column::PrNumber.eq(pr_number))
            .one(db)
            .await?;
        // Nothing changed: the VisualCI check says so, and a comment would only fill people's inboxes. One already
        // there (an earlier build had changes) is still updated, to show the pull request is clean now; GitHub
        // doesn't email about edits.
        if !posts(existing.is_some(), project.comment_when_unchanged, &suites) {
            return Ok(());
        }
        let body = render(&suites, request);
        let hash = hex::encode(sha2::Sha256::digest(body.as_bytes()));
        if existing.as_ref().and_then(|e| e.body_sha256.as_deref()) == Some(hash.as_str()) {
            return Ok(());
        }
        let posted = forge
            .upsert_pr_comment(
                &repository,
                &installation,
                pr_number,
                existing.as_ref().map(|e| e.forge_comment_id.as_str()),
                &body,
            )
            .await;
        // The App without permission to comment (403) isn't worth retrying: it waits for the installation's owner.
        let id = match posted {
            Ok(id) => id,
            Err(e) if e.to_string().contains("HTTP 403") => {
                tracing::warn!(build_id = build.id, error = %e, "no permission to comment on the pull request");
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        match existing {
            Some(e) => {
                let mut a = e.into_active_model();
                a.forge_comment_id = Set(id);
                a.body_sha256 = Set(Some(hash));
                a.update(db).await?;
            }
            None => {
                pr_comments::ActiveModel {
                    project_id: Set(project.id),
                    pr_number: Set(pr_number),
                    forge_comment_id: Set(id),
                    body_sha256: Set(Some(hash)),
                    ..Default::default()
                }
                .insert(db)
                .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite(state: &str, stats: builds::Stats) -> Suite {
        Suite { name: "default".into(), state: state.into(), stats, ..Default::default() }
    }

    #[test]
    fn nothing_changed_gets_no_new_comment_unless_the_project_asks() {
        let clean = [suite("completed", builds::Stats { unchanged: 40, total: 40, ..Default::default() })];
        assert!(!posts(false, false, &clean), "no comment for an unchanged pull request");
        assert!(posts(false, true, &clean), "with comment_when_unchanged on");
        assert!(posts(true, false, &clean), "a comment already there is still updated");
        for stats in [
            builds::Stats { changed: 1, ..Default::default() },
            builds::Stats { added: 1, ..Default::default() },
            builds::Stats { removed: 1, ..Default::default() },
            builds::Stats { failed: 1, ..Default::default() },
        ] {
            assert!(posts(false, false, &[suite("completed", stats)]), "changes are always posted");
        }
        // One suite clean, another with a change; a build still processing or one that failed isn't "unchanged"
        let mixed = [clean[0].clone(), suite("completed", builds::Stats { changed: 2, ..Default::default() })];
        assert!(posts(false, false, &mixed));
        assert!(posts(false, false, &[suite("processing", builds::Stats::default())]));
        let errored = Suite { error: Some("out of credits".into()), ..suite("failed", builds::Stats::default()) };
        assert!(posts(false, false, &[errored]));
    }

    #[test]
    fn renders_counts_images_and_removals() {
        let suite = Suite {
            project: "acme/web".into(),
            name: "default".into(),
            number: 12,
            url: "https://app.visualci.com/acme/web/builds/12".into(),
            state: "completed".into(),
            review_state: "pending".into(),
            stats: builds::Stats { changed: 2, removed: 1, unchanged: 40, total: 43, ..Default::default() },
            changes: vec![
                Change {
                    name: "home|1440".into(),
                    state: "changed".into(),
                    kind: "image".into(),
                    before: Some("https://b".into()),
                    after: Some("https://a".into()),
                },
                Change {
                    name: "cart".into(),
                    state: "added".into(),
                    kind: "image".into(),
                    before: None,
                    after: Some("https://c".into()),
                },
                Change {
                    name: "api.json".into(),
                    state: "changed".into(),
                    kind: "text".into(),
                    before: None,
                    after: None,
                },
            ],
            more_changes: 3,
            removed: vec!["old".into()],
            pr_vs_base: Some("3 changed, 1 removed since #10, across 2 builds · 1 not approved yet".into()),
            ..Default::default()
        };
        let body = render(&[suite], "PR");
        assert!(body.starts_with(MARKER), "{body}");
        assert!(body.contains("**acme/web** · [build #12](https://app.visualci.com/acme/web/builds/12) · 2 changed, 1 removed, 40 unchanged · waiting for review"), "{body}");
        assert!(body.contains("| `home\\|1440` (changed) | <img src=\"https://b\" width=\"280\"> | <img src=\"https://a\" width=\"280\"> |"), "{body}");
        assert!(body.contains("| `cart` (added) | – | <img src=\"https://c\" width=\"280\"> |"), "{body}");
        assert!(body.contains("and 3 more"), "{body}");
        assert!(body.contains("Removed: `old`"), "{body}");
        assert!(
            body.contains("\n\nThis PR vs base: 3 changed, 1 removed since #10, across 2 builds · 1 not approved yet")
        );
        assert!(body.contains("| `api.json` (changed) | text | text, see the build |"), "{body}");
    }

    /// An agent's approval says it was the agent, for its person, never the person alone (Nathan, 2 Dec 2026).
    #[test]
    fn says_who_approved_and_why() {
        let suite = Suite {
            project: "acme/web".into(),
            name: "default".into(),
            number: 12,
            url: "https://app.visualci.com/acme/web/builds/12".into(),
            state: "completed".into(),
            review_state: "approved".into(),
            stats: builds::Stats { changed: 2, total: 2, ..Default::default() },
            review: Some(crate::models::reviews::Shown {
                action: "approve".into(),
                by: "Claude Code for Ada Lovelace".into(),
                note: Some("The new header, as asked.".into()),
                snapshots: 2,
                created_at: String::new(),
            }),
            ..Default::default()
        };
        let body = render(&[suite], "PR");
        assert!(body.contains("2 changed · approved by Claude Code for Ada Lovelace"), "{body}");
        assert!(body.contains("\n\n> The new header, as asked."), "{body}");
    }
}
