//! Public galleries: the screenshots a project publishes (visualci.yml's `gallery`), each at a stable public URL that
//! always serves its approved version on the default branch. See "Public galleries" in docs/design.md.
//!
//! What's published is decided from the newest completed CI build of each suite on the default branch: its
//! visualci.yml names the groups, and each screenshot's approved state there (what the next default-branch build
//! would compare with) is the image served. A pending or rejected change keeps the old image, so a review is the
//! publish step.
//!
//! Each image the origin serves costs its organization a credit, added to one row per project and day
//! ([`super::credits::spend_gallery`]), and kept even when it's out of credits: a customer's page must keep working.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db::{self, Json};
use visualci_core::config::Gallery;

use crate::models::{Blob, Build, Organization, Project};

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
    /// The size of the file served, in bytes.
    pub bytes: i64,
    /// When this version was approved (its snapshot was made): changes only when the image does.
    pub since: String,
    /// Whether its thumbnail's path is its own: no other published item has that path, or the same thumbnail path.
    #[serde(skip)]
    pub thumb_path_free: bool,
    /// The build (its number) and snapshot where this image first appeared, when known (a version's frozen
    /// items don't record it). Shown in the manifest only for a public project, see [`Published::manifest`].
    #[serde(skip)]
    pub snapshot: Option<(i32, laravel::str::Uuid)>,
    /// What shows until it loads, when its blob has them (sc-10575): its average colour (`#rrggbb`) and its ThumbHash
    /// (base64). In the manifest only.
    #[serde(skip)]
    pub color: Option<String>,
    #[serde(skip)]
    pub thumbhash: Option<String>,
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

/// A time as today's server wrote it (RFC 3339 in UTC, `+00:00`, with milli- or microseconds when there are any).
pub(crate) fn rfc3339(t: laravel::time::Timestamp) -> String {
    let micros = t.subsec_microsecond();
    let fraction = if micros == 0 {
        String::new()
    } else if micros % 1000 == 0 {
        format!(".{:03}", micros / 1000)
    } else {
        format!(".{micros:06}")
    };
    let utc = t.in_tz("UTC").map(|z| z.strftime("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default();
    format!("{utc}{fraction}+00:00")
}

/// The newest completed CI build of each suite on the default branch: of those at one of the `at` commits, when given
/// (a version's commit and its ancestors, newest first).
async fn newest_builds(project: &Project, at: Option<&[String]>) -> laravel::Result<Vec<Build>> {
    let (project_id, branch) = (project.id, project.default_branch.clone());
    let all: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND branch = {branch} AND mode = 'ci' \
           AND state = 'completed' ORDER BY id DESC"
    )
    .select_as()
    .await?;
    let mut seen = HashSet::new();
    let Some(at) = at else { return Ok(all.into_iter().filter(|b| seen.insert(b.name.clone())).collect()) };
    // The nearest commit's build of each suite, its newest build there.
    let mut out = Vec::new();
    for commit in at {
        for b in all.iter().filter(|b| &b.commit_sha == commit) {
            if seen.insert(b.name.clone()) {
                out.push(b.clone());
            }
        }
    }
    Ok(out)
}

/// The gallery a build's visualci.yml asks for, if any. A file that no longer validates has none: the public page can't
/// show why, so it's logged as an error, and the build's warnings say so to its members
/// ([`super::build_settings::warnings_of`]).
fn gallery_of(build: &Build) -> Option<Gallery> {
    super::build_settings::stored_config(build)
        .inspect_err(|e| tracing::error!(build = build.id, error = %e, "no gallery: the stored visualci.yml no longer validates"))
        .ok()
        .flatten()
        .and_then(|c| c.gallery)
}

/// How long a computed gallery is reused when nothing it depends on changed.
const CACHE_FOR: std::time::Duration = std::time::Duration::from_secs(600);

/// The galleries computed lately, by project pid: what they were computed from, when, and the result.
type Cache = std::collections::HashMap<laravel::str::Uuid, (Vec<i64>, String, std::time::Instant, Published)>;

/// What a project's gallery depends on that changes when it may: its newest completed CI build and newest baseline (an
/// approval adds one). A cheap indexed read, so every web process sees a change at once.
async fn inputs(project: &Project) -> laravel::Result<Vec<i64>> {
    let id = project.id;
    let row = db::query!(
        "SELECT (SELECT COALESCE(MAX(id), 0) FROM builds WHERE project_id = {id} AND mode = 'ci' AND state = 'completed') \
                  AS build, \
                (SELECT COALESCE(MAX(id), 0) FROM baselines WHERE project_id = {id}) AS baseline"
    )
    .select()
    .await?;
    let row = row.first().ok_or_else(|| laravel::Error::msg("no gallery inputs"))?;
    Ok(vec![row.try_get::<i64>("build")?, row.try_get::<i64>("baseline")?])
}

/// Everything a project publishes. Empty when its gallery is off or no default-branch build has one. Cached per web
/// process while its inputs (the newest completed CI build, the newest baseline, the default branch) stay the same,
/// for at most [`CACHE_FOR`]: computing it resolves baselines, and the gallery is public.
///
/// # Errors
/// On a database error.
pub async fn published(project: &Project) -> laravel::Result<Published> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cache>> = std::sync::OnceLock::new();
    if !project.gallery_enabled {
        return Ok(Published::default());
    }
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(Cache::new()));
    let inputs = inputs(project).await?;
    let hit = cache.lock().ok().and_then(|c| {
        c.get(&project.pid)
            .filter(|(i, branch, at, _)| *i == inputs && *branch == project.default_branch && at.elapsed() < CACHE_FOR)
            .map(|(_, _, _, p)| p.clone())
    });
    if let Some(p) = hit {
        return Ok(p);
    }
    let computed = compute(project, None).await?;
    if let Ok(mut c) = cache.lock() {
        if c.len() > 10_000 {
            c.retain(|_, (_, _, at, _)| at.elapsed() < CACHE_FOR);
        }
        c.insert(project.pid, (inputs, project.default_branch.clone(), std::time::Instant::now(), computed.clone()));
    }
    Ok(computed)
}

