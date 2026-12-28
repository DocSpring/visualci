//! A build compared before its tolerance applied, settled again (`app::domain::retolerate`): its changed pages that
//! today's tolerance allows become within it, and a build left with nothing to review concludes unchanged.

use super::*;
use app::domain::retolerate;

#[laravel::test]
async fn a_build_compared_before_the_default_tolerance_settles_again(app: Application) -> laravel::Result<()> {
    Box::pin(settle_again(app)).await
}

/// The rows a comparison left before the 4 px default: the speck's page a change.
async fn as_compared_before(number: i32) -> laravel::Result<()> {
    let id = snapshot(number, "speck").await?.id;
    db::query!("UPDATE snapshot_pages SET state = 'changed' WHERE snapshot_id = {id}").update().await?;
    db::query!("UPDATE snapshots SET state = 'changed' WHERE id = {id}").update().await?;
    Ok(())
}

async fn build(number: i32) -> laravel::Result<Build> {
    Ok(Build::query().filter(Build::number.eq(number)).first().await?.expect("the build"))
}

async fn settle_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, project, token) = project_with_token().await?;
    let none = json!({});
    app::domain::boxed(|| async { run(&app, &token, "c1", &none, &[("speck", png(&[])), ("five", png(&[]))]).await })
        .await;
    // Build 2: the speck and a real change. Build 3: the speck alone.
    let five: Vec<(u32, u32)> = (0..5).map(|i| (i, i)).collect();
    app::domain::boxed(|| async {
        run(&app, &token, "c2", &none, &[("speck", png(&[(9, 9)])), ("five", png(&five))]).await
    })
    .await;
    let third = app::domain::boxed(|| async {
        run(&app, &token, "c3", &none, &[("speck", png(&[(9, 9)])), ("five", png(&[]))]).await
    })
    .await;
    assert_eq!(third["review_state"], "auto_approved", "{third}");
    as_compared_before(2).await?;
    as_compared_before(3).await?;
    let id = build(3).await?.id;
    db::query!("UPDATE builds SET conclusion = 'changes', review_state = 'pending' WHERE id = {id}").update().await?;

    // The pending builds, oldest first, a page at a time: a batch goes on past the builds it checked.
    let (two, three) = (build(2).await?.id, build(3).await?.id);
    assert_eq!(retolerate::pending(None, 0, 1).await?, [two]);
    assert_eq!(retolerate::pending(None, two, 1).await?, [three]);
    assert_eq!(retolerate::pending(Some(project.id), three, 1).await?, Vec::<i64>::new());

    // A dry run counts the page and changes nothing.
    let dry = app::domain::boxed(|| async { retolerate::apply(&project, build(2).await?, true).await })
        .await?
        .expect("build 2 waits for a review");
    assert_eq!((dry.pages, dry.snapshots.clone()), (1, vec!["speck".to_string()]), "{dry:?}");
    assert_eq!(page_states(&snapshot(2, "speck").await?).await?, ["changed"]);

    // Build 2: the speck is within tolerance and unchanged; the real change still waits for its review.
    let two = app::domain::boxed(|| async { retolerate::apply(&project, build(2).await?, false).await })
        .await?
        .expect("build 2 waits for a review");
    assert_eq!((two.pages, two.conclusion.as_deref(), two.review_state.as_str()), (1, Some("changes"), "pending"));
    let speck = snapshot(2, "speck").await?;
    assert_eq!((speck.state.as_str(), page_states(&speck).await?), ("unchanged", vec!["within_tolerance".to_string()]));
    assert_eq!(snapshot(2, "five").await?.state, "changed");

    // All or nothing: a write that fails part-way (here the build's recount) leaves every row as it was.
    db::query!("ALTER TABLE builds ADD CONSTRAINT refuse_for_test CHECK (conclusion <> 'unchanged') NOT VALID")
        .statement()
        .await?;
    assert!(
        app::domain::boxed(|| async { retolerate::apply(&project, build(3).await?, false).await }).await.is_err(),
        "the recount is refused"
    );
    let speck = snapshot(3, "speck").await?;
    assert_eq!((speck.state.as_str(), page_states(&speck).await?), ("changed", vec!["changed".to_string()]));
    assert_eq!(build(3).await?.review_state, "pending");
    db::query!("ALTER TABLE builds DROP CONSTRAINT refuse_for_test").statement().await?;

    // Build 3: nothing is left to review.
    let three = app::domain::boxed(|| async { retolerate::apply(&project, build(3).await?, false).await })
        .await?
        .expect("build 3 waits for a review");
    assert_eq!(
        (three.pages, three.conclusion.as_deref(), three.review_state.as_str()),
        (1, Some("unchanged"), "auto_approved")
    );
    let stats = build(3).await?.stats;
    assert_eq!(stats["changed"], 0, "{stats}");

    // A build no longer waiting for a review is left as it is.
    let again = app::domain::boxed(|| async { retolerate::apply(&project, build(3).await?, false).await }).await?;
    assert!(again.is_err_and(|why| why.ends_with("auto approved, not waiting for a review")), "settled once");
    Ok(())
}
