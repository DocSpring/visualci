//! Public galleries: the screenshots a project publishes (visualci.yml's `gallery`), each at a stable public URL that
//! always serves its approved version on the default branch. See "Public galleries" in docs/design.md.
//!
//! What's published is decided from the newest completed CI build of each suite on the default branch: its
//! visualci.yml names the groups, and each screenshot's approved state there (what the next default-branch build
//! would compare with) is the image served. A pending or rejected change keeps the old image, so a review is the
//! publish step.

use std::collections::{BTreeMap, HashMap};

use loco_rs::prelude::*;
use visualci_core::config::{Config, Gallery};

use super::{
    _entities::{blobs, builds, projects, snapshots},
    baselines,
};

/// One published screenshot.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Item {
    pub group: String,
    pub name: String,
    pub platform: String,
    /// Its path under the project's gallery: `screens/home-dark.png`, with `@<platform>` before the extension when
    /// the name is published on more than one platform.
    pub path: String,
    #[serde(skip)]
    pub sha256: String,
    #[serde(skip)]
    pub content_type: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// When this version was approved (its snapshot was made): changes only when the image does.
    pub since: String,
}

/// A project's published gallery: its groups in order (name, title) and their items.
#[derive(Debug, Clone, Default)]
pub struct Published {
    pub groups: Vec<(String, Option<String>)>,
    pub items: Vec<Item>,
}

fn extension(content_type: &str) -> &'static str {
    match content_type {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/avif" => "avif",
        _ => "png",
    }
}

/// The newest completed CI build of each suite on the default branch.
async fn newest_builds(db: &impl ConnectionTrait, project: &projects::Model) -> ModelResult<Vec<builds::Model>> {
    use builds::Column as B;
    let all = builds::Entity::find()
        .filter(B::ProjectId.eq(project.id))
        .filter(B::Branch.eq(&project.default_branch))
        .filter(B::Mode.eq("ci"))
        .filter(B::State.eq("completed"))
        .order_by_desc(B::Id)
        .all(db)
        .await?;
    let mut seen = std::collections::HashSet::new();
    Ok(all.into_iter().filter(|b| seen.insert(b.name.clone())).collect())
}

/// The gallery a build's visualci.yml asks for, if any.
fn gallery_of(build: &builds::Model) -> Option<Gallery> {
    build.config.as_ref().and_then(|c| Config::from_json(c).ok()).and_then(|c| c.gallery)
}

/// Everything a project publishes. Empty when its gallery is off or no default-branch build has one.
///
/// # Errors
/// On a database error.
pub async fn published(db: &DatabaseConnection, project: &projects::Model) -> ModelResult<Published> {
    let mut out = Published::default();
    if !project.gallery_enabled {
        return Ok(out);
    }
    let mut found: Vec<(String, snapshots::Model)> = Vec::new();
    for newest in newest_builds(db, project).await? {
        let Some(gallery) = gallery_of(&newest) else { continue };
        for g in &gallery.groups {
            if !out.groups.iter().any(|(n, _)| n == &g.name) {
                out.groups.push((g.name.clone(), g.title.clone()));
            }
        }
        // What the next build on the default branch would compare with: resolve as a build just after the newest.
        let mut next = newest.clone();
        next.id = i64::MAX;
        next.parent_commits = std::iter::once(newest.commit_sha.clone()).chain(newest.parent_commits.clone()).collect();
        next.environment = "ci".to_string();
        let (resolved, _) = baselines::resolve(db, &next, project).await?;
        for ((name, _), r) in resolved {
            if r.snapshot.kind != "image" || r.snapshot.environment != "ci" {
                continue;
            }
            if let Some(group) = gallery.group_of(&name) {
                found.push((group.name.clone(), r.snapshot));
            }
        }
    }
    let shas: Vec<String> = found.iter().filter_map(|(_, s)| s.source_blob.clone()).collect();
    let blobs: HashMap<String, blobs::Model> = blobs::Entity::find()
        .filter(blobs::Column::Sha256.is_in(shas))
        .all(db)
        .await?
        .into_iter()
        .map(|b| (b.sha256.clone(), b))
        .collect();
    let mut platforms: BTreeMap<String, usize> = BTreeMap::new();
    for (_, s) in &found {
        *platforms.entry(s.name.clone()).or_default() += 1;
    }
    for (group, s) in found {
        let Some(blob) = s.source_blob.as_ref().and_then(|sha| blobs.get(sha)) else { continue };
        let ext = extension(&blob.content_type);
        // A name that already ends in its extension (`home.png`) keeps it once.
        let stem = s.name.strip_suffix(&format!(".{ext}")).unwrap_or(&s.name);
        let path = if platforms.get(&s.name).copied().unwrap_or(0) > 1 && !s.platform.is_empty() {
            format!("{stem}@{}.{ext}", s.platform)
        } else {
            format!("{stem}.{ext}")
        };
        out.items.push(Item {
            group,
            name: s.name.clone(),
            platform: s.platform.clone(),
            path,
            sha256: blob.sha256.clone(),
            content_type: blob.content_type.clone(),
            width: blob.width,
            height: blob.height,
            since: s.created_at.to_rfc3339(),
        });
    }
    out.items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The public URL of a project's manifest, and of one item.
#[must_use]
pub fn manifest_url(app_url: &str, org: &str, project: &str) -> String {
    format!("{app_url}/g/{org}/{project}.json")
}

#[must_use]
pub fn item_url(app_url: &str, org: &str, project: &str, path: &str) -> String {
    let mut url =
        url::Url::parse(app_url).unwrap_or_else(|_| url::Url::parse("https://app.visualci.com").expect("static"));
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(["g", org, project]).extend(path.split('/'));
    }
    url.to_string()
}

impl Published {
    /// The manifest: groups in order with their items, and nothing that changes unless the images do.
    #[must_use]
    pub fn manifest(&self, app_url: &str, org: &str, project: &str) -> serde_json::Value {
        let groups: Vec<serde_json::Value> = self
            .groups
            .iter()
            .map(|(name, title)| {
                let items: Vec<serde_json::Value> = self
                    .items
                    .iter()
                    .filter(|i| &i.group == name)
                    .map(|i| {
                        serde_json::json!({
                            "name": i.name, "platform": i.platform, "url": item_url(app_url, org, project, &i.path),
                            "width": i.width, "height": i.height, "sha256": i.sha256, "since": i.since,
                        })
                    })
                    .collect();
                serde_json::json!({ "name": name, "title": title, "items": items })
            })
            .collect();
        serde_json::json!({ "project": format!("{org}/{project}"), "groups": groups })
    }

    /// The item at a path, if it's published.
    #[must_use]
    pub fn find(&self, path: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.path == path)
    }
}

/// What a project makes public, for its settings: the manifest's URL and each published screenshot's.
///
/// # Errors
/// On a database error.
pub async fn public_list(
    db: &DatabaseConnection,
    app_url: &str,
    org: &str,
    project: &projects::Model,
) -> ModelResult<serde_json::Value> {
    let published = published(db, project).await?;
    let items: Vec<serde_json::Value> = published
        .groups
        .iter()
        .flat_map(|(group, _)| published.items.iter().filter(move |i| &i.group == group))
        .map(|i| serde_json::json!({ "group": i.group, "name": i.name, "platform": i.platform, "url": item_url(app_url, org, &project.slug, &i.path) }))
        .collect();
    Ok(serde_json::json!({
        "enabled": project.gallery_enabled,
        "manifest_url": (!items.is_empty()).then(|| manifest_url(app_url, org, &project.slug)),
        "items": items,
    }))
}
