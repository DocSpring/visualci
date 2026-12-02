//! GitHub's webhook (`/webhooks/github`): signed deliveries keep projects' installations in step with the app, a
//! merged pull request records its approvals on the base branch, membership events recheck the people they name, and a
//! repository made private makes its projects private at once.

use hmac::{Hmac, Mac};
use loco_rs::testing::prelude::*;
use serial_test::serial;
use sha2::Sha256;
use visualci_server::{
    app::App,
    models::{_entities::users, builds, organizations, projects},
};

async fn send(request: &axum_test::TestServer, event: &str, body: serde_json::Value) -> axum_test::TestResponse {
    let body = body.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"github_webhook_test").unwrap();
    mac.update(body.as_bytes());
    request
        .post("/webhooks/github")
        .add_header("x-github-event", event)
        .add_header("x-hub-signature-256", format!("sha256={}", hex::encode(mac.finalize().into_bytes())))
        .add_header("content-type", "application/json")
        .text(body)
        .await
}

async fn linked_project(ctx: &loco_rs::prelude::AppContext) -> projects::Model {
    use loco_rs::prelude::*;
    let user = users::ActiveModel {
        pid: Set(Uuid::new_v4()),
        email: Set(format!("{}@example.com", Uuid::new_v4())),
        password: Set(String::new()),
        api_key: Set(format!("lo-{}", Uuid::new_v4())),
        name: Set("owner".to_string()),
        ..Default::default()
    }
    .insert(&ctx.db)
    .await
    .unwrap();
    let slug = format!("org-{}", &Uuid::new_v4().to_string()[..8]);
    let org = organizations::Model::create_with_admin(&ctx.db, &slug, "Org", user.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "web", "Web").await.unwrap();
    let mut a = project.into_active_model();
    a.forge = Set(Some("github".to_string()));
    a.repository_url = Set(Some(format!("https://github.com/Acme/{slug}")));
    a.forge_installation = Set(Some("5".to_string()));
    a.update(&ctx.db).await.unwrap()
}

async fn installation_of(ctx: &loco_rs::prelude::AppContext, id: i64) -> Option<String> {
    projects::Model::find_by_id(&ctx.db, id).await.unwrap().forge_installation
}

fn full_name(p: &projects::Model) -> String {
    p.repository_url.clone().unwrap().trim_start_matches("https://github.com/").to_string()
}

#[tokio::test]
#[serial]
async fn rejects_unsigned_deliveries() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .post("/webhooks/github")
            .add_header("x-github-event", "ping")
            .add_header("x-hub-signature-256", "sha256=00")
            .text("{}")
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn projects_follow_the_apps_installation_on_their_repository() {
    request::<App, _, _>(|request, ctx| async move {
        let p = linked_project(&ctx).await;
        let repo = serde_json::json!([{ "full_name": full_name(&p).to_lowercase() }]);

        // Removed from another installation: nothing changes.
        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "removed", "installation": { "id": 9 }, "repositories_removed": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, Some("5".to_string()));

        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "removed", "installation": { "id": 5 }, "repositories_removed": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, None);

        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "added", "installation": { "id": 7 }, "repositories_added": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, Some("7".to_string()));

        send(
            &request,
            "installation",
            serde_json::json!({
                "action": "deleted", "installation": { "id": 7 }, "repositories": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, None);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_merged_pull_request_is_recorded_and_a_closed_one_ignored() {
    request::<App, _, _>(|request, ctx| async move {
        let p = linked_project(&ctx).await;
        let pr = |merged: bool| {
            serde_json::json!({
                "action": "closed",
                "repository": { "full_name": full_name(&p) },
                "pull_request": {
                    "merged": merged, "merge_commit_sha": "abc123",
                    "head": { "ref": "feature" }, "base": { "ref": "main" },
                },
            })
        };
        let merged = send(&request, "pull_request", pr(true)).await;
        assert_eq!(merged.status_code(), 200);
        assert_eq!(merged.json::<serde_json::Value>()["recorded"], 0, "nothing approved on the branch yet");
        let closed = send(&request, "pull_request", pr(false)).await;
        assert_eq!(closed.json::<serde_json::Value>()["closed"], 0, "no builds waiting on the branch");
    })
    .await;
}

/// A build of `branch` waiting for review.
async fn waiting_build(ctx: &loco_rs::prelude::AppContext, project: &projects::Model, branch: &str) -> i64 {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let params: builds::CreateParams =
        serde_json::from_value(serde_json::json!({ "commit": "abc123", "branch": branch })).unwrap();
    let build = builds::Model::create(&ctx.db, project, &params).await.unwrap();
    ctx.db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE builds SET state = 'completed', conclusion = 'changes', review_state = 'pending' WHERE id = $1",
            [build.id.into()],
        ))
        .await
        .unwrap();
    build.id
}

async fn review_state(ctx: &loco_rs::prelude::AppContext, id: i64) -> (String, Vec<String>) {
    let b = builds::Model::find_by_id(&ctx.db, id).await.unwrap();
    (b.review_state, serde_json::from_value(b.warnings).unwrap())
}