/// What a project's gallery published at a commit (its ancestry, newest first: the commit, then its parents), for a
/// version (`super::gallery_versions`): the same as [`published`], from the default-branch builds at or before it.
///
/// # Errors
/// On a database error.
pub async fn published_at(project: &Project, history: &[String]) -> laravel::Result<Published> {
    compute(project, Some(history)).await
}

async fn compute(project: &Project, at: Option<&[String]>) -> laravel::Result<Published> {
    let mut out = Published::default();
    let mut found = Vec::new();
    // A screenshot two suites both publish (CI's and `visualci publish`'s) comes from the newest build's suite.
    let mut taken: HashSet<(String, String)> = HashSet::new();
    for newest in newest_builds(project, at).await? {
        let Some(gallery) = gallery_of(&newest) else { continue };
        for g in &gallery.groups {
            if !out.groups.iter().any(|(n, _)| n == &g.name) {
                out.groups.push((g.name.clone(), g.title.clone()));
            }
        }
        // What the next build on the default branch would compare with: resolve as a build just after the newest
        // (for a version, one on its commit).
        let mut next = newest.clone();
        next.id = i64::MAX;
        next.parent_commits =
            Json(std::iter::once(newest.commit_sha.clone()).chain(newest.parent_commits.iter().cloned()).collect());
        if let Some((commit, parents)) = at.and_then(<[String]>::split_first) {
            next.commit_sha.clone_from(commit);
            next.parent_commits = Json(parents.to_vec());
        }
        // The gallery's environment (`ci` unless visualci.yml names another, such as a laptop's): only its own
        // screenshots, never another environment's a lookup falls back to.
        let environment = gallery.environment().to_string();
        next.environment.clone_from(&environment);
        let (resolved, _) = if at.is_some() {
            super::baselines::resolve_at_commit(&next, project).await?
        } else {
            super::baselines::resolve(&next, project).await?
        };
        for ((name, _), r) in resolved {
            if r.snapshot.kind != "image" || r.snapshot.environment != environment {
                continue;
            }
            if let Some(group) = gallery.group_of(&name)
                && taken.insert((r.snapshot.name.clone(), r.snapshot.platform.clone()))
            {
                found.push((group.name.clone(), r.snapshot));
            }
        }
    }
    let shas: Vec<String> = found.iter().filter_map(|(_, s)| s.source_blob.clone()).collect();
    let ids: Vec<i64> = found.iter().map(|(_, s)| s.id).collect();
    let mut origins: HashMap<i64, Origin> = HashMap::new();
    for chunk in ids.chunks(10_000) {
        origins.extend(origins_of(chunk, &project.default_branch).await?);
    }
    let mut blobs: HashMap<String, Blob> = HashMap::new();
    for chunk in shas.chunks(10_000) {
        for b in Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await? {
            blobs.insert(b.sha256.clone(), b);
        }
    }
    let mut platforms: BTreeMap<String, usize> = BTreeMap::new();
    for (_, s) in &found {
        *platforms.entry(s.name.clone()).or_default() += 1;
    }
    for (group, s) in found {
        let Some(blob) = s.source_blob.as_ref().and_then(|sha| blobs.get(sha)) else { continue };
        let origin = origins.get(&s.id);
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
            bytes: blob.size,
            since: rfc3339(origin.map_or(s.created_at, |o| o.created_at)),
            thumb_path_free: false,
            snapshot: origin.map(|o| (o.build, o.pid)),
            color: super::blobs::preview(blob.color.as_deref()),
            thumbhash: super::blobs::preview(blob.thumbhash.as_deref()),
        });
    }
    out.items.sort_by(|a, b| a.path.cmp(&b.path));
    // A thumbnail path that's another item's own path (a screenshot named `home.thumb`, stored as WebP), or that two
    // items share (`home.png` and `home.jpg`), would serve the wrong image: neither gets a thumbnail.
    let paths: HashSet<String> = out.items.iter().map(|i| i.path.clone()).collect();
    let mut thumb_paths: HashMap<String, usize> = HashMap::new();
    for i in &out.items {
        *thumb_paths.entry(i.thumb_path()).or_default() += 1;
    }
    for i in &mut out.items {
        let t = i.thumb_path();
        i.thumb_path_free = !paths.contains(&t) && thumb_paths.get(&t) == Some(&1);
    }
    Ok(out)
}

