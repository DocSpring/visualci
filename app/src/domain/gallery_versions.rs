//! Gallery versions (sc-9563): what a project's gallery published at a release, kept for good. A project reports a
//! version only when its setup says so (`visualci release v2.0.0`, or the CI provider's tag); nothing changes for one
//! that doesn't. Each version is served at its own URLs, `/g/<org>/<project>@<key>.json` and
//! `/g/<org>/<project>@<key>/<path>`, and the main manifest lists the versions, newest first.
//!
//! A version's screenshots, groups and names never change once it's recorded: its rows hold them, and its blobs are
//! kept by retention and project deletion for as long as the rows are. The one thing filled in later is a thumbnail
//! made after it ([`fill_thumbs`]); until then its manifest is cached for a minute, then like the main manifest (it
//! lists every version, so recording one purges it). Its images never change, and are cached for a year.

use std::collections::HashMap;

use laravel::db;

use super::gallery::{self, Item, Published, Thumb};
use crate::models::Project;

/// The longest version label.
pub const MAX_LABEL: usize = 64;

/// A recorded version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub id: i64,
    pub key: String,
    pub label: String,
    pub commit_sha: String,
    pub released_at: String,
}

/// A version's key, from its label: lowercase, each run of anything but letters and digits one hyphen, no hyphen at
/// either end (`v1.0.0+build.5` → `v1-0-0-build-5`), so it's a URL segment and the gallery libraries' value key
/// (`^[a-z0-9]+(-[a-z0-9]+)*$`). `None` when that leaves nothing, or `latest`, the libraries' name for the main
/// manifest.
#[must_use]
pub fn key_of(label: &str) -> Option<String> {
    let mut key = String::with_capacity(label.len());
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
        } else if !key.is_empty() && !key.ends_with('-') {
            key.push('-');
        }
    }
    while key.ends_with('-') {
        key.pop();
    }
    (!key.is_empty() && key != "latest").then_some(key)
}

/// Whether a version label is acceptable: 1 to [`MAX_LABEL`] letters, digits, dots, dashes, pluses and underscores.
#[must_use]
pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL
        && label.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
}

/// Why a version wasn't recorded.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The label or its key isn't acceptable.
    Invalid(String),
    /// The version is already recorded at another commit.
    Taken(String),
    /// The gallery published nothing at that commit.
    Nothing(String),
    /// The project has [`MAX_VERSIONS`] already.
    Full(String),
}

/// The most versions a project keeps: a guard against a setup that tags every commit, not a price (support can raise
/// it for a project that needs more).
pub const MAX_VERSIONS: i64 = 500;

/// A version just recorded (`true`) or recorded before at the same commit (`false`).
pub type Recorded = (Version, bool);

