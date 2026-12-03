//! The web app's JSON API for projects, builds, snapshots, reviews and comments (`/api/ui/...`): today's answers and
//! rules, ported from server/tests/requests (demo.rs, public_projects.rs, access.rs): who may see a project, who may
//! change or review it, and what someone outside a public project sees.

use app::domain::demo;
use app::models::{Build, Organization, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn person(name: &str) -> laravel::Result<User> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

/// The demo, rebuilt: a public project with four builds, one waiting for review.
async fn demo_world() -> laravel::Result<(Project, User, Build)> {
    let store = fixtures::blob_store().await?;
    Box::pin(demo::reset(&store, "1")).await?;
    let org = Organization::query().filter(Organization::slug.eq(demo::ORG)).first().await?.unwrap();
    let project = Project::query()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(demo::PROJECT))
        .first()
        .await?
        .unwrap();
    let owner = User::query().filter(User::email.eq(demo::OWNER_EMAIL)).first().await?.unwrap();
    let pending = Build::query()
        .filter(Build::project_id.eq(project.id) & Build::review_state.eq("pending"))
        .first()
        .await?
        .expect("a build waiting for review");
    Ok((project, owner, pending))
}

#[laravel::test]
async fn anyone_reads_the_demo_and_nobody_outside_changes_it(app: Application) -> laravel::Result<()> {
    Box::pin(reads_the_demo(app)).await
}

async fn reads_the_demo(app: Application) -> laravel::Result<()> {
    let (_, _, pending) = demo_world().await?;
    let base = "/api/ui/orgs/visualci/projects/demo";

    // Signed out: the project and a build, read-only, with no tokens.
    let project = app.get(base).await;
    project.assert_ok();
    let project = project.json().clone();
    assert_eq!(project["member"], false);
    assert_eq!(project["role"], "read");
    assert_eq!(project["tokens"], json!([]));
    let build = app.get(format!("{base}/builds/{}", pending.number)).await;
    build.assert_ok();
    let build = build.json().clone();
    assert_eq!(build["can_review"], false);
    assert!(!build["snapshots"].as_array().unwrap().is_empty());
    // A snapshot's page, read-only too.
    let pid = build["snapshots"][0]["id"].as_str().unwrap().to_string();
    let snapshot = app.get(format!("{base}/builds/{}/snapshots/{pid}", pending.number)).await;
    snapshot.assert_ok();
    assert_eq!(snapshot.json()["can_review"], false);

    // Signed out, a review is a 401; signed in but not a member, it's refused, and the build still waits.
    let review = json!({ "action": "approve" });
    app.post(format!("{base}/builds/{}/review", pending.number))
        .header("sec-fetch-site", "same-origin")
        .json(review.clone())
        .await
        .assert_status(401);
    let outsider = person("Outsider").await?;
    let refused = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&outsider)
        .header("sec-fetch-site", "same-origin")
        .json(review)
        .await;
    assert!(refused.status().is_client_error(), "{}", refused.status());
    assert_eq!(Build::find_or_fail(pending.id).await?.review_state, "pending");

    // A private project stays invisible to outsiders, signed in or not.
    let theirs = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    fixtures::project(&theirs, "default").await?;
    let private = format!("/api/ui/orgs/{}/projects/default", theirs.slug);
    app.get(&private).await.assert_status(404);
    let r = app.get(&private).acting_as(&outsider).await;
    r.assert_status(404);
    assert_eq!(r.json(), json!({ "error": "not_found", "description": "Resource was not found" }));
    Ok(())
}

#[laravel::test]
async fn an_admin_makes_a_project_public_and_outsiders_only_read_it(app: Application) -> laravel::Result<()> {
    Box::pin(makes_public(app)).await
}

