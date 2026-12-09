//! What a project's page actions left behind: also accepted versions (`variants`, the `variant` action, "Also accept
//! this version") and ignored changes (`ignored_changes`, the `ignore` action, "Always ignore changes in these
//! areas"). Every later comparison reads them, so removing one undoes its action from the next build on (sc-11441).
//! Builds already compared keep the result they had.

use std::collections::HashMap;

use laravel::db;
use serde_json::{Value, json};

use crate::models::{Blob, Diff, IgnoredChange, User, Variant};
use crate::storage::BlobStore;

/// The two kinds, as the actions name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Variant,
    Ignore,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "variant" => Some(Kind::Variant),
            "ignore" => Some(Kind::Ignore),
            _ => None,
        }
    }

    /// The action whose permission removing one needs: the same as adding it (`approvers::may_review`).
    pub fn action(self) -> &'static str {
        match self {
            Kind::Variant => "variant",
            Kind::Ignore => "ignore",
        }
    }
}

/// Who added each, by user id: their name, or none for a project token (an agent with **CI token can approve**).
async fn names(ids: impl Iterator<Item = i64>) -> laravel::Result<HashMap<i64, String>> {
    let mut ids: Vec<i64> = ids.collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(User::query().filter(User::id.is_in(ids)).get().await?.into_iter().map(|u| (u.id, u.name)).collect())
}

/// The project's also-accepted pages and always-ignored diffs, newest first. A variant's `image_url` is a presigned
/// link to the page it accepted (`store` signs it). An ignored change's is the page it was ignored on, with its
/// `regions` (the areas it ignores) and `image_size` to box them on it; rows from before have neither.
pub async fn list(project_id: i64, store: Option<&BlobStore>) -> laravel::Result<Value> {
    let variants =
        Variant::query().filter(Variant::project_id.eq(project_id)).order_by(Variant::id.desc()).get().await?;
    let ignored = IgnoredChange::query()
        .filter(IgnoredChange::project_id.eq(project_id))
        .order_by(IgnoredChange::id.desc())
        .get()
        .await?;
    let names =
        names(variants.iter().filter_map(|v| v.created_by).chain(ignored.iter().filter_map(|i| i.created_by))).await?;
    let sources = sources(ignored.iter().filter_map(|i| i.diff_id)).await?;
    let by = |id: Option<i64>| id.and_then(|id| names.get(&id).cloned());
    Ok(json!({
        "variants": variants.iter().map(|v| json!({
            "id": v.id,
            "name": v.name,
            "platform": v.platform,
            "page": v.page_index + 1,
            "image_url": store.and_then(|s| s.download_url(&v.image).ok()),
            "added_by": by(v.created_by),
            "added_at": super::gallery::rfc3339(v.created_at),
        })).collect::<Vec<_>>(),
        "ignored": ignored.iter().map(|i| {
            let source = i.diff_id.and_then(|id| sources.get(&id));
            json!({
            "id": i.id,
            "name": i.name,
            "platform": i.platform,
            "page": i.page_index + 1,
            "fingerprint": i.fingerprint,
            "image_url": source.filter(|s| s.stored).and_then(|s| store?.download_url(&s.image).ok()),
            "image_size": source.and_then(|s| s.size),
            "regions": source.map(|s| &s.regions),
            "added_by": by(i.created_by),
            "added_at": super::gallery::rfc3339(i.created_at),
            })
        }).collect::<Vec<_>>(),
    }))
}

/// What an ignored change was made from: the page's image, whether it's still stored, its size when recorded, and
/// the diff's areas.
struct Source {
    image: String,
    stored: bool,
    size: Option<[i32; 2]>,
    regions: Vec<visualci_core::diff::Region>,
}

async fn sources(ids: impl Iterator<Item = i64>) -> laravel::Result<HashMap<i64, Source>> {
    let ids: Vec<i64> = ids.collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let diffs = Diff::query().filter(Diff::id.is_in(ids)).get().await?;
    let shas: Vec<String> = diffs.iter().map(|d| d.head_image.clone()).collect();
    let sizes: HashMap<String, Option<[i32; 2]>> = Blob::query()
        .filter(Blob::sha256.is_in(shas))
        .get()
        .await?
        .into_iter()
        .map(|b| (b.sha256, b.width.zip(b.height).map(|(w, h)| [w, h])))
        .collect();
    Ok(diffs
        .into_iter()
        .map(|d| {
            let regions = super::diffs::result(&d).map(|r| r.regions).unwrap_or_default();
            let stored = sizes.get(&d.head_image);
            let (stored, size) = (stored.is_some(), stored.copied().flatten());
            (d.id, Source { image: d.head_image, stored, size, regions })
        })
        .collect())
}

/// Who ignored a page's change, for the build page: the ignored change that matches the page (its snapshot, page and
/// diff fingerprint), with its `id` for removing it. None when the change was removed since, or the page is from
/// before ignored changes kept their page.
pub async fn ignored_by(
    project_id: i64,
    name: &str,
    platform: &str,
    page_index: i32,
    fingerprint: &str,
) -> laravel::Result<Option<Value>> {
    let Some(i) = IgnoredChange::query()
        .filter(
            IgnoredChange::project_id.eq(project_id)
                & IgnoredChange::name.eq(name)
                & IgnoredChange::platform.eq(platform)
                & IgnoredChange::page_index.eq(page_index)
                & IgnoredChange::fingerprint.eq(fingerprint),
        )
        .first()
        .await?
    else {
        return Ok(None);
    };
    let names = names(i.created_by.into_iter()).await?;
    Ok(Some(json!({
        "id": i.id,
        "added_by": i.created_by.and_then(|id| names.get(&id).cloned()),
        "added_agent": i.created_agent,
        "added_at": super::gallery::rfc3339(i.created_at),
    })))
}

/// Remove one, so later builds compare that page as if its action never happened. False when the project has no
/// such row (already removed, or another project's).
pub async fn remove(project_id: i64, kind: Kind, id: i64) -> laravel::Result<bool> {
    let removed = match kind {
        Kind::Variant => {
            db::query!("DELETE FROM variants WHERE id = {id} AND project_id = {project_id}").delete().await?
        }
        Kind::Ignore => {
            db::query!("DELETE FROM ignored_changes WHERE id = {id} AND project_id = {project_id}").delete().await?
        }
    };
    Ok(removed > 0)
}
