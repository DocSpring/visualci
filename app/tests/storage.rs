//! The domain schema (docs/design-storage.md): a build reads the groups it doesn't hold from an earlier build.

use app::models::{Build, EffectiveSnapshot, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn build(project_id: i64, number: i32, base: Option<i64>) -> laravel::Result<Build> {
    create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project_id,
        number: number,
        commit_sha: format!("c{number}"),
        branch: "main",
        base_build_id: base,
    })
    .await
}

async fn snapshot(build_id: i64, group: &str, name: &str, state: &str) -> laravel::Result<Snapshot> {
    create!(Snapshot {
        pid: laravel::str::uuid7(),
        build_id: build_id,
        group_key: group,
        name: name,
        kind: "image",
        source_fingerprint: format!("fp-{name}"),
        state: state,
    })
    .await
}

#[laravel::test]
async fn a_build_reads_a_sourced_group_from_the_build_that_holds_it(_app: Application) -> laravel::Result<()> {
    let project = fixtures::project(&fixtures::organization("acme").await?, "docs").await?;
    let first = build(project.id, 1, None).await?;
    snapshot(first.id, "a", "a/x/1.png", "added").await?;
    snapshot(first.id, "a", "a/x/2.png", "added").await?;
    snapshot(first.id, "b", "b/x/1.png", "added").await?;
    let second = build(project.id, 2, Some(first.id)).await?;
    snapshot(second.id, "b", "b/x/1.png", "changed").await?;
    let (id, holder) = (second.id, first.id);
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) VALUES ({id}, 'a', 'h', 2, {holder})"
    )
    .insert()
    .await?;

    let seen: Vec<(String, String, bool)> = EffectiveSnapshot::query()
        .filter(EffectiveSnapshot::build_id.eq(second.id))
        .order_by(EffectiveSnapshot::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|s| (s.name, s.state, s.sourced))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("a/x/1.png".into(), "unchanged".into(), true),
            ("a/x/2.png".into(), "unchanged".into(), true),
            ("b/x/1.png".into(), "changed".into(), false),
        ]
    );
    // The holder's own rows are as they were.
    let held = EffectiveSnapshot::query().filter(EffectiveSnapshot::build_id.eq(first.id)).count().await?;
    assert_eq!(held, 3);
    Ok(())
}

#[laravel::test]
async fn page_text_is_stored_compressed_once(_app: Application) -> laravel::Result<()> {
    let compression: Option<String> = db::query!(
        "SELECT attcompression::text FROM pg_attribute WHERE attrelid = 'texts'::regclass AND attname = 'body'"
    )
    .scalar()
    .await?;
    assert_eq!(compression.as_deref(), Some("l"), "lz4");
    Ok(())
}
