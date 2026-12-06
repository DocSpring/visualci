//! Base redraws after a renderer update: what they cost, and drawing them from a stored copy of the PDF.

use super::renderer::{draw_next, project_token, waiting_build_of};
use app::models::{Build, Render};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::Value;

/// What build `commit` was charged, and the references of its credit transactions.
async fn charged(commit: &str) -> laravel::Result<(Value, String)> {
    let build = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap();
    assert_eq!(build.state, "completed", "build {commit}");
    let id = build.id;
    let references: Vec<String> = db::query!("SELECT reference FROM credit_transactions WHERE build_id = {id}")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default())
        .collect();
    Ok((build.charged, references.join("; ")))
}

/// A base drawn again only because VisualCI's renderer version changed (the same engine and DPI) costs the build
/// nothing, and its credit history says so; the head's own pages are charged as usual. A base drawn again because the
/// project's own settings changed (here its DPI) is charged like any page (sc-10019).
#[laravel::test]
async fn a_base_redrawn_for_a_renderer_update_is_free_but_a_settings_change_is_charged(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(renderer_update_free(app)).await
}

async fn renderer_update_free(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    // Each case in a project of its own: a baseline drawn on main, then a build whose head changed.
    for (case, old_key, free) in [("u", "pdfbox/140dpi/0", true), ("s", "pdfbox/72dpi/1", false)] {
        let token = project_token().await?;
        let (first, commit) = (format!("{case}1"), format!("{case}2"));
        waiting_build_of(&app, &token, &first, Some(&format!("{case} base"))).await;
        draw_next(&app, 2, 1).await;
        assert_eq!(
            Build::query().filter(Build::commit_sha.eq(first.as_str())).first().await?.unwrap().state,
            "completed"
        );
        // The baseline was drawn by an older renderer (version 0), or with other settings (72 dpi): the base is drawn
        // again the way the head is.
        db::query!("UPDATE renders SET renderer = {old_key} WHERE state = 'done' AND renderer = 'pdfbox/140dpi/1'")
            .update()
            .await?;
        let commit = commit.as_str();
        waiting_build_of(&app, &token, commit, Some(&format!("{case} head"))).await;
        // The head's render is queued first (1 page), then the base's (2 pages).
        let head = draw_next(&app, 1, 10).await;
        let base = draw_next(&app, 2, 20).await;
        assert_eq!(Render::find_or_fail(head).await?.renderer, "pdfbox/140dpi/1");
        assert!(!Render::find_or_fail(head).await?.renderer_update, "the head's own render is never free");
        assert_eq!(Render::find_or_fail(base).await?.renderer_update, free, "{case}");
        let (charged, references) = charged(commit).await?;
        let build_id = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap().id;
        let spent: i64 =
            db::query!("SELECT COALESCE(-SUM(amount), 0)::BIGINT FROM credit_transactions WHERE build_id = {build_id}")
                .scalar()
                .await?
                .unwrap_or(0);
        let charged_pages = if free { 1 } else { 3 };
        let expected =
            app::domain::processing::Usage { snapshot_checks: 1, rendered_pages: charged_pages, ..Default::default() };
        assert_eq!(spent, expected.credits(), "{commit}: {references}");
        assert_eq!(charged["rendered_pages"], charged_pages, "{charged}");
        if free {
            assert_eq!(charged["renderer_update_pages"], 2, "{charged}");
            assert!(references.contains("2 pages redrawn (renderer update, not charged)"), "{references}");
        } else {
            assert_eq!(charged["renderer_update_pages"], 0, "{charged}");
            assert!(!references.contains("renderer update"), "{references}");
        }
    }
    Ok(())
}

/// After a renderer version bump, a PDF that didn't change is drawn again for free, head and base alike: they share one
/// render, marked a renderer update because the project had the same PDF drawn by the older version. The build pays
/// only its snapshot check, and its credit history lists the pages as not charged, in a line of 0 credits. The same PDF
/// under the project's own new settings (another DPI) is charged (sc-10019).
#[laravel::test]
async fn an_unchanged_pdf_drawn_again_after_a_renderer_update_is_free(app: Application) -> laravel::Result<()> {
    Box::pin(unchanged_pdf_free(app)).await
}