async fn makes_public(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let owner = person("Owner").await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    fixtures::member(&org, &owner, "admin").await?;
    let project = fixtures::project(&org, "default").await?;

    // A pull request's build that carries who ran it and on which machine, as a local run does.
    let params: app::domain::builds::CreateParams = serde_json::from_value(json!({
        "commit": "abc", "branch": "feature", "pr_number": 5, "parent_commits": [], "mode": "ci",
        "environment_info": { "user": "ada", "machine": "ada-laptop", "dirty": false },
    }))
    .unwrap();
    let build =
        app::domain::builds::create(&project, &params, None).await.map_err(|_| laravel::Error::msg("create"))?;
    let build =
        app::domain::builds::finalize_shard(build, None, true).await.map_err(|_| laravel::Error::msg("finalize"))?;
    let id = build.id;
    let store = app::storage::BlobStore::current().await?;
    Box::pin(db::transaction(async |_| {
        app::domain::processing::lock(id).await?;
        app::domain::processing::process(Build::find_or_fail(id).await?, &store, "1").await
    }))
    .await?;
    let number = build.number;

    let base = format!("/api/ui/orgs/{}/projects/default", org.slug);
    app.get(&base).await.assert_status(404);

    // Only an admin can make it public, and an outsider can't.
    let outsider = person("Outsider").await?;
    let public = json!({ "public": true });
    let refused =
        app.patch(&base).acting_as(&outsider).header("sec-fetch-site", "same-origin").json(public.clone()).await;
    assert!(refused.status().is_client_error(), "{}", refused.status());
    // Nor a project without a public repository (sc-8619).
    let unlinked =
        app.patch(&base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(public.clone()).await;
    unlinked.assert_status(400);
    assert_eq!(unlinked.json()["error"], "Bad Request");
    let pid = project.id;
    db::query!(
        "UPDATE projects SET repository_url = 'https://github.com/acme/default', repository_public = true WHERE id = {pid}"
    )
    .update()
    .await?;
    let made = app.patch(&base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(public).await;
    made.assert_ok();
    assert_eq!(made.json()["public"], true);

    // Signed out: builds and the pull request page, but no tokens and no laptop details.
    let seen = app.get(&base).await.json().clone();
    assert_eq!(seen["member"], false);
    assert_eq!(seen["tokens"], json!([]));
    let info = &seen["builds"][0]["environment_info"];
    assert!(info.get("user").is_none() && info.get("machine").is_none(), "{info}");
    let shown = app.get(format!("{base}/builds/{number}")).await;
    shown.assert_ok();
    let shown = shown.json().clone();
    assert_eq!(shown["can_review"], false);
    assert!(shown["build"]["environment_info"].get("machine").is_none(), "{shown}");
    app.get(format!("{base}/pulls/5")).await.assert_ok();
    app.get(format!("{base}/pulls/6")).await.assert_status(404);
    let review = app
        .post(format!("{base}/builds/{number}/review"))
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    assert!(review.status().is_client_error(), "{}", review.status());

    // The owner sees the laptop details.
    let mine = app.get(&base).acting_as(&owner).await.json().clone();
    assert_eq!(mine["member"], true);
    assert_eq!(mine["role"], "admin");
    assert_eq!(mine["builds"][0]["environment_info"]["machine"], "ada-laptop", "{mine}");
    Ok(())
}

/// Read-only members look but don't review, comment or change settings; admins create projects.
#[laravel::test]
async fn read_only_members_look_but_do_not_change(app: Application) -> laravel::Result<()> {
    Box::pin(read_only(app)).await
}

async fn read_only(app: Application) -> laravel::Result<()> {
    let (project, owner, pending) = demo_world().await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let bob = person("Bob").await?;
    fixtures::member(&org, &bob, "read").await?;
    let base = "/api/ui/orgs/visualci/projects/demo";

    let r = app.get(base).acting_as(&bob).await;
    r.assert_ok();
    assert_eq!((r.json()["member"].clone(), r.json()["role"].clone()), (json!(true), json!("read")));
    let r = app.patch(base).acting_as(&bob).header("sec-fetch-site", "same-origin").json(json!({ "dpi": 100 })).await;
    r.assert_status(403);
    assert_eq!(
        r.json(),
        json!({ "error": "forbidden", "description": "only an admin of the organization can change a project's settings" })
    );
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    r.assert_status(403);
    assert!(r.text().contains("only a member (not read-only)"), "{}", r.text());
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&bob).await.json().clone();
    assert_eq!(build["can_review"], false);
    let pid = build["snapshots"][0]["id"].as_str().unwrap().to_string();
    let r = app
        .post(format!("{base}/builds/{}/snapshots/{pid}/comments", pending.number))
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is this meant?" }))
        .await;
    r.assert_status(403);

    // Creating a project: admins only, with today's slug rules.
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs" }))
        .await;
    r.assert_status(403);
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "Not OK", "name": "Docs" }))
        .await;
    r.assert_status(400);
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json(), json!({ "slug": "docs" }));
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs again" }))
        .await;
    r.assert_status(400);
    assert_eq!(r.json(), json!({ "error": "Bad Request", "description": "that name is taken" }));
    // An admin's settings change, and a repository link waits for the forge port.
    let r = app.patch(base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(json!({ "dpi": 150 })).await;
    r.assert_ok();
    assert_eq!(r.json()["dpi"], 150);
    let r = app
        .patch(base)
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "repository_url": "https://example.com/a/b" }))
        .await;
    r.assert_status(400);
    assert!(r.text().contains("isn't a repository URL VisualCI knows"), "{}", r.text());

    Ok(())
}

