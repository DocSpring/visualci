//! `visualci login`: the CLI gets a code pair, the person approves the user code, and the next poll gets a working
//! personal token, once, with a security notice; a denied code says so.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn an_approved_code_gives_the_cli_one_token(app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let pair = app.post("/api/v1/device/code").json(json!({ "name": "visualci CLI on ada-laptop" })).await;
    pair.assert_ok().assert_json_path("interval", 3);
    let device = pair.json()["device_code"].as_str().unwrap().to_string();
    let user_code = pair.json()["user_code"].as_str().unwrap().to_string();
    assert!(pair.json()["verification_uri_complete"].as_str().unwrap().ends_with(&format!("/device?code={user_code}")));

    let poll = || app.post("/api/v1/device/token").json(json!({ "device_code": device.clone() }));
    poll().await.assert_ok().assert_json_path("status", "pending");

    let typed = user_code.to_lowercase().replace('-', "");
    app.get(format!("/api/ui/device/{typed}"))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("client", "visualci CLI on ada-laptop");
    app.post(format!("/api/ui/device/{user_code}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "approve": true }))
        .await
        .assert_ok();
    app.get(format!("/api/ui/device/{user_code}")).acting_as(&ada).await.assert_status(404);

    let approved = poll().await;
    approved.assert_ok().assert_json_path("status", "approved").assert_json_path("user", "Ada");
    let token = approved.json()["token"].as_str().unwrap().to_string();
    app.get("/api/v1/whoami")
        .header("authorization", format!("Bearer {token}"))
        .await
        .assert_ok()
        .assert_json_path("client.token_name", "visualci CLI on ada-laptop");
    poll().await.assert_json_path("status", "expired");
    let notices: Option<i64> = db::query!("SELECT count(*) FROM emails WHERE kind = 'device_sign_in'").scalar().await?;
    assert_eq!(notices, Some(1));
    Ok(())
}

#[laravel::test]
async fn a_denied_code_says_so(app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let pair = app.post("/api/v1/device/code").json(json!({})).await;
    let device = pair.json()["device_code"].as_str().unwrap().to_string();
    let user_code = pair.json()["user_code"].as_str().unwrap().to_string();
    app.get(format!("/api/ui/device/{user_code}")).await.assert_status(401);
    app.post(format!("/api/ui/device/{user_code}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "approve": false }))
        .await
        .assert_ok();
    app.post("/api/v1/device/token").json(json!({ "device_code": device })).await.assert_json_path("status", "denied");
    app.post("/api/v1/device/token")
        .json(json!({ "device_code": "nothing-like-it" }))
        .await
        .assert_json_path("status", "expired");
    Ok(())
}
