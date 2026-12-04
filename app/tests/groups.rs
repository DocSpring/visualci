//! A build reads a group only from an earlier build of its own project (`groups::holders`). Retention and the demo
//! reset delete one project's builds and group rows together, which is safe only because no other project reads them.

use std::collections::BTreeMap;

use app::domain::build_settings::BuildSettings;
use app::domain::builds::{self, CreateParams};
use app::domain::groups::{self, Candidate};
use app::domain::snapshots::{self, SnapshotParams};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_group_is_read_only_from_a_build_of_its_own_project(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let mine = fixtures::project(&org, "docs").await?;
    let theirs = fixtures::project(&org, "other").await?;
    let params: CreateParams =
        serde_json::from_value(serde_json::json!({ "commit": "a".repeat(40), "branch": "main" }))?;
    let holder = builds::create(&mine, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    let snapshot: SnapshotParams = serde_json::from_value(serde_json::json!({
        "name": "suite/home", "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
        "content_type": "text/plain",
    }))?;
    let settings = BuildSettings::new(&mine, &holder).expect("the stored config validates");
    let row = snapshots::register(&holder, &settings, "1", &snapshot).await?.expect("registered").snapshot;
    let id = row.id;
    db::query!("UPDATE snapshots SET state = 'unchanged' WHERE id = {id}").update().await?;

    let candidates: BTreeMap<String, Candidate> =
        [(row.group_key.clone(), Candidate { base_ids: vec![row.id], hash: "h".into() })].into_iter().collect();
    let found = groups::holders(mine.id, &candidates).await?;
    assert_eq!(found.get(&row.group_key), Some(&holder.id), "its own project's build holds it");
    let found = groups::holders(theirs.id, &candidates).await?;
    assert!(found.is_empty(), "another project's build never holds a group: {found:?}");
    Ok(())
}
