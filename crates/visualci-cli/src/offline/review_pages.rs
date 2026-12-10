//! `visualci review`'s page routes: a page's images (by snapshot id and position, never by a path from the request),
//! "Also accept this version" (the new file becomes its reference's next variant) and its Undo.

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use visualci_core::local::manifest::{self, Manifest};

use super::{Shared, lock, not_found, reviewed};
use crate::offline::review_api as api;
use crate::offline::review_ops::{self as ops, index_of};

pub(crate) fn content_type(file: &str) -> &'static str {
    match file.rsplit_once('.').map(|(_, e)| e) {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

/// The results folder's copy (as the manifest names it) of a snapshot's page: its new image (`head`), what it was
/// compared with (`base`), or the diff (`overlay`).
pub(crate) fn image_file<'a>(m: &'a Manifest, id: &str, position: u32, side: &str) -> Option<&'a String> {
    let e = m.snapshots.iter().find(|e| api::id(&e.name) == id)?;
    let page = e.pages.iter().find(|p| Some(p.page) == position.checked_add(1))?;
    match side {
        "head" => page.new_file.as_ref(),
        "base" => page.reference_file.as_ref(),
        "overlay" => page.diff_file.as_ref(),
        _ => None,
    }
}

/// `GET /api/local/images/{id}/{position}/{side}`: a page's new image (`head`), what it was compared with (`base`),
/// or the diff between them with the changes in red (`overlay`): the copies verify wrote in the results folder.
pub async fn image(
    State(shared): State<Shared>,
    UrlPath((id, position, side)): UrlPath<(String, u32, String)>,
) -> Response {
    let s = lock(&shared);
    let Some(file) = image_file(&s.manifest, &id, position, &side) else { return not_found("That image") };
    match std::fs::read(manifest::copy_path(&s.layout.results, file)) {
        Ok(bytes) => ([(header::CONTENT_TYPE, content_type(file))], bytes).into_response(),
        Err(_) => not_found("That image"),
    }
}

/// `POST …/snapshots/{id}/pages/{position}/variant`: "Also accept this version". The snapshot's new file becomes its
/// reference's next variant, staged in git, so every changed page of it now matches. The hosted service's other page
/// action, ignoring a change's areas, isn't local.
pub async fn page_action(
    State(shared): State<Shared>,
    UrlPath((_, _, _, id, position, action)): UrlPath<(String, String, u32, String, u32, String)>,
) -> Response {
    if action != "variant" {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Only VisualCI's hosted service ignores changes." })))
            .into_response();
    }
    let mut s = lock(&shared);
    let Some(i) = index_of(&s, &id) else { return not_found("That snapshot") };
    let done = ops::variant(&mut s, i, position);
    reviewed(&s, done)
}

/// `DELETE …/pages/{position}/variant`: the toast's Undo. Deletes the variant this session added (putting it back
/// as the reference, for a mapping that updates references in place) and the pages as they were.
pub async fn undo_page_action(
    State(shared): State<Shared>,
    UrlPath((_, _, _, id, _, _)): UrlPath<(String, String, u32, String, u32, String)>,
) -> Response {
    let mut s = lock(&shared);
    let Some(i) = index_of(&s, &id) else { return not_found("That snapshot") };
    let done = ops::undo_variant(&mut s, i);
    reviewed(&s, done)
}
