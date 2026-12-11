//! What a project's page actions left behind: also accepted versions (`variants`, the `variant` action, "Also accept
//! this version") and ignored changes (`ignored_changes`, the `ignore` action, "Always ignore changes in these
//! areas"). Every later comparison reads them, so removing one undoes its action from the next build on (sc-11441).
//! Builds already compared keep the result they had.

use std::collections::HashMap;

use laravel::db;
use serde_json::{Value, json};

use crate::models::{Blob, Build, Diff, IgnoredChange, Snapshot, User, Variant};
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
    let made_on =
        made_on(variants.iter().filter_map(|v| v.snapshot_id).chain(ignored.iter().filter_map(|i| i.snapshot_id)))
            .await?;
    let by = |id: Option<i64>| id.and_then(|id| names.get(&id).cloned());
    // The build number and snapshot it was made on, while both are still there (sc-11457).
    let on = |id: Option<i64>| {
        id.and_then(|id| made_on.get(&id)).map(|(build, pid, _)| json!({"build": build, "snapshot": pid}))
    };
    // Whether it's a PDF's page, so the list names the page even when it's page 1 (null once its snapshot is gone).
    let document = |id: Option<i64>| id.and_then(|id| made_on.get(&id)).map(|(_, _, kind)| kind == "document");
    Ok(json!({
        "variants": variants.iter().map(|v| json!({
            "id": v.id,
            "name": v.name,
            "platform": v.platform,
            "page": v.page_index + 1,
            "document": document(v.snapshot_id),
            "image_url": store.and_then(|s| s.download_url(&v.image).ok()),
            "made_on": on(v.snapshot_id),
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
            "document": document(i.snapshot_id),
            "fingerprint": i.fingerprint,
            "image_url": source.filter(|s| s.stored).and_then(|s| store?.download_url(&s.image).ok()),
            "image_size": source.and_then(|s| s.size),
            "regions": source.map(|s| &s.regions),
            "made_on": on(i.snapshot_id),
            "added_by": by(i.created_by),
            "added_at": super::gallery::rfc3339(i.created_at),
            })
        }).collect::<Vec<_>>(),
    }))
}

