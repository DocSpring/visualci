//! Renders are handed out in turns (9 Dec 2026: a replay of 3 builds × 827 snapshots queued 400 renders, and two
//! renderers clear about 1,000 an hour): organizations take turns, then their projects, then their builds, so a
//! one-page build waits for one render, not the queue.

use app::models::Render;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

use crate::renderer::claim;

/// `n` renders queued for a build of a project, the first `rendering` of them being drawn now.
async fn queue(project_id: i64, build_id: i64, n: usize, rendering: usize) -> laravel::Result<Vec<i64>> {
    let mut ids = Vec::new();
    for i in 0..n {
        let fingerprint = visualci_core::sha256_hex(format!("{project_id}/{build_id}/{i}").as_bytes());
        db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({fingerprint}, 1, 'application/pdf')")
            .insert()
            .await?;
        let state = if i < rendering { "rendering" } else { "queued" };
        let row = db::query!(
            "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, made_by_build_id, state, \
               claimed_at) \
             VALUES ({project_id}, {fingerprint}, 'pdfbox/140/1', {fingerprint}, {build_id}, {state}, \
               CASE WHEN {state} = 'rendering' THEN now() END) RETURNING id"
        )
        .select_one()
        .await?
        .expect("a render");
        ids.push(row.try_get::<i64>("id")?);
    }
    Ok(ids)
}

#[laravel::test]
async fn a_one_page_build_behind_a_big_one_is_drawn_next(app: Application) -> laravel::Result<()> {
    let acme = fixtures::organization("acme").await?;
    let (docs, web) = (fixtures::project(&acme, "docs").await?, fixtures::project(&acme, "web").await?);
    let other = fixtures::project(&fixtures::organization("globex").await?, "site").await?;

    // A replay's big build: 400 renders, two of them being drawn (both renderers busy).
    let big = queue(docs.id, 1, 400, 2).await?;
    // A one-page build of the same project, queued after all of it: drawn next.
    let small = queue(docs.id, 2, 1, 0).await?;
    let started = std::time::Instant::now();
    let (id, _) = claim(&app).await;
    let took = started.elapsed();
    assert_eq!(id, small[0], "the one-page build's render is next, not the big build's oldest ({})", big[2]);
    eprintln!("claim with 400 queued: {took:?}");

    // Now acme has three being drawn. Another organization's render goes before acme's other project's, though
    // that was queued first: organizations take turns, not projects.
    let acme_web = queue(web.id, 3, 1, 0).await?;
    let globex = queue(other.id, 4, 1, 0).await?;
    assert_eq!(claim(&app).await.0, globex[0]);
    // Then acme's other project, ahead of the big build: projects take turns within an organization.
    assert_eq!(claim(&app).await.0, acme_web[0]);
    // And with nothing else waiting, the big build goes on in order.
    assert_eq!(claim(&app).await.0, big[2]);
    let state = Render::find_or_fail(big[3]).await?.state;
    assert_eq!(state, "queued");
    Ok(())
}