/// Where a published image came from: the snapshot that added it or changed it to these bytes, in its build, and when
/// it reached the default branch.
#[derive(Debug, Clone, Copy)]
struct Origin {
    build: i32,
    pid: laravel::str::Uuid,
    created_at: laravel::time::Timestamp,
}

/// How far back [`origins_of`] walks: one snapshot per build that kept an image. An image older than that dates from
/// the snapshot it stopped at (logged), and stays put until it changes.
const ORIGIN_DEPTH: i32 = 1000;

/// Each snapshot's [`Origin`], by its id: back from it through the `unchanged` snapshots it was compared with, as long
/// as they have the same bytes, to the first that added or changed them. A later build that keeps an image unchanged
/// makes a snapshot of its own; the image's link is where it first appeared, which for a merged pull request's change
/// is the pull request's snapshot (its change is shown there). Its `since` is when it first reached the default branch:
/// the earliest snapshot on the way that's from a default-branch build, else the snapshot itself.
async fn origins_of(ids: &[i64], default_branch: &str) -> laravel::Result<HashMap<i64, Origin>> {
    let cap = ORIGIN_DEPTH;
    let rows = db::query!(
        "WITH RECURSIVE chain AS ( \
           SELECT s.id AS start, s.base_snapshot_id AS base, s.state, s.source_blob AS blob, s.build_id, s.pid, \
                  s.created_at, 0 AS depth \
             FROM snapshots s WHERE s.id IN ({...ids}) \
           UNION ALL \
           SELECT c.start, s.base_snapshot_id, s.state, s.source_blob, s.build_id, s.pid, s.created_at, c.depth + 1 \
             FROM chain c JOIN snapshots s ON s.id = c.base \
            WHERE c.state = 'unchanged' AND s.source_blob = c.blob AND c.depth < {cap}) \
         SELECT c.start, \
                (array_agg(b.number ORDER BY c.depth DESC))[1] AS number, \
                (array_agg(c.pid ORDER BY c.depth DESC))[1] AS pid, \
                COALESCE((array_agg(c.created_at ORDER BY c.depth DESC) FILTER (WHERE b.branch = {default_branch}))[1], \
                         (array_agg(c.created_at ORDER BY c.depth))[1]) AS since, \
                max(c.depth) AS depth \
           FROM chain c JOIN builds b ON b.id = c.build_id GROUP BY c.start"
    )
    .select()
    .await?;
    let mut out = HashMap::with_capacity(rows.len());
    for r in rows {
        let start = r.try_get::<i64>("start")?;
        if r.try_get::<i32>("depth")? >= cap {
            tracing::warn!(
                snapshot_id = start,
                cap,
                "gallery image older than the origin walk: dated from where it stopped"
            );
        }
        out.insert(
            start,
            Origin { build: r.try_get("number")?, pid: r.try_get("pid")?, created_at: r.try_get("since")? },
        );
    }
    Ok(out)
}