/// A member reviews, comments, edits, resolves and deletes; the build page shows who reviewed and how.
#[laravel::test]
async fn a_member_reviews_and_comments(app: Application) -> laravel::Result<()> {
    Box::pin(reviews_and_comments(app)).await
}

async fn reviews_and_comments(app: Application) -> laravel::Result<()> {
    let (_, owner, pending) = demo_world().await?;
    let base = "/api/ui/orgs/visualci/projects/demo";
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&owner).await.json().clone();
    assert_eq!(build["can_review"], true);
    let changed: Vec<&Value> =
        build["snapshots"].as_array().unwrap().iter().filter(|s| s["state"] == "changed").collect();
    let pid = changed[0]["id"].as_str().unwrap().to_string();
    let snapshot_url = format!("{base}/builds/{}/snapshots/{pid}", pending.number);

    // A thread on the snapshot, a reply, an edit; resolving and reopening it.
    let r = app
        .post(format!("{snapshot_url}/comments"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is the new colour meant?", "anchor": { "kind": "point", "x": 10, "y": 12 } }))
        .await;
    r.assert_ok();
    let threads = r.json()["threads"].clone();
    let thread = threads[0]["id"].as_str().unwrap().to_string();
    let comment = threads[0]["comments"][0]["id"].as_str().unwrap().to_string();
    let r = app
        .post(format!("{snapshot_url}/comments"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "thread": thread, "body": "Yes." }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["threads"][0]["comments"].as_array().map(Vec::len), Some(2));
    let r = app
        .patch(format!("{base}/comments/{comment}"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is the new green meant?" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["body"], "Is the new green meant?");
    // An open thread blocks approving its snapshot.
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    r.assert_status(400);
    let r = app
        .post(format!("{base}/threads/{thread}/resolve"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "resolved": true }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["resolved"], true);
    let shown = app.get(&snapshot_url).acting_as(&owner).await.json().clone();
    assert_eq!(shown["threads"][0]["resolved"], true, "resolved threads show, folded: {shown}");

    // Now it approves, and the build page says who reviewed it and why.
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve", "note": "The new header, as asked" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["review_state"], "approved", "{}", r.text());
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&owner).await.json().clone();
    let review = &build["reviews"][0];
    assert_eq!(review["action"], "approve", "{build}");
    assert_eq!(review["source"], "web");
    assert_eq!(review["note"], "The new header, as asked");
    assert_eq!(review["user"]["name"], "VisualCI demo");

    // Deleting the comment leaves the reply's thread.
    let r = app
        .delete(format!("{base}/comments/{comment}"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .await;
    r.assert_ok();
    assert_eq!(r.json()["thread_deleted"], false);
    Ok(())
}