#[tokio::test]
#[serial]
async fn a_closed_pull_request_or_deleted_branch_stops_its_builds_waiting() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter, Set};
        // Linked to the repository, without an installation: the builds' checks have nowhere to go here (they'd ask
        // GitHub).
        let p = linked_project(&ctx).await;
        let mut a = p.into_active_model();
        a.forge_installation = Set(None);
        let p = a.update(&ctx.db).await.unwrap();
        let pr = |action: &str| {
            serde_json::json!({
                "action": action,
                "repository": { "full_name": full_name(&p) },
                "pull_request": { "merged": false, "head": { "ref": "feature" }, "base": { "ref": "main" } },
            })
        };
        let older = waiting_build(&ctx, &p, "feature").await;
        let newer = waiting_build(&ctx, &p, "feature").await;
        let other = waiting_build(&ctx, &p, "other").await;

        // Closed without merging: the branch's waiting builds stop waiting, and say why; another branch's don't.
        let r = send(&request, "pull_request", pr("closed")).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert_eq!(r.json::<serde_json::Value>()["closed"], 2);
        for id in [older, newer] {
            let (state, warnings) = review_state(&ctx, id).await;
            assert_eq!(state, "closed");
            assert_eq!(warnings, [builds::CLOSED_PULL_REQUEST]);
        }
        assert_eq!(review_state(&ctx, other).await.0, "pending");
        let waiting = builds::Entity::find()
            .filter(builds::builds::Column::ProjectId.eq(p.id))
            .filter(builds::builds::Column::ReviewState.eq("pending"))
            .count(&ctx.db)
            .await
            .unwrap();
        assert_eq!(waiting, 1, "only the other branch's build still waits");

        // Reopened: the newest waits again, without the note; the older stays closed (the newest covers it).
        let r = send(&request, "pull_request", pr("reopened")).await;
        assert_eq!(r.json::<serde_json::Value>()["reopened"], 1);
        assert_eq!(review_state(&ctx, newer).await, ("pending".to_string(), vec![]));
        assert_eq!(review_state(&ctx, older).await.0, "closed");

        // The branch deleted (GitHub sends `delete`, and a `push` with deleted: true).
        let repo = serde_json::json!({ "full_name": full_name(&p) });
        let r =
            send(&request, "delete", serde_json::json!({ "ref": "feature", "ref_type": "branch", "repository": repo }))
                .await;
        assert_eq!(r.json::<serde_json::Value>()["closed"], 1);
        assert_eq!(
            review_state(&ctx, newer).await,
            ("closed".to_string(), vec![builds::CLOSED_BRANCH_DELETED.to_string()])
        );
        let r = send(
            &request,
            "push",
            serde_json::json!({ "ref": "refs/heads/other", "deleted": true, "repository": repo }),
        )
        .await;
        assert_eq!(r.json::<serde_json::Value>()["closed"], 1);
        assert_eq!(review_state(&ctx, other).await.0, "closed");

        // Its check: neutral, closed without review.
        let project = projects::Model::find_by_id(&ctx.db, p.id).await.unwrap();
        let build = builds::Model::find_by_id(&ctx.db, other).await.unwrap();
        let (status, conclusion, title) = visualci_server::workers::forge_check::check_state(&build, &project, None);
        assert_eq!(
            (status.as_str(), conclusion.as_deref(), title.as_str()),
            ("completed", Some("neutral"), "Closed without review")
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn membership_events_recheck_the_people_they_name_and_other_forges_404() {
    request::<App, _, _>(|request, _ctx| async move {
        // Nobody with this GitHub identity has signed in: nothing to recheck.
        let r = send(&request, "member", serde_json::json!({ "action": "removed", "member": { "id": 424242 } })).await;
        assert_eq!(r.status_code(), 200);
        assert_eq!(r.json::<serde_json::Value>()["rechecking"], 0);
        let r = send(&request, "push", serde_json::json!({})).await;
        assert_eq!(r.json::<serde_json::Value>()["ignored"], true);
        let r = request.post("/webhooks/bitbucket").text("{}").await;
        assert_eq!(r.status_code(), 404);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_repository_made_private_makes_its_projects_private() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let project = linked_project(&ctx).await;
        let mut a = project.into_active_model();
        a.public = Set(true);
        a.repository_public = Set(true);
        a.open_source = Set(true);
        let project = a.update(&ctx.db).await.unwrap();
        let body = serde_json::json!({
            "action": "privatized",
            "installation": { "id": 5 },
            "repository": { "full_name": full_name(&project), "private": true },
        });
        let res = send(&request, "repository", body).await;
        assert_eq!(res.status_code(), 200, "{}", res.text());
        let after = projects::Model::find_by_id(&ctx.db, project.id).await.unwrap();
        assert!(!after.public && !after.repository_public && !after.open_source);
        assert_eq!(
            after.notice.as_deref(),
            Some("The repository for web is private now, so its builds are no longer public.")
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_daily_branch_check_skips_projects_it_cannot_ask() {
    request::<App, _, _>(|_request, ctx| async move {
        use sea_orm::{ActiveModelTrait, ConnectionTrait, DbBackend, IntoActiveModel, Set, Statement};
        // No installation: the forge can't be asked, so the branch is neither closed nor marked checked.
        let p = linked_project(&ctx).await;
        let mut a = p.into_active_model();
        a.forge_installation = Set(None);
        let p = a.update(&ctx.db).await.unwrap();
        let id = waiting_build(&ctx, &p, "gone").await;
        assert_eq!(visualci_server::workers::close_deleted_branches(&ctx, 10).await.unwrap(), 0);
        assert_eq!(review_state(&ctx, id).await.0, "pending");
        let checked = ctx
            .db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT count(*) AS n FROM branch_checks WHERE project_id = $1",
                [p.id.into()],
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get::<i64>("", "n")
            .unwrap();
        assert_eq!(checked, 0, "asked again on the next run");
    })
    .await;
}
