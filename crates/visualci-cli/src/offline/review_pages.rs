//! `visualci review`'s page routes: a page's images (by snapshot id and position, never by a path from the request),
//! "Also accept this version" (the new file becomes its reference's next variant) and its Undo.

use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde_json::json;
use visualci_core::local::manifest::{self, Snapshot as Entry};
use visualci_core::local::{self, State as Compared};

use super::{Session, Shared, failed, in_place, lock, not_found, restore, source};
use crate::offline::review_api as api;
use crate::offline::verify::report;

/// Until the review screens are built into the CLI (the next part of Local VisualCI), `/` says what this is.
pub async fn index() -> Html<&'static str> {
    Html(
        "<!doctype html><meta charset=utf-8><title>VisualCI review</title><p>This is <code>visualci review</code>'s \
         server. Its screens come with the next part of Local VisualCI; the API is at <code>/api/ui/</code>.",
    )
}

fn content_type(file: &str) -> &'static str {
    match file.rsplit_once('.').map(|(_, e)| e) {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

fn index_of(s: &Session, id: &str) -> Option<usize> {
    s.manifest.snapshots.iter().position(|e| api::id(&e.name) == id)
}

/// `GET /api/local/images/{id}/{position}/{side}`: a page's new image (`head`), what it was compared with (`base`),
/// or the diff between them with the changes in red (`overlay`): the copies verify wrote in the results folder.
pub async fn image(
    State(shared): State<Shared>,
    UrlPath((id, position, side)): UrlPath<(String, u32, String)>,
) -> Response {
    let s = lock(&shared);
    let Some(e) = index_of(&s, &id).map(|i| &s.manifest.snapshots[i]) else { return not_found("That snapshot") };
    let Some(page) = e.pages.iter().find(|p| p.page == position + 1) else { return not_found("That page") };
    let file = match side.as_str() {
        "head" => page.new_file.as_ref(),
        "base" => page.reference_file.as_ref(),
        "overlay" => page.diff_file.as_ref(),
        _ => None,
    };
    let Some(file) = file else { return not_found("That image") };
    match std::fs::read(manifest::copy_path(&s.layout.results, file)) {
        Ok(bytes) => ([(header::CONTENT_TYPE, content_type(file))], bytes).into_response(),
        Err(_) => not_found("That image"),
    }
}

fn recompute(e: &mut Entry) {
    e.state = local::snapshot_state(&e.pages.iter().map(|p| p.state).collect::<Vec<_>>());
}

/// Writes a snapshot's new file as its reference's next variant (`home.v2.png`, `invoice.v2.pdf`), staged. With a
/// mapping that updates references in place, the reference goes back to git's, since the new file is now the variant.
/// Returns the variant's path.
fn add_variant(s: &Session, e: &Entry) -> anyhow::Result<PathBuf> {
    let l = &s.layout;
    let from = source(l, e).ok_or_else(|| anyhow::anyhow!("{} has no new file", e.name))?;
    let reference = l.base.join(&e.reference);
    let next = local::next_variant(&local::variants(&reference))
        .ok_or_else(|| anyhow::anyhow!("{} has a variant numbered too high for another", e.reference))?;
    let to = local::variant_path(&reference, next);
    report::copy(&l.base, &from, &to)?;
    if in_place(l, e) {
        restore(s, &e.reference)?;
    }
    report::stage(&l.base, &[to.clone(), reference]);
    Ok(to)
}

fn conflict(message: &str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "error": message }))).into_response()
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
    let e = &s.manifest.snapshots[i];
    let Some(page) = e.pages.iter().find(|p| p.page == position + 1) else { return not_found("That page") };
    if page.state != Compared::Changed || e.source.is_none() {
        return conflict("Only a changed page can be accepted as a variant.");
    }
    if let Some(file) = source(&s.layout, e)
        && let Err(refused) = super::fresh(&s, &file)
    {
        return refused;
    }
    let to = match add_variant(&s, e) {
        Ok(to) => to,
        Err(err) => return failed(&err),
    };
    let Some(n) = to.file_stem().and_then(|f| f.to_str()).and_then(|f| local::split_variant(f).1) else {
        return failed(&anyhow::anyhow!("{} isn't a variant's name", to.display()));
    };
    let e = &mut s.manifest.snapshots[i];
    let before = e.pages.clone();
    for p in e.pages.iter_mut().filter(|p| p.state == Compared::Changed) {
        p.state = Compared::Variant;
        p.variant = Some(n);
    }
    recompute(e);
    let name = e.name.clone();
    s.added.insert(name, (to, before));
    Json(api::summary(&s.manifest, &s.run, &s.reviews)).into_response()
}

/// `DELETE …/pages/{position}/variant`: the toast's Undo. Deletes the variant this session added (putting it back
/// as the reference, for a mapping that updates references in place) and the pages as they were.
pub async fn undo_page_action(
    State(shared): State<Shared>,
    UrlPath((_, _, _, id, _, _)): UrlPath<(String, String, u32, String, u32, String)>,
) -> Response {
    let mut s = lock(&shared);
    let Some(i) = index_of(&s, &id) else { return not_found("That snapshot") };
    let name = s.manifest.snapshots[i].name.clone();
    let Some((file, before)) = s.added.remove(&name) else { return not_found("A variant to undo") };
    let e = &s.manifest.snapshots[i];
    let l = &s.layout;
    let reference = l.base.join(&e.reference);
    let undone = (|| -> anyhow::Result<()> {
        if in_place(l, e) {
            report::copy(&l.base, &file, &reference)?;
        }
        report::guard(&l.base, &file)?;
        std::fs::remove_file(&file)?;
        Ok(())
    })();
    if let Err(err) = undone {
        return failed(&err);
    }
    report::stage(&l.base, &[file, reference]);
    let e = &mut s.manifest.snapshots[i];
    e.pages = before;
    recompute(e);
    Json(api::summary(&s.manifest, &s.run, &s.reviews)).into_response()
}
