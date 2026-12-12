//! Change groups (sc-12357): a build's snapshots that changed in exactly the same way are one group, shown once by the
//! build page and by MCP's `get_build`, and reviewed in one action with the group's id.

use app::models::{Organization, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{boxes, snapshot, world};
use crate::mcp_uploads::call;

#[laravel::test]
async fn the_same_change_on_several_snapshots_is_one_group_reviewed_at_once(app: Application) -> laravel::Result<()> {
    Box::pin(grouped(app)).await
}

async fn grouped(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let names = ["web/a", "web/b", "web/c", "web/d", "web/e"];
    let white: Vec<(&str, [u8; 3])> = names.iter().map(|n| (*n, boxes(0))).collect();
    w.build(&app, "m1", "main", &["m0"], &white).await;
    // A blue box on a, b and c; a green one on d; on e, the blue box and the green one.
    let changed =
        [("web/a", boxes(1)), ("web/b", boxes(1)), ("web/c", boxes(1)), ("web/d", boxes(2)), ("web/e", boxes(1 | 2))];
    let build = w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &changed).await;

    let groups = app::domain::change_groups::of_build(build.id).await?;
    assert_eq!(groups.groups.len(), 1, "{groups:?}");
    let group = groups.groups[0].clone();
    assert_eq!(group.names, ["web/a", "web/b", "web/c"], "e has a change of its own beside the blue box");
    assert_eq!(group.unreviewed, 3);

    // The build page: the group once, and its members say which group they're in
    let org = Organization::find_or_fail(w.project.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let admin = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await?;
    fixtures::member(&org, &admin, "admin").await?;
    let base = format!("/api/ui/orgs/{}/projects/{}", org.slug, w.project.slug);
    let page = app.get(format!("{base}/builds/{}", build.number)).acting_as(&admin).await;
    page.assert_ok();
    let page = page.json().clone();
    assert_eq!(page["build"]["change_groups"], json!([{ "id": group.id, "count": 3, "unreviewed": 3 }]));
    let group_of = |name: &str| {
        page["snapshots"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap()["change_group"].clone()
    };
    assert_eq!((group_of("web/a"), group_of("web/c")), (json!(group.id), json!(group.id)));
    assert_eq!((group_of("web/d"), group_of("web/e")), (json!(null), json!(null)));

    // MCP: the group with its first names, each member's id, and what they mean
    let (refused, answer) = call(&app, &w.token, "get_build", json!({ "build": build.number })).await;
    assert!(!refused, "{answer}");
    assert_eq!(
        answer["change_groups"],
        json!([{ "id": group.id, "count": 3, "unreviewed": 3, "snapshots": ["web/a", "web/b", "web/c"] }])
    );
    let listed = answer["snapshots"].as_array().unwrap();
    assert_eq!(listed.iter().filter(|s| s["change_group"] == json!(group.id)).count(), 3);
    assert!(answer["legend"]["change_groups"].as_str().unwrap().contains("`review` and `group`"));

    // A group the build doesn't have is a mistake to say, never an empty review; one target at a time
    let (refused, answer) =
        call(&app, &w.token, "review", json!({ "build": build.number, "action": "approve", "group": "0123456789ab" }))
            .await;
    assert!(refused, "{answer}");
    assert!(answer.to_string().contains("no change group"), "{answer}");
    let both = json!({ "action": "approve", "group": group.id, "only": "changed" });
    let answer = app
        .post(format!("{base}/builds/{}/review", build.number))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(both)
        .await;
    assert_eq!(answer.status().as_u16(), 400, "{}", answer.text());

    // Approving the group approves its three snapshots and nothing else
    let answer = app
        .post(format!("{base}/builds/{}/review", build.number))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve", "group": group.id }))
        .await;
    answer.assert_ok();
    for (name, review) in [("web/a", Some("approved")), ("web/c", Some("approved")), ("web/d", None), ("web/e", None)] {
        assert_eq!(snapshot(&build, name).await?.review.as_deref(), review, "{name}");
    }
    let groups = app::domain::change_groups::of_build(build.id).await?;
    assert_eq!(groups.groups[0].unreviewed, 0, "the group stays, reviewed");

    // Processing worked out every changed page's key
    let id = build.id;
    let unkeyed: Option<i64> = db::query!(
        "SELECT count(*) FROM snapshots s JOIN snapshot_pages p ON p.snapshot_id = s.id AND p.state = 'changed' \
         JOIN diffs d ON d.id = p.diff_id WHERE s.build_id = {id} AND (d.change_key IS NULL OR d.change_key = '')"
    )
    .scalar()
    .await?;
    assert_eq!(unkeyed, Some(0));
    Ok(())
}