async fn unchanged_pdf_free(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    // Each case in a project of its own: the same PDF on main twice, its first render under an older key.
    for (case, old_key, free) in [("n", "pdfbox/140dpi/0", true), ("d", "pdfbox/72dpi/1", false)] {
        let token = project_token().await?;
        let (first, commit, name) = (format!("{case}1"), format!("{case}2"), format!("{case} same"));
        waiting_build_of(&app, &token, &first, Some(&name)).await;
        draw_next(&app, 2, 1).await;
        // The baseline was drawn by an older renderer (version 0), or with other settings (72 dpi).
        let sha = visualci_core::sha256_hex(format!("%PDF-1.4 renderer test {name}").as_bytes());
        db::query!("UPDATE renders SET renderer = {old_key} WHERE state = 'done' AND source_blob = {sha}")
            .update()
            .await?;
        let commit = commit.as_str();
        waiting_build_of(&app, &token, commit, Some(&name)).await;
        // One render under the head's key, for head and base both.
        let render = draw_next(&app, 2, 1).await;
        let render = Render::find_or_fail(render).await?;
        assert_eq!(render.renderer, "pdfbox/140dpi/1");
        assert_eq!(render.renderer_update, free, "{case}: free only when just the renderer version changed");
        let (charged, references) = charged(commit).await?;
        let (charged_pages, free_pages) = if free { (0, 2) } else { (2, 0) };
        assert_eq!(charged["rendered_pages"], charged_pages, "{charged}");
        assert_eq!(charged["renderer_update_pages"], free_pages, "{charged}");
        let build_id = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap().id;
        let rows = db::query!("SELECT amount, reference FROM credit_transactions WHERE build_id = {build_id}")
            .select()
            .await?;
        let lines: Vec<(i64, String)> = rows
            .iter()
            .map(|r| {
                let reference = r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default();
                (r.try_get::<i64>("amount").unwrap(), reference)
            })
            .collect();
        let spent: i64 = -lines.iter().map(|(a, _)| a).sum::<i64>();
        let expected =
            app::domain::processing::Usage { snapshot_checks: 1, rendered_pages: charged_pages, ..Default::default() };
        assert_eq!(spent, expected.credits(), "{commit}: {references}");
        let free_line = lines
            .iter()
            .any(|(amount, r)| *amount == 0 && r.contains("2 pages redrawn (renderer update, not charged)"));
        assert_eq!(free_line, free, "{commit}: a 0-credit line for the free pages: {lines:?}");
    }
    Ok(())
}

/// A base whose PDF was never uploaded (its fingerprint was already drawn, so the server skipped the upload) is redrawn
/// after a renderer update from the stored copy an earlier render used, not from the file the store never had; and a
/// redraw that failed on the missing file gets fresh attempts once that copy is found (incident, 6 Dec 2026).
#[laravel::test]
async fn a_base_whose_pdf_was_never_uploaded_is_redrawn_from_a_stored_copy(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "x1", Some("x base")).await;
    draw_next(&app, 1, 1).await;
    let stored = visualci_core::sha256_hex(b"%PDF-1.4 renderer test x base");
    // The baseline names a file with the same content that was never stored, and was drawn by an older renderer.
    let missing = visualci_core::sha256_hex(b"never uploaded");
    db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({missing}, 1, 'application/pdf')")
        .insert()
        .await?;
    db::query!("UPDATE snapshots SET source_blob = {missing} WHERE source_blob = {stored}").update().await?;
    db::query!("UPDATE renders SET renderer = 'pdfbox/140dpi/0' WHERE source_blob = {stored}").update().await?;
    let redraw = async || {
        Render::query()
            .filter(Render::source_fingerprint.eq(stored.as_str()) & Render::renderer.eq("pdfbox/140dpi/1"))
            .first()
            .await
    };
    waiting_build_of(&app, &token, "x2", Some("x2")).await;
    draw_next(&app, 1, 2).await; // the head: its base is redrawn after it
    let base = redraw().await?.expect("the base is queued for a redraw");
    assert_eq!(base.source_blob, stored, "drawn from the stored copy");
    draw_next(&app, 1, 4).await; // the base: drawing it wakes the build waiting on it
    let x2 = Build::query().filter(Build::commit_sha.eq("x2")).first().await?.unwrap();
    assert_eq!(x2.state, "completed", "woken when its base was drawn");
    // A redraw that failed reading the missing file, its attempts used up, is drawn again from the stored copy.
    let id = base.id;
    db::query!(
        "UPDATE renders SET state = 'failed', attempts = 3, source_blob = {missing}, pages = '[]' WHERE id = {id}"
    )
    .update()
    .await?;
    // As the next build's redraw asks for it: from the file its base names (x2, now the baseline, has other content).
    let (id, project) = (base.id, base.project_id.unwrap());
    let base = app::domain::renders::find_or_queue_as(project, &stored, "pdfbox/140dpi/1", &missing, None, true);
    let base = base.await?;
    assert_eq!((base.state.as_str(), base.source_blob.as_str()), ("queued", stored.as_str()));
    assert_eq!(base.attempts, 0, "fresh attempts for the stored copy");
    // Another file the store never had gives no fresh attempts: it would only fail again.
    let gone = visualci_core::sha256_hex(b"also never uploaded");
    db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({gone}, 1, 'application/pdf')").insert().await?;
    db::query!("UPDATE renders SET state = 'failed', attempts = 3, source_blob = {missing} WHERE id = {id}")
        .update()
        .await?;
    db::query!("UPDATE blobs SET deleting = true WHERE sha256 = {stored}").update().await?;
    let render = app::domain::renders::find_or_queue_as(project, &stored, "pdfbox/140dpi/1", &gone, None, true);
    assert_eq!(render.await?.attempts, 3, "no copy stored: its failure stands");
    db::query!("UPDATE blobs SET deleting = false WHERE sha256 = {stored}").update().await?;
    // One that failed on a stored file stays failed when another stored copy turns up: no endless redraws.
    db::query!("UPDATE blobs SET uploaded_at = now() WHERE sha256 = {missing}").update().await?;
    db::query!("UPDATE renders SET source_blob = {stored} WHERE id = {id}").update().await?;
    let render = app::domain::renders::find_or_queue_as(project, &stored, "pdfbox/140dpi/1", &missing, None, true);
    let render = render.await?;
    assert_eq!((render.state.as_str(), render.attempts), ("failed", 3), "its failure stands");
    Ok(())
}