/// The page of a snapshot in a build: where a gallery item's change is shown.
#[must_use]
pub fn snapshot_url(app_url: &str, org: &str, project: &str, build: i32, snapshot: laravel::str::Uuid) -> String {
    format!(
        "{}/{}/{}/builds/{build}/snapshots/{snapshot}",
        app_url.trim_end_matches('/'),
        segment(org),
        segment(project)
    )
}

/// The public URL of a project's manifest, `/g/<org>/<project>/gallery.json`, or with `project@key`, that version's,
/// `/g/<org>/<project>/gallery@<key>.json`.
///
/// Never a URL ending in the project's name and `.json` any more ([`legacy_manifest_url`], still served): ad blockers'
/// privacy lists block every URL containing `/umami.js`, `/plausible.js` or `/matomo.js`, anywhere in it, so the
/// manifest of a project named after an analytics tool was blocked in their readers' browsers.
#[must_use]
pub fn manifest_url(app_url: &str, org: &str, project: &str) -> String {
    match project.split_once('@') {
        Some((project, key)) => format!("{app_url}/g/{org}/{project}/gallery@{key}.json"),
        None => format!("{app_url}/g/{org}/{project}/gallery.json"),
    }
}

/// The manifest's URL as galleries made before 0.7.3 were given it, `/g/<org>/<project>.json` (`project@key.json` for a
/// version's): still served, for the pages that use it.
#[must_use]
pub fn legacy_manifest_url(app_url: &str, org: &str, project: &str) -> String {
    format!("{app_url}/g/{org}/{project}.json")
}

/// Both URLs a manifest is served at, to purge.
#[must_use]
pub fn manifest_urls(app_url: &str, org: &str, project: &str) -> Vec<String> {
    vec![manifest_url(app_url, org, project), legacy_manifest_url(app_url, org, project)]
}

/// A path segment as today's server wrote it (the `url` crate's path segment set): controls, non-ASCII bytes, space
/// and `"#<>`?{}/%` are percent-encoded.
fn segment(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if !(0x20..0x7F).contains(&b) || b" \"#<>`?{}/%".contains(&b) {
                format!("%{b:02X}")
            } else {
                (b as char).to_string()
            }
        })
        .collect()
}

/// The public URL of one published screenshot.
#[must_use]
pub fn item_url(app_url: &str, org: &str, project: &str, path: &str) -> String {
    let mut url = format!("{}/g/{}/{}", app_url.trim_end_matches('/'), segment(org), segment(project));
    for part in path.split('/') {
        url.push('/');
        url.push_str(&segment(part));
    }
    url
}

/// How wide a gallery thumbnail is. A screenshot this wide or narrower gets one at its own size, when that's small
/// enough to be worth it (`gallery_thumbs::make`).
pub const THUMB_WIDTH: u32 = 640;

/// Whether a published screenshot is the 2x copy of another (its name's last part ends in `-2x`, as the gallery
/// libraries read names): cards use the 1x shot's thumbnail, so it has none of its own.
fn is_2x(name: &str) -> bool {
    let last = name.rsplit('/').next().unwrap_or(name);
    let stem = [".png", ".jpg", ".jpeg", ".webp"].iter().find_map(|e| last.strip_suffix(e)).unwrap_or(last);
    stem.ends_with("-2x")
}

impl Item {
    /// Whether this screenshot gets a thumbnail: not a 2x copy, and with a thumbnail path of its own. Whether one can
    /// be made (and is worth it, for a narrow shot) is found out by making it.
    #[must_use]
    pub fn wants_thumb(&self) -> bool {
        self.thumb_path_free && !is_2x(&self.name)
    }