/// Record a version at a commit (`history`: the commit, then its ancestors, newest first): what the gallery
/// published there, frozen. The same version at the same commit again answers the one recorded; at another commit it's
/// refused, since a version's screenshots never change.
///
/// # Errors
/// On a database error.
pub async fn record(project: &Project, label: &str, history: &[String]) -> laravel::Result<Result<Recorded, Refused>> {
    let label = label.trim();
    if !valid_label(label) {
        return Ok(Err(Refused::Invalid(format!(
            "version must be 1 to {MAX_LABEL} letters, digits, dots, dashes, pluses and underscores (v2.0.0)"
        ))));
    }
    let Some(key) = key_of(label) else {
        return Ok(Err(Refused::Invalid(format!(
            "{label:?} can't be a version: it needs a letter or digit, and isn't latest"
        ))));
    };
    let Some(commit) = history.first().cloned() else {
        return Ok(Err(Refused::Invalid("commit is required".into())));
    };
    let project_id = project.id;
    if let Some(existing) = find(project_id, &key).await? {
        return Ok(if existing.commit_sha == commit { Ok((existing, false)) } else { Err(taken(&existing)) });
    }
    let count: i64 = db::query!("SELECT count(*) FROM gallery_versions WHERE project_id = {project_id}")
        .scalar::<i64>()
        .await?
        .unwrap_or(0);
    if count >= MAX_VERSIONS {
        return Ok(Err(Refused::Full(format!(
            "this project has {count} versions, the most a project keeps ({MAX_VERSIONS}); contact support \
             (support@visualci.com) if you need more"
        ))));
    }
    let published = gallery::published_at(project, history).await?;
    if published.items.is_empty() {
        return Ok(Err(Refused::Nothing(format!(
            "the gallery published nothing at {commit}: it needs an approved default-branch CI build at or before \
             that commit whose visualci.yml has a gallery section"
        ))));
    }
    let groups = serde_json::json!(
        published
            .groups
            .iter()
            .map(|(name, title)| serde_json::json!({ "name": name, "title": title }))
            .collect::<Vec<_>>()
    );
    let created = db::transaction(async |_| {
        let id: Option<i64> = db::query!(
            "INSERT INTO gallery_versions (project_id, key, label, commit_sha, released_at, groups) \
             VALUES ({project_id}, {key}, {label}, {commit}, now(), {groups}) \
             ON CONFLICT (project_id, key) DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        let Some(id) = id else { return Ok(None) };
        // The thumbnails it copies, held until it commits: a thumbnail sync deleting one meanwhile waits, and then
        // finds this version naming its blob, which it leaves alone.
        let thumbs = locked_thumbs(project_id).await?;
        for (position, item) in published.items.iter().enumerate() {
            insert_item(id, i32::try_from(position).unwrap_or(i32::MAX), item, &thumbs).await?;
        }
        let waiting = published.items.iter().any(|i| i.wants_thumb() && !thumbs.contains_key(&i.sha256));
        Ok::<_, laravel::Error>(Some(waiting))
    })
    .await?;
    let Some(version) = find(project_id, &key).await? else {
        return Err(laravel::Error::msg("the version just recorded is gone"));
    };
    let Some(waiting) = created else {
        // Recorded meanwhile by another request.
        return Ok(if version.commit_sha == commit { Ok((version, false)) } else { Err(taken(&version)) });
    };
    // Its missing thumbnails, made now (not through `request`'s debounce, which a manifest request may have just used).
    if waiting && let Err(e) = (crate::jobs::gallery_thumbs::SyncGalleryThumbs { project_id }).dispatch().await {
        tracing::error!(project_id, error = %e, "couldn't queue the version's thumbnails");
    }
    // Every manifest lists the versions: the main one and each version's, cached at Cloudflare, are purged.
    if crate::jobs::purge_gallery::configured().is_some() {
        let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
        let app_url = crate::http::api::builds::app_url();
        let mut urls = gallery::manifest_urls(&app_url, &org.slug, &project.slug);
        for v in list(project_id).await? {
            urls.extend(gallery::manifest_urls(&app_url, &org.slug, &format!("{}@{}", project.slug, v.key)));
        }
        let purge = crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: Some(project_id), urls };
        if let Err(e) = purge.dispatch().await {
            tracing::error!(project_id, error = %e, "couldn't queue the purge of the gallery's manifests");
        }
    }
    Ok(Ok((version, true)))
}

fn taken(existing: &Version) -> Refused {
    Refused::Taken(format!(
        "{} is already recorded at commit {}; a version's screenshots never change",
        existing.label, existing.commit_sha
    ))
}