/// Each snapshot's build number and public id, by snapshot id: those still there (retention removes old builds).
/// Each snapshot's build number, public id and kind (`document` for a PDF).
async fn made_on(ids: impl Iterator<Item = i64>) -> laravel::Result<HashMap<i64, (i32, String, String)>> {
    let mut ids: Vec<i64> = ids.collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let snapshots = Snapshot::query().filter(Snapshot::id.is_in(ids)).get().await?;
    let builds: HashMap<i64, i32> = Build::query()
        .filter(Build::id.is_in(snapshots.iter().map(|s| s.build_id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|b| (b.id, b.number))
        .collect();
    Ok(snapshots
        .into_iter()
        .filter_map(|s| builds.get(&s.build_id).map(|n| (s.id, (*n, s.pid.to_string(), s.kind))))
        .collect())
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

/// How long after Remove its Undo still puts the row back.
const UNDO_FOR: i64 = 24 * 60 * 60;

/// Remove one, so later builds compare that page as if its action never happened. Returns the removed row sealed with
/// the app's key, for [`restore`] (the toast's Undo); None when the project has no such row (already removed, or another
/// project's).
pub async fn remove(project_id: i64, kind: Kind, id: i64) -> laravel::Result<Option<String>> {
    let row = match kind {
        Kind::Variant => {
            let Some(v) =
                Variant::query().filter(Variant::id.eq(id) & Variant::project_id.eq(project_id)).first().await?
            else {
                return Ok(None);
            };
            json!({
                "id": v.id, "name": v.name, "platform": v.platform, "page_index": v.page_index, "image": v.image,
                "build_id": v.build_id, "snapshot_id": v.snapshot_id, "created_by": v.created_by,
                "created_agent": v.created_agent, "created_at": super::gallery::rfc3339(v.created_at),
            })
        }
        Kind::Ignore => {
            let Some(i) = IgnoredChange::query()
                .filter(IgnoredChange::id.eq(id) & IgnoredChange::project_id.eq(project_id))
                .first()
                .await?
            else {
                return Ok(None);
            };
            json!({
                "id": i.id, "name": i.name, "platform": i.platform, "page_index": i.page_index,
                "fingerprint": i.fingerprint, "diff_id": i.diff_id, "build_id": i.build_id,
                "snapshot_id": i.snapshot_id, "created_by": i.created_by, "created_agent": i.created_agent,
                "created_at": super::gallery::rfc3339(i.created_at),
            })
        }
    };
    let removed = match kind {
        Kind::Variant => {
            db::query!("DELETE FROM variants WHERE id = {id} AND project_id = {project_id}").delete().await?
        }
        Kind::Ignore => {
            db::query!("DELETE FROM ignored_changes WHERE id = {id} AND project_id = {project_id}").delete().await?
        }
    };
    if removed == 0 {
        return Ok(None);
    }
    let sealed = json!({
        "project_id": project_id,
        "kind": kind.action(),
        "removed_at": laravel::now().timestamp().as_second(),
        "row": row,
    });
    Ok(Some(laravel::crypt::encrypt_string(&sealed.to_string())?))
}

/// Undo a [`remove`]: put the row back as it was (its id, who added it and when), from the sealed copy Remove returned.
/// `Ok(Err(message))` when the copy isn't one of this project's, is of the other kind, or is more than a day old.
/// Putting back a row that's back already does nothing.
pub async fn restore(project_id: i64, kind: Kind, sealed: &str) -> laravel::Result<Result<i64, String>> {
    let refused = |m: &str| Ok(Err(m.to_string()));
    let Ok(plain) = laravel::crypt::decrypt_string(sealed) else { return refused("this undo isn't valid") };
    let Ok(copy) = serde_json::from_str::<Value>(&plain) else { return refused("this undo isn't valid") };
    if copy["project_id"].as_i64() != Some(project_id) || copy["kind"].as_str() != Some(kind.action()) {
        return refused("this undo is for something else");
    }
    if copy["removed_at"].as_i64().is_none_or(|at| laravel::now().timestamp().as_second() - at > UNDO_FOR) {
        return refused("it was removed more than a day ago: take the page action again");
    }
    let r = &copy["row"];
    let (Some(id), Some(name), Some(platform), Some(page_index), Some(created_at)) = (
        r["id"].as_i64(),
        r["name"].as_str(),
        r["platform"].as_str(),
        r["page_index"].as_i64().and_then(|p| i32::try_from(p).ok()),
        r["created_at"].as_str(),
    ) else {
        return refused("this undo isn't valid");
    };
    let (build_id, snapshot_id, created_by) =
        (r["build_id"].as_i64(), r["snapshot_id"].as_i64(), r["created_by"].as_i64());
    let created_agent = r["created_agent"].as_str();
    match kind {
        Kind::Variant => {
            let Some(image) = r["image"].as_str() else { return refused("this undo isn't valid") };
            db::query!(
                "INSERT INTO variants (id, project_id, name, platform, page_index, image, build_id, snapshot_id,
                   created_by, created_agent, created_at, updated_at)
                 VALUES ({id}, {project_id}, {name}, {platform}, {page_index}, {image}, {build_id}, {snapshot_id},
                   {created_by}, {created_agent}, CAST({created_at} AS timestamptz), now())
                 ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
        }
        Kind::Ignore => {
            let Some(fingerprint) = r["fingerprint"].as_str() else { return refused("this undo isn't valid") };
            let diff_id = r["diff_id"].as_i64();
            db::query!(
                "INSERT INTO ignored_changes (id, project_id, name, platform, fingerprint, page_index, diff_id,
                   build_id, snapshot_id, created_by, created_agent, created_at, updated_at)
                 VALUES ({id}, {project_id}, {name}, {platform}, {fingerprint}, {page_index}, {diff_id}, {build_id},
                   {snapshot_id}, {created_by}, {created_agent}, CAST({created_at} AS timestamptz), now())
                 ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
        }
    }
    Ok(Ok(id))
}