    /// Its thumbnail's path under the gallery: the screenshot's path with `.thumb.webp` for its extension
    /// (`screens/home-dark.thumb.webp`).
    #[must_use]
    pub fn thumb_path(&self) -> String {
        let stem = self.path.rsplit_once('.').map_or(self.path.as_str(), |(stem, _)| stem);
        format!("{stem}.thumb.webp")
    }
}

/// A screenshot's thumbnail, as made: its blob and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub sha256: String,
    pub width: i32,
    pub height: i32,
    pub bytes: i64,
}

/// The thumbnails a project has, by the screenshot's SHA-256: `None` for a screenshot none can be made of (too tall for
/// WebP, or not an image) under the current rule; a row without one from an older rule is left out, as not tried yet
/// ([`super::gallery_thumbs::RULE`]). Read fresh on each request (one indexed read), never cached with [`published`], so a
/// thumbnail made since shows at once.
///
/// # Errors
/// On a database error.
pub async fn thumbs(project_id: i64) -> laravel::Result<HashMap<String, Option<Thumb>>> {
    let rule = super::gallery_thumbs::RULE;
    let rows = db::query!(
        "SELECT source_sha256, thumb_sha256, width, height, bytes FROM gallery_thumbnails \
         WHERE project_id = {project_id} AND (thumb_sha256 IS NOT NULL OR rule >= {rule})"
    )
    .select()
    .await?;
    let mut out = HashMap::with_capacity(rows.len());
    for r in rows {
        let thumb = match r.try_get::<Option<String>>("thumb_sha256")? {
            Some(sha256) => Some(Thumb {
                sha256,
                width: r.try_get::<Option<i32>>("width")?.unwrap_or_default(),
                height: r.try_get::<Option<i32>>("height")?.unwrap_or_default(),
                bytes: r.try_get::<Option<i64>>("bytes")?.unwrap_or_default(),
            }),
            None => None,
        };
        out.insert(r.try_get::<String>("source_sha256")?, thumb);
    }
    Ok(out)
}

