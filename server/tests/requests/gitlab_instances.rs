//! Self-managed GitLab instances: an organization's admin adds one (its URL and the OAuth application made there),
//! its secret is stored encrypted and never shown again, and sign-in at `/auth/gitlab-<id>` goes to that instance with
//! its application and its own callback URL. Only admins add or remove them.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{gitlab_instances, organizations, users},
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
async fn admins_add_an_instance_and_people_sign_in_there() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let org = organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let url = format!("/api/ui/orgs/{}/gitlab-instances", org.slug);

        // A bad URL, gitlab.com, or a missing secret: refused.
        for (base, secret) in [("not a url", "s"), ("https://gitlab.com", "s"), ("https://git.example.org/sub", "s"), ("https://git.example.org", "")] {
            let r = request
                .post(&url)
                .add_header("cookie", jar.clone())
                .json(&serde_json::json!({ "base_url": base, "client_id": "app-id", "client_secret": secret }))
                .await;
            assert_eq!(r.status_code(), 400, "{base} {secret:?}: {}", r.text());
        }

        let r = request
            .post(&url)
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "base_url": "https://Git.Example.org/", "client_id": "app-id", "client_secret": "app-secret" }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let list: serde_json::Value = r.json();
        let instance = &list["gitlab_instances"][0];
        assert_eq!(instance["base_url"], "https://git.example.org");
        let id = instance["id"].as_str().unwrap().to_string();
        assert_eq!(instance["sign_in_url"], format!("/auth/gitlab-{id}"));
        assert!(instance["callback_url"].as_str().unwrap().ends_with(&format!("/auth/gitlab-{id}/callback")));
        assert!(!r.text().contains("app-secret"), "the secret is never shown");

        // Stored encrypted.
        let row = gitlab_instances::all(&ctx.db).await.unwrap().into_iter().find(|i| i.pid.to_string() == id).unwrap();
        assert!(row.client_secret_enc.starts_with("v1:") && !row.client_secret_enc.contains("app-secret"));

        // Adding it again replaces its application rather than making a second.
        let r = request
            .post(&url)
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "base_url": "https://git.example.org", "client_id": "app-2", "client_secret": "s2" }))
            .await;
        assert_eq!(r.json::<serde_json::Value>()["gitlab_instances"].as_array().unwrap().len(), 1);

        // The org page lists it; sign-in there goes to the instance with its application and callback.
        let o: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", org.slug)).add_header("cookie", jar.clone()).await.json();
        assert_eq!(o["gitlab_instances"][0]["client_id"], "app-2");
        assert_eq!(o["gitlab_instances_enabled"], true, "the test server has a secrets key");
        let start = request.get(&format!("/auth/gitlab-{id}")).await;
        assert_eq!(start.status_code(), 303);
        let location = start.header("location").to_str().unwrap().to_string();
        assert!(location.starts_with("https://git.example.org/oauth/authorize?client_id=app-2"), "{location}");
        assert!(location.contains(&format!("gitlab-{id}%2Fcallback")), "{location}");
        assert_eq!(request.get(&format!("/auth/gitlab-{}", uuid::Uuid::new_v4())).await.status_code(), 400);

        // Someone else can't add or remove one there.
        let other = cookies(
            &request.post("/auth/dev-login").json(&serde_json::json!({ "email": format!("{}@example.com", uuid::Uuid::new_v4()) })).await,
        );
        let r = request
            .post(&url)
            .add_header("cookie", other.clone())
            .json(&serde_json::json!({ "base_url": "https://evil.example.org", "client_id": "x", "client_secret": "y" }))
            .await;
        assert!(r.status_code().as_u16() >= 400, "{}", r.status_code());
        assert!(request.delete(&format!("{url}/{id}")).add_header("cookie", other).await.status_code().as_u16() >= 400);

        let r = request.delete(&format!("{url}/{id}")).add_header("cookie", jar).await;
        assert_eq!(r.json::<serde_json::Value>()["gitlab_instances"], serde_json::json!([]));
    })
    .await;
}
