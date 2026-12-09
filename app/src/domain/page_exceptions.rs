//! What a project's page actions left behind: also accepted versions (`variants`, the `variant` action, "Also accept
//! this version") and ignored changes (`ignored_changes`, the `ignore` action, "Always ignore changes in these
//! areas"). Every later comparison reads them, so removing one undoes its action from the next build on (sc-11441).
//! Builds already compared keep the result they had.

use std::collections::HashMap;

use laravel::db;
use serde_json::{Value, json};

use crate::models::{IgnoredChange, User, Variant};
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
/// link to the page it accepted (`store` signs it); an ignored diff has only its fingerprint, which no image shows.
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
        "ignored": ignored.iter().map(|i| json!({
            "id": i.id,
            "name": i.name,
            "platform": i.platform,
            "fingerprint": i.fingerprint,
            "added_by": by(i.created_by),
            "added_at": super::gallery::rfc3339(i.created_at),
        })).collect::<Vec<_>>(),
    }))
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