impl Published {
    /// The manifest: groups in order with their items, and nothing that changes unless the images do, but for each
    /// item's average colour and ThumbHash (`color`, `thumbhash`), which appear once when the previews job fills in an
    /// older image's (a version's manifest too: it's cached for a day, never immutably). Each item also has its
    /// file's size (`bytes`), and its thumbnail (`thumb`) when it has one. With `snapshot_links` (only for a
    /// project whose builds are public, the check the build pages make), each item also links to the snapshot that
    /// published it (`snapshot`); otherwise nothing about builds is in it at all, since even a build number tells
    /// outsiders about a private project's activity.
    #[must_use]
    pub fn manifest(
        &self,
        app_url: &str,
        org: &str,
        project: &str,
        thumbs: &HashMap<String, Option<Thumb>>,
        snapshot_links: bool,
    ) -> serde_json::Value {
        let groups: Vec<serde_json::Value> = self
            .groups
            .iter()
            .map(|(name, title)| {
                let items: Vec<serde_json::Value> = self
                    .items
                    .iter()
                    .filter(|i| &i.group == name)
                    .map(|i| {
                        let mut item = serde_json::json!({
                            "name": i.name, "platform": i.platform, "url": item_url(app_url, org, project, &i.path),
                            "width": i.width, "height": i.height, "bytes": i.bytes, "sha256": i.sha256,
                            "since": i.since,
                        });
                        for (key, value) in [("color", &i.color), ("thumbhash", &i.thumbhash)] {
                            value.iter().for_each(|v| item[key] = serde_json::json!(v));
                        }
                        if let Some((number, pid)) = i.snapshot.filter(|_| snapshot_links) {
                            item["snapshot"] = serde_json::json!(snapshot_url(app_url, org, project, number, pid));
                        }
                        if let Some(t) = thumbs.get(&i.sha256).and_then(Option::as_ref).filter(|_| i.wants_thumb()) {
                            item["thumb"] = serde_json::json!({
                                "url": item_url(app_url, org, project, &i.thumb_path()),
                                "width": t.width, "height": t.height, "bytes": t.bytes,
                            });
                        }
                        item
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

    /// The item whose thumbnail is at a path, if it's published and gets one.
    #[must_use]
    pub fn find_thumb(&self, path: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.wants_thumb() && i.thumb_path() == path)
    }

    /// Every URL a published item has: its own, and its thumbnail's when it gets one.
    fn urls<'a>(&'a self, app_url: &'a str, org: &'a str, project: &'a str) -> impl Iterator<Item = String> + 'a {
        self.items.iter().flat_map(move |i| item_urls(app_url, org, project, i))
    }
}

/// What a project makes public, for its settings: the manifest's URL and each published screenshot's.
///
/// # Errors
/// On a database error.
pub async fn public_list(app_url: &str, org: &str, project: &Project) -> laravel::Result<serde_json::Value> {
    let published = published(project).await?;
    let items: Vec<serde_json::Value> = published
        .groups
        .iter()
        .flat_map(|(group, _)| published.items.iter().filter(move |i| &i.group == group))
        .map(|i| {
            serde_json::json!({
                "group": i.group, "name": i.name, "platform": i.platform,
                "url": item_url(app_url, org, &project.slug, &i.path),
            })
        })
        .collect();
    let versions: Vec<serde_json::Value> = super::gallery_versions::list(project.id)
        .await?
        .iter()
        .map(|v| {
            serde_json::json!({
                "key": v.key, "label": v.label, "commit": v.commit_sha, "released_at": v.released_at,
                "manifest": manifest_url(app_url, org, &format!("{}@{}", project.slug, v.key)),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "enabled": project.gallery_enabled,
        "manifest_url": (!items.is_empty()).then(|| manifest_url(app_url, org, &project.slug)),
        "items": items,
        "versions": versions,
    }))
}

/// The project at `/g/<org>/<project>`, when its gallery is on.
///
/// # Errors
/// On a database error.
pub async fn project_by_slugs(org: &str, project: &str) -> laravel::Result<Option<(Organization, Project)>> {
    let Some(organization) = Organization::query().filter(Organization::slug.eq(org)).first().await? else {
        return Ok(None);
    };
    let found = Project::live()
        .filter(Project::organization_id.eq(organization.id) & Project::slug.eq(project))
        .first()
        .await?
        .filter(|p| p.gallery_enabled);
    Ok(found.map(|p| (organization, p)))
}

/// The URLs a build's change can make stale: its changed, added or removed published screenshots' (an unchanged one's
/// cached copy is still right, and purging it would only cost a credit), and the manifest. Empty when the build isn't
/// a CI build on the default branch or the project publishes nothing.
///
/// # Errors
/// On a database error.
pub async fn stale_urls(app_url: &str, build: &Build) -> laravel::Result<Vec<String>> {
    let project = Project::find_or_fail(build.project_id).await?;
    if build.mode != "ci" || build.branch != project.default_branch {
        return Ok(vec![]);
    }
    let published = published(&project).await?;
    if published.items.is_empty() {
        return Ok(vec![]);
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let names: HashSet<String> = super::snapshots::of_build(build.id)
        .await?
        .into_iter()
        .filter(|s| s.state != "unchanged")
        .map(|s| s.name)
        .collect();
    let mut urls = manifest_urls(app_url, &org.slug, &project.slug);
    urls.extend(
        published
            .items
            .iter()
            .filter(|i| names.contains(&i.name))
            .flat_map(|i| item_urls(app_url, &org.slug, &project.slug, i)),
    );
    Ok(urls)
}

/// Purge every gallery URL a project publishes now or published at its last purge, in the background: call it before
/// the gallery is turned off. Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_project(project_id: i64) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let urls = all_urls(&crate::http::api::builds::app_url(), &project).await?;
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: Some(project_id), urls }.dispatch().await?;
    Ok(())
}

/// Purge the URLs a project's gallery publishes, as they read under this organization slug: after a rename, for the old
/// slug (Cloudflare would serve its old answers for a day instead of the redirect) and the new one (which may hold a
/// redirect cached from an earlier rename the other way). Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let published = published(&project).await?;
    if published.items.is_empty() {
        return Ok(());
    }
    let app_url = crate::http::api::builds::app_url();
    let mut urls = manifest_urls(&app_url, old_slug, &project.slug);
    urls.extend(published.urls(&app_url, old_slug, &project.slug));
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

/// Purge a project's manifest, in the background: call it after the project is made public or private, since the
/// manifest links to its builds only while they're public (a cached copy would keep the links for a day after the
/// builds are made private). Does nothing when purges aren't configured or the gallery is off.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_manifest(project_id: i64) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    if !project.gallery_enabled {
        return Ok(());
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let urls = manifest_urls(&crate::http::api::builds::app_url(), &org.slug, &project.slug);
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

/// Purge the URLs a project's gallery publishes, as they read under its old project slug, after a rename (Cloudflare
/// would serve its old answers for a day). Does nothing when purges aren't configured or the gallery publishes nothing.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_project_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let published = published(&project).await?;
    if published.items.is_empty() {
        return Ok(());
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let app_url = crate::http::api::builds::app_url();
    let mut urls = manifest_urls(&app_url, &org.slug, old_slug);
    urls.extend(published.urls(&app_url, &org.slug, old_slug));
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

/// Every URL a project publishes now: what to purge before its gallery is turned off.
///
/// # Errors
/// On a database error.
pub async fn all_urls(app_url: &str, project: &Project) -> laravel::Result<Vec<String>> {
    let published = published(project).await?;
    if published.items.is_empty() {
        return Ok(vec![]);
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let mut urls = manifest_urls(app_url, &org.slug, &project.slug);
    urls.extend(published.urls(app_url, &org.slug, &project.slug));
    Ok(urls)
}

/// A published item's URLs: its own, and its thumbnail's when it gets one (served once made, a 404 until then).
fn item_urls(app_url: &str, org: &str, project: &str, item: &Item) -> Vec<String> {
    let mut urls = vec![item_url(app_url, org, project, &item.path)];
    if item.wants_thumb() {
        urls.push(item_url(app_url, org, project, &item.thumb_path()));
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, path: &str, width: Option<i32>) -> Item {
        Item {
            group: "g".into(),
            name: name.into(),
            platform: String::new(),
            path: path.into(),
            sha256: String::new(),
            content_type: "image/png".into(),
            width,
            height: None,
            bytes: 0,
            since: String::new(),
            thumb_path_free: true,
            snapshot: None,
            color: None,
            thumbhash: None,
        }
    }

    #[test]
    fn thumbnails_are_for_1x_screenshots_at_a_path_beside_them() {
        let wide = item("screenshots/app/billing/1440-dark", "screenshots/app/billing/1440-dark.png", Some(1440));
        assert!(wide.wants_thumb());
        assert_eq!(wide.thumb_path(), "screenshots/app/billing/1440-dark.thumb.webp");
        let at = item("home.png", "home@chrome-linux.png", Some(1280));
        assert_eq!(at.thumb_path(), "home@chrome-linux.thumb.webp");
        assert!(item("home", "home.png", None).wants_thumb(), "a width not known yet: making it finds out");
        assert!(!item("screenshots/app/billing/1440-dark-2x", "x.png", Some(2880)).wants_thumb());
        assert!(!item("home-2x.png", "home-2x.png", Some(2880)).wants_thumb());
        assert!(item("phone/390-light", "phone/390-light.png", Some(390)).wants_thumb(), "narrow: when it's worth it");
        assert!(item("exact", "exact.png", Some(640)).wants_thumb());
    }

    #[test]
    fn item_urls_encode_each_segment() {
        assert_eq!(
            item_url("https://app.visualci.com/", "acme", "web", "screens/home page@ios.png"),
            "https://app.visualci.com/g/acme/web/screens/home%20page@ios.png"
        );
        assert_eq!(
            manifest_url("https://app.visualci.com", "acme", "web"),
            "https://app.visualci.com/g/acme/web/gallery.json"
        );
        assert_eq!(
            manifest_url("https://app.visualci.com", "acme", "web@v1-0-0"),
            "https://app.visualci.com/g/acme/web/gallery@v1-0-0.json"
        );
        assert_eq!(
            legacy_manifest_url("https://app.visualci.com", "acme", "web"),
            "https://app.visualci.com/g/acme/web.json"
        );
    }
}
