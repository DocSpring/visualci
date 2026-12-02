//! `visualci login`: a device-code sign-in gives the CLI a personal access token once the person approves it.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{app::App, models::user_tokens};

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
async fn the_cli_gets_a_token_once_the_person_approves_its_code() {
    request::<App, _, _>(|request, ctx| async move {
        let start: serde_json::Value = request
            .post("/api/v1/device/code")
            .json(&serde_json::json!({ "name": "visualci CLI on ada-laptop" }))
            .await
            .json();
        let device = start["device_code"].as_str().unwrap().to_string();
        let user_code = start["user_code"].as_str().unwrap().to_string();
        assert_eq!(user_code.len(), 9, "{user_code}");
        assert!(start["verification_uri_complete"].as_str().unwrap().ends_with(&format!("/device?code={user_code}")));
        let poll = |device: String| {
            let request = &request;
            async move {
                request
                    .post("/api/v1/device/token")
                    .json(&serde_json::json!({ "device_code": device }))
                    .await
                    .json::<serde_json::Value>()
            }
        };
        assert_eq!(poll(device.clone()).await["status"], "pending");

        // The approval page needs a signed-in person, and shows who's asking.
        assert_eq!(request.get(&format!("/api/ui/device/{user_code}")).await.status_code(), 401);
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let typed = user_code.to_lowercase().replace('-', "");
        let shown: serde_json::Value =
            request.get(&format!("/api/ui/device/{typed}")).add_header("cookie", jar.clone()).await.json();
        assert_eq!(shown["client"], "visualci CLI on ada-laptop");
        let ok = request
            .post(&format!("/api/ui/device/{user_code}"))
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "approve": true }))
            .await;
        assert_eq!(ok.status_code(), 200);

        let got = poll(device.clone()).await;
        assert_eq!(got["status"], "approved", "{got}");
        let token = got["token"].as_str().unwrap();
        let (user, _) = user_tokens::Model::authenticate(&ctx.db, token).await.unwrap();
        assert_eq!(user.email, email, "the token is the approver's");
        assert_eq!(poll(device).await["status"], "expired", "a device code gives one token");

        // The CLI sends builds with it, naming the project.
        let org = visualci_server::models::organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let params = serde_json::json!({ "commit": "abc", "branch": "main", "parent_commits": [] });
        let without =
            request.post("/api/v1/builds").add_header("authorization", format!("Bearer {token}")).json(&params).await;
        assert_eq!(without.status_code(), 400, "a personal token needs the project");
        let built = request
            .post("/api/v1/builds")
            .add_header("authorization", format!("Bearer {token}"))
            .add_header("x-visualci-project", format!("{}/default", org.slug))
            .json(&params)
            .await;
        assert_eq!(built.status_code(), 200, "{}", built.text());
        let elsewhere = request
            .post("/api/v1/builds")
            .add_header("authorization", format!("Bearer {token}"))
            .add_header("x-visualci-project", "someone-else/default")
            .json(&params)
            .await;
        assert_eq!(elsewhere.status_code(), 404, "only the person's own organizations");

        // Deny.
        let start: serde_json::Value = request.post("/api/v1/device/code").json(&serde_json::json!({})).await.json();
        request
            .post(&format!("/api/ui/device/{}", start["user_code"].as_str().unwrap()))
            .add_header("cookie", jar)
            .json(&serde_json::json!({ "approve": false }))
            .await;
        assert_eq!(poll(start["device_code"].as_str().unwrap().to_string()).await["status"], "denied");
        assert_eq!(poll("nonsense".into()).await["status"], "expired");
    })
    .await;
}