/// The project's thumbnails, as [`gallery::thumbs`], each row share-locked until the transaction ends.
async fn locked_thumbs(project_id: i64) -> laravel::Result<HashMap<String, Option<Thumb>>> {
    let rule = super::gallery_thumbs::RULE;
    let rows = db::query!(
        "SELECT source_sha256, thumb_sha256, width, height, bytes FROM gallery_thumbnails \
         WHERE project_id = {project_id} AND (thumb_sha256 IS NOT NULL OR rule >= {rule}) FOR SHARE"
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

async fn insert_item(
    version_id: i64,
    position: i32,
    item: &Item,
    thumbs: &HashMap<String, Option<Thumb>>,
) -> laravel::Result<()> {
    let wanted = item.wants_thumb();
    let made = if wanted { thumbs.get(&item.sha256) } else { None };
    // Still to make: filled in by `fill_thumbs` once it is. Known to be impossible: never.
    let thumb_wanted = wanted && made.is_none();
    let thumb = made.and_then(Option::as_ref);
    let (thumb_sha, thumb_width, thumb_height, thumb_bytes) =
        (thumb.map(|t| t.sha256.clone()), thumb.map(|t| t.width), thumb.map(|t| t.height), thumb.map(|t| t.bytes));
    let (group, name, platform, path, sha, content_type) = (
        item.group.clone(),
        item.name.clone(),
        item.platform.clone(),
        item.path.clone(),
        item.sha256.clone(),
        item.content_type.clone(),
    );
    let (width, height, bytes, since) = (item.width, item.height, item.bytes, item.since.clone());
    let (title, description) = (item.title.clone(), item.description.clone());
    db::query!(
        "INSERT INTO gallery_version_items (version_id, position, group_name, name, platform, path, sha256, \
           content_type, width, height, bytes, since, thumb_wanted, thumb_sha256, thumb_width, thumb_height, thumb_bytes, \
           title, description) \
         VALUES ({version_id}, {position}, {group}, {name}, {platform}, {path}, {sha}, {content_type}, {width}, \
           {height}, {bytes}, {since}, {thumb_wanted}, {thumb_sha}, {thumb_width}, {thumb_height}, {thumb_bytes}, \
           {title}, {description})"
    )
    .insert()
    .await?;
    Ok(())
}

fn version_of(r: &laravel::db::AnyRow) -> laravel::Result<Version> {
    Ok(Version {
        id: r.try_get("id")?,
        key: r.try_get("key")?,
        label: r.try_get("label")?,
        commit_sha: r.try_get("commit_sha")?,
        released_at: gallery::rfc3339(r.try_get::<laravel::time::Timestamp>("released_at")?),
    })
}

/// One of a project's versions, by key.
///
/// # Errors
/// On a database error.
pub async fn find(project_id: i64, key: &str) -> laravel::Result<Option<Version>> {
    let rows = db::query!(
        "SELECT id, key, label, commit_sha, released_at FROM gallery_versions \
         WHERE project_id = {project_id} AND key = {key}"
    )
    .select()
    .await?;
    rows.first().map(version_of).transpose()
}

/// A project's versions, newest first (by release time, then the one recorded last).
///
/// # Errors
/// On a database error.
pub async fn list(project_id: i64) -> laravel::Result<Vec<Version>> {
    db::query!(
        "SELECT id, key, label, commit_sha, released_at FROM gallery_versions WHERE project_id = {project_id} \
         ORDER BY released_at DESC, id DESC"
    )
    .select()
    .await?
    .iter()
    .map(version_of)
    .collect()
}

/// The versions list a manifest carries: each version's key, label, release time and manifest URL.
#[must_use]
pub fn listed(app_url: &str, org: &str, project: &str, versions: &[Version]) -> serde_json::Value {
    serde_json::json!(
        versions
            .iter()
            .map(|v| serde_json::json!({
                "key": v.key, "label": v.label, "released_at": v.released_at,
                "manifest": gallery::manifest_url(app_url, org, &format!("{project}@{}", v.key)),
            }))
            .collect::<Vec<_>>()
    )
}

/// A version's frozen gallery: its groups and items as recorded, and the thumbnails it has. `complete` when no
/// thumbnail is still to come, so its manifest can be cached for good.
pub struct Frozen {
    pub published: Published,
    pub thumbs: HashMap<String, Option<Thumb>>,
    pub complete: bool,
}

/// A version's frozen gallery.
///
/// # Errors
/// On a database error.
pub async fn frozen(version: &Version) -> laravel::Result<Frozen> {
    let id = version.id;
    let groups_json: serde_json::Value =
        db::query!("SELECT groups FROM gallery_versions WHERE id = {id}").scalar().await?.unwrap_or_default();
    let groups = groups_json
        .as_array()
        .map(|a| {
            a.iter()
                .map(|g| (g["name"].as_str().unwrap_or_default().to_string(), g["title"].as_str().map(str::to_string)))
                .collect()
        })
        .unwrap_or_default();
    // Previews from each image's blob (a version keeps its blobs): they depend only on its bytes, so they needn't be
    // recorded, and one filled in later shows in the version too.
    let rows = db::query!(
        "SELECT i.*, b.color AS preview_color, b.thumbhash AS preview_thumbhash FROM gallery_version_items i \
         LEFT JOIN blobs b ON b.sha256 = i.sha256 WHERE i.version_id = {id} ORDER BY i.position"
    )
    .select()
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    let mut thumbs = HashMap::new();
    let mut complete = true;
    for r in rows {
        let sha256: String = r.try_get("sha256")?;
        let thumb_sha: Option<String> = r.try_get("thumb_sha256")?;
        complete &= !r.try_get::<bool>("thumb_wanted")?;
        if let Some(thumb_sha) = &thumb_sha {
            thumbs.insert(
                sha256.clone(),
                Some(Thumb {
                    sha256: thumb_sha.clone(),
                    width: r.try_get::<Option<i32>>("thumb_width")?.unwrap_or_default(),
                    height: r.try_get::<Option<i32>>("thumb_height")?.unwrap_or_default(),
                    bytes: r.try_get::<Option<i64>>("thumb_bytes")?.unwrap_or_default(),
                }),
            );
        }
        items.push(Item {
            group: r.try_get("group_name")?,
            name: r.try_get("name")?,
            platform: r.try_get("platform")?,
            path: r.try_get("path")?,
            sha256,
            content_type: r.try_get("content_type")?,
            width: r.try_get("width")?,
            height: r.try_get("height")?,
            bytes: r.try_get("bytes")?,
            since: r.try_get("since")?,
            // Its thumbnail was its own when recorded, if it has one.
            thumb_path_free: thumb_sha.is_some(),
            // Not recorded: a version's manifest links to no build.
            snapshot: None,
            color: super::blobs::preview(r.try_get::<Option<String>>("preview_color")?.as_deref()),
            thumbhash: super::blobs::preview(r.try_get::<Option<String>>("preview_thumbhash")?.as_deref()),
            title: r.try_get("title")?,
            description: r.try_get("description")?,
        });
    }
    Ok(Frozen { published: Published { groups, items }, thumbs, complete })
}

/// A version's manifest: the gallery's manifest as it was, with its own image URLs (`<project>@<key>/…`), the version,
/// and every version.
#[must_use]
pub fn manifest(
    app_url: &str,
    org: &str,
    project: &str,
    version: &Version,
    frozen: &Frozen,
    versions: &[Version],
) -> serde_json::Value {
    let mut body =
        frozen.published.manifest(app_url, org, &format!("{project}@{}", version.key), &frozen.thumbs, false);
    body["project"] = serde_json::json!(format!("{org}/{project}"));
    body["version"] =
        serde_json::json!({ "key": version.key, "label": version.label, "released_at": version.released_at });
    body["versions"] = listed(app_url, org, project, versions);
    body
}

/// The screenshots versions still want thumbnails of, by SHA-256: made by the thumbnail sync like the gallery's own.
///
/// # Errors
/// On a database error.
pub async fn thumbs_wanted(project_id: i64) -> laravel::Result<Vec<String>> {
    Ok(db::query!(
        "SELECT DISTINCT i.sha256 FROM gallery_version_items i JOIN gallery_versions v ON v.id = i.version_id \
         WHERE v.project_id = {project_id} AND i.thumb_wanted"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get::<String>("sha256").ok())
    .collect())
}

/// Fill in the thumbnails made since a version was recorded (or record that none can be), from the project's
/// thumbnails: the only change a version's rows ever get. Returns how many versions changed.
///
/// # Errors
/// On a database error.
pub async fn fill_thumbs(project_id: i64) -> laravel::Result<u64> {
    let rule = super::gallery_thumbs::RULE;
    db::query!(
        "UPDATE gallery_version_items i SET thumb_wanted = false, thumb_sha256 = t.thumb_sha256, \
           thumb_width = t.width, thumb_height = t.height, thumb_bytes = t.bytes \
         FROM gallery_versions v, gallery_thumbnails t \
         WHERE i.version_id = v.id AND v.project_id = {project_id} AND i.thumb_wanted \
           AND t.project_id = v.project_id AND t.source_sha256 = i.sha256 \
           AND (t.thumb_sha256 IS NOT NULL OR t.rule >= {rule})"
    )
    .update()
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_lowercase_with_single_hyphens() {
        assert_eq!(key_of("v2.0.0").as_deref(), Some("v2-0-0"));
        assert_eq!(key_of("v1.0.0+build.5").as_deref(), Some("v1-0-0-build-5"));
        assert_eq!(key_of("--Release_2--").as_deref(), Some("release-2"));
        assert_eq!(key_of("..."), None);
        assert_eq!(key_of("Latest"), None, "the libraries' own value");
    }

    #[test]
    fn labels_are_short_and_plain() {
        assert!(valid_label("v2.0.0"));
        assert!(valid_label("2026.12.05+rc_1"));
        assert!(!valid_label(""));
        assert!(!valid_label("v2 beta"));
        assert!(!valid_label("v2/0"));
        assert!(!valid_label(&"1".repeat(65)));
    }
}
