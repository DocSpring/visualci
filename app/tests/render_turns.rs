//! Renders are handed out in turns (9 Dec 2026: a replay of 3 builds × 827 snapshots queued 400 renders, and two
//! renderers clear about 1,000 an hour): organizations take turns, then their projects, then their builds, the one
//! served longest ago first, so a one-page build waits for one render, not the queue.

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

use crate::renderer::{claim, project_token, waiting_build_of};

/// `n` renders queued for build `build_id` of a project.
async fn queue(project_id: i64, build_id: i64, n: usize) -> laravel::Result<Vec<i64>> {
    let mut ids = Vec::new();
    for i in 0..n {
        let fingerprint = visualci_core::sha256_hex(format!("{project_id}/{build_id}/{i}").as_bytes());
        db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({fingerprint}, 1, 'application/pdf')")
            .insert()
            .await?;
        let id: Option<i64> = db::query!(
            "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, made_by_build_id) \
             VALUES ({project_id}, {fingerprint}, 'pdfbox/140/1', {fingerprint}, {build_id}) RETURNING id"
        )
        .scalar()
        .await?;
        ids.push(id.expect("a render"));
    }
    Ok(ids)
}

/// Claim `n` renders: their ids, in order.
async fn claims(app: &Application, n: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    for _ in 0..n {
        ids.push(claim(app).await.0);
    }
    ids
}

#[laravel::test]
async fn a_one_page_build_behind_three_big_ones_is_drawn_next(app: Application) -> laravel::Result<()> {
    let docs = fixtures::project(&fixtures::organization("acme").await?, "docs").await?;
    // The replay: three big builds of one project, queued one after another.
    let big = [queue(docs.id, 1, 300).await?, queue(docs.id, 2, 300).await?, queue(docs.id, 3, 300).await?];
    // The builds take turns, not the oldest first.
    let started = std::time::Instant::now();
    let first = claims(&app, 6).await;
    eprintln!("6 claims with 900 queued: {:?}", started.elapsed());
    assert_eq!(first, [big[0][0], big[1][0], big[2][0], big[0][1], big[1][1], big[2][1]]);
    // A one-page build queued after all of them: drawn next.
    let small = queue(docs.id, 4, 1).await?;
    assert_eq!(claims(&app, 1).await, small);
    // Then the big builds go on in turn.
    assert_eq!(claims(&app, 3).await, [big[0][2], big[1][2], big[2][2]]);
    Ok(())
}

#[laravel::test]
async fn organizations_take_turns_however_many_projects_they_have(app: Application) -> laravel::Result<()> {
    // Five organizations, more than the renderers, each with renders waiting; one has three projects.
    let mut orgs = Vec::new();
    for name in ["a", "b", "c", "d", "e"] {
        orgs.push(fixtures::project(&fixtures::organization(name).await?, "docs").await?);
    }
    let mut queued = Vec::new();
    for (i, p) in orgs.iter().enumerate() {
        queued.push(queue(p.id, 10 + i64::try_from(i).unwrap(), 20).await?);
    }
    let a_org = app::models::Project::find_or_fail(orgs[0].id).await?.organization_id;
    let mut a_more = Vec::new();
    for (i, slug) in ["web", "api"].iter().enumerate() {
        let org = app::models::Organization::find_or_fail(a_org).await?;
        let p = fixtures::project(&org, slug).await?;
        a_more.push(queue(p.id, 20 + i64::try_from(i).unwrap(), 20).await?);
    }
    // Every organization once before any twice, in order of their oldest render.
    let round: Vec<i64> = queued.iter().map(|q| q[0]).collect();
    assert_eq!(claims(&app, 5).await, round);
    // In its second turn, a's next project, not its first again.
    assert_eq!(claims(&app, 1).await, [a_more[0][0]]);
    let round: Vec<i64> = queued[1..].iter().map(|q| q[1]).collect();
    assert_eq!(claims(&app, 4).await, round);
    assert_eq!(claims(&app, 1).await, [a_more[1][0]]);
    // An organization that arrives now goes next.
    let late = fixtures::project(&fixtures::organization("late").await?, "docs").await?;
    let late = queue(late.id, 30, 3).await?;
    assert_eq!(claims(&app, 1).await, [late[0]]);
    Ok(())
}

#[laravel::test]
async fn a_render_a_small_build_shares_with_a_big_one_takes_the_small_ones_turn(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // A big build: its own PDF, then 50 more renders, then a PDF the small build will send too.
    waiting_build_of(&app, &token, "c1", Some("first")).await;
    let (big, project_id): (i64, i64) = {
        let row = db::query!("SELECT id, project_id FROM builds ORDER BY id DESC LIMIT 1").select_one().await?.unwrap();
        (row.try_get("id")?, row.try_get("project_id")?)
    };
    queue(project_id, big, 50).await?;
    let pdf = b"%PDF-1.4 renderer test shared";
    let sha = visualci_core::sha256_hex(pdf);
    db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({sha}, 1, 'application/pdf')").insert().await?;
    // Keyed as the builds key it: the big build's own render's renderer.
    let renderer: Option<String> =
        db::query!("SELECT renderer FROM renders WHERE made_by_build_id = {big} ORDER BY id LIMIT 1").scalar().await?;
    let shared: Option<i64> = db::query!(
        "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, made_by_build_id) \
         VALUES ({project_id}, {sha}, {renderer}, {sha}, {big}) RETURNING id"
    )
    .scalar()
    .await?;
    // The big build has been served.
    claims(&app, 2).await;
    // The small build sends the same PDF: it waits on the big build's render, and that is drawn next.
    waiting_build_of(&app, &token, "c2", Some("shared")).await;
    let shares: Option<i64> = db::query!("SELECT COUNT(*) FROM snapshots WHERE render_id = {shared}").scalar().await?;
    assert_eq!(shares, Some(1), "the small build waits on the big build's render");
    assert_eq!(claims(&app, 1).await, [shared.unwrap()]);
    Ok(())
}
