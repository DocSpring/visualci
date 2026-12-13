//! Renders are handed out in turns (9 Dec 2026: a replay of 3 builds × 827 snapshots queued 400 renders, and two
//! renderers clear about 1,000 an hour): organizations take turns, then their projects, then their builds, the one
//! served longest ago first, so a one-page build waits for one render, not the queue.

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

use crate::renderer::{claim, metrics, project_token, waiting_build_of};

/// A build of a project, waiting on its renders (`processing`), as a claim finds builds to take turns.
async fn build(project_id: i64) -> laravel::Result<i64> {
    let id: Option<i64> = db::query!(
        "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state) \
         SELECT gen_random_uuid(), {project_id}, COALESCE(MAX(number), 0) + 1, 'abc', 'main', 'processing' \
         FROM builds WHERE project_id = {project_id} RETURNING id"
    )
    .scalar()
    .await?;
    Ok(id.expect("a build"))
}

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
    let big = [
        queue(docs.id, build(docs.id).await?, 300).await?,
        queue(docs.id, build(docs.id).await?, 300).await?,
        queue(docs.id, build(docs.id).await?, 300).await?,
    ];
    // The builds take turns, not the oldest first.
    let started = std::time::Instant::now();
    let first = claims(&app, 6).await;
    eprintln!("6 claims with 900 queued: {:?}", started.elapsed());
    assert_eq!(first, [big[0][0], big[1][0], big[2][0], big[0][1], big[1][1], big[2][1]]);
    // A one-page build queued after all of them: drawn next.
    let small = queue(docs.id, build(docs.id).await?, 1).await?;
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
    for p in &orgs {
        queued.push(queue(p.id, build(p.id).await?, 20).await?);
    }
    let a_org = app::models::Project::find_or_fail(orgs[0].id).await?.organization_id;
    let mut a_more = Vec::new();
    for slug in ["web", "api"] {
        let org = app::models::Organization::find_or_fail(a_org).await?;
        let p = fixtures::project(&org, slug).await?;
        a_more.push(queue(p.id, build(p.id).await?, 20).await?);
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
    let late = queue(late.id, build(late.id).await?, 3).await?;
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

/// Three renderers asking at once, two organizations waiting: each claim sees the turns of the ones before it, so both
/// organizations are served in the first three claims, never one organization three times.
#[laravel::test]
async fn renderers_asking_at_once_are_served_in_turn(_app: Application) -> laravel::Result<()> {
    let a = fixtures::project(&fixtures::organization("a").await?, "docs").await?;
    let b = fixtures::project(&fixtures::organization("b").await?, "docs").await?;
    let (from_a, from_b) = (queue(a.id, build(a.id).await?, 10).await?, queue(b.id, build(b.id).await?, 10).await?);
    let claim = || app::domain::renders::claim("1", false, false);
    let (x, y, z) = tokio::join!(claim(), claim(), claim());
    let ids: Vec<i64> = [x?, y?, z?].into_iter().map(|c| c.expect("a render").0.id).collect();
    assert!(ids.iter().any(|id| from_a.contains(id)) && ids.iter().any(|id| from_b.contains(id)), "{ids:?}");
    let distinct: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(distinct.len(), 3, "each render claimed once: {ids:?}");
    Ok(())
}

/// A claim that fails while recording its turn takes nothing: the render stays queued with its attempt unspent, so no
/// renderer waits out a claim it never got a token for.
#[laravel::test]
async fn a_claim_that_cant_record_its_turn_takes_nothing(_app: Application) -> laravel::Result<()> {
    let docs = fixtures::project(&fixtures::organization("acme").await?, "docs").await?;
    let queued = queue(docs.id, build(docs.id).await?, 1).await?;
    db::query!(
        "CREATE FUNCTION refuse_turn() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'turns refused'; END $$; \
         CREATE TRIGGER refuse_turn BEFORE INSERT ON render_turns FOR EACH ROW EXECUTE FUNCTION refuse_turn()"
    )
    .unprepared()
    .await?;
    assert!(app::domain::renders::claim("1", false, false).await.is_err(), "the claim fails");
    let id = queued[0];
    let (state, attempts): (String, i32) = {
        let r = app::models::Render::find_or_fail(id).await?;
        (r.state, r.attempts)
    };
    assert_eq!((state.as_str(), attempts), ("queued", 0), "the render is as it was");
    db::query!("DROP TRIGGER refuse_turn ON render_turns").unprepared().await?;
    let (render, _) = app::domain::renders::claim("1", false, false).await?.expect("claimed now");
    assert_eq!((render.id, render.attempts), (id, 1));
    Ok(())
}

/// Each claim is timed and its organization counted, on the renderers' metrics: the alert on slow claims reads the
/// histogram, and the counts by organization show them taking turns.
#[laravel::test]
async fn claims_are_timed_and_counted_by_organization(app: Application) -> laravel::Result<()> {
    let a = fixtures::project(&fixtures::organization("a").await?, "docs").await?;
    let b = fixtures::project(&fixtures::organization("b").await?, "docs").await?;
    queue(a.id, build(a.id).await?, 2).await?;
    queue(b.id, build(b.id).await?, 2).await?;
    claims(&app, 2).await;
    let text = metrics(&app).await;
    for project in [&a, &b] {
        let org = project.organization_id;
        assert!(text.contains(&format!("visualci_render_claims_total{{organization=\"{org}\"}}")), "{text}");
    }
    assert!(text.contains("# TYPE visualci_render_claim_seconds histogram"), "{text}");
    assert!(text.contains("visualci_render_claim_seconds_bucket{le=\"+Inf\"}"), "{text}");
    Ok(())
}
