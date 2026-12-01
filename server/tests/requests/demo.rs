//! The public demo (visualci/demo): `demo:reset` rebuilds it, anyone can read it, nobody outside can change it.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{builds, organizations, projects},
    tasks::demo_reset,
};

fn cookies(response: &axum_test::TestResponse) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter(|kv| !kv.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

#[tokio::test]
#[serial]
async fn anyone_reads_the_demo_and_nobody_outside_changes_it() {
    request::<App, _, _>(|request, ctx| async move {
        let Ok(store) = BlobStore::from_context(&ctx) else { return };
        if store.ensure_bucket().await.is_err() {
            eprintln!("skipping: no blob store");
            return;
        }
        let n = demo_reset::reset(&ctx).await.unwrap();
        assert!(n >= 4, "{n} builds");
        assert_eq!(demo_reset::reset(&ctx).await.unwrap(), n, "a reset starts over, it doesn't add");
        let demo = projects::Model::find_by_slugs(&ctx.db, "visualci", "demo").await.unwrap();
        assert!(demo.public);
        let owner = visualci_server::models::users::Model::find_by_email(&ctx.db, "demo@visualci.com").await.unwrap();
        assert!(owner.signup_notified_at.is_some(), "the demo's account isn't a sign-up to tell the team about");
        let pending = builds::Model::recent(&ctx.db, demo.id, 20)
            .await
            .unwrap()
            .into_iter()
            .find(|b| b.review_state == "pending")
            .expect("a build waiting for review");

        // Signed out: the project and a build, read-only, with no tokens.
        let project: serde_json::Value = request.get("/api/ui/orgs/visualci/projects/demo").await.json();
        assert_eq!(project["member"], false);
        assert_eq!(project["tokens"], serde_json::json!([]));
        let build: serde_json::Value =
            request.get(&format!("/api/ui/orgs/visualci/projects/demo/builds/{}", pending.number)).await.json();
        assert_eq!(build["can_review"], false);
        assert!(!build["snapshots"].as_array().unwrap().is_empty());

        // Signed in, not a member: still read-only, and a review is refused.
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let review = request
            .post(&format!("/api/ui/orgs/visualci/projects/demo/builds/{}/review", pending.number))
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "action": "approve" }))
            .await;
        assert!(review.status_code().is_client_error(), "{}", review.status_code());
        let still = builds::Model::find_by_id(&ctx.db, pending.id).await.unwrap();
        assert_eq!(still.review_state, "pending");

        // A private project stays invisible to outsiders.
        let user = visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let theirs = organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let other = request.get(&format!("/api/ui/orgs/{}/projects/default", theirs.slug)).await;
        assert_eq!(other.status_code(), 404, "signed out, someone's private project is a 404");
    })
    .await;
}
