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

    // Each poll as if the interval had passed (a quicker one gets slow_down, tested below)
    let poll = || async {
        db::query!("UPDATE device_logins SET last_polled_at = NULL").update().await.unwrap();
        app.post("/api/v1/device/token").json(json!({ "device_code": device.clone() })).await
    };
    poll().await.assert_ok().assert_json_path("status", "pending");

    let typed = user_code.to_lowercase().replace('-', "");
    app.get(format!("/api/ui/device/{typed}"))
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("label", "VisualCI command-line sign-in")
        .assert_json_path("client", "visualci CLI on ada-laptop")
        .assert_json_path("state", "pending");
    let left = app.get(format!("/api/ui/device/{user_code}")).acting_as(&ada).await.json()["expires_in"].as_i64();
    assert!(left.is_some_and(|s| (590..=600).contains(&s)), "{left:?}");
    app.post(format!("/api/ui/device/{user_code}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "approve": true }))
        .await
        .assert_ok();
    // Approved: the page says so, and approving again is refused with why
    ended(&app, &ada, &user_code, "approved").await;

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
    app.get(format!("/api/ui/device/{user_code}")).header("accept", "application/json").await.assert_status(401);
    app.post(format!("/api/ui/device/{user_code}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "approve": false }))
        .await
        .assert_ok();
    app.get(format!("/api/ui/device/{user_code}")).acting_as(&ada).await.assert_json_path("state", "denied");
    app.post("/api/v1/device/token").json(json!({ "device_code": device })).await.assert_json_path("status", "denied");
    app.post("/api/v1/device/token")
        .json(json!({ "device_code": "nothing-like-it" }))
        .await
        .assert_json_path("status", "expired");
    Ok(())
}

#[laravel::test]
async fn a_quick_poll_is_told_to_slow_down(app: Application) -> laravel::Result<()> {
    let pair = app.post("/api/v1/device/code").json(json!({})).await;
    let device = pair.json()["device_code"].as_str().unwrap().to_string();
    let poll = || app.post("/api/v1/device/token").json(json!({ "device_code": device.clone() }));
    poll().await.assert_json_path("status", "pending");
    poll().await.assert_json_path("status", "slow_down");
    Ok(())
}

#[laravel::test]
async fn one_address_gets_a_few_codes_and_old_ones_are_pruned(app: Application) -> laravel::Result<()> {
    for _ in 0..app::auth::device::CODES_PER_ADDRESS {
        app.post("/api/v1/device/code").json(json!({})).await.assert_ok();
    }
    app.post("/api/v1/device/code").json(json!({})).await.assert_status(429);
    db::query!(
        "UPDATE device_logins SET expires_at = now() - interval '2 days', created_at = now() - interval '2 days'"
    )
    .update()
    .await?;
    assert_eq!(app::auth::device::prune().await?, app::auth::device::CODES_PER_ADDRESS as u64);
    app.post("/api/v1/device/code").json(json!({})).await.assert_ok();
    Ok(())
}

/// A code that expired while the page was open: the page and the approval both say it expired; a code nobody asked
/// for is 404.
#[laravel::test]
async fn an_expired_code_says_so(app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let pair = app.post("/api/v1/device/code").json(json!({})).await;
    let user_code = pair.json()["user_code"].as_str().unwrap().to_string();
    db::query!("UPDATE device_logins SET expires_at = now() - interval '1 second'").update().await?;
    ended(&app, &ada, &user_code, "expired").await;
    app.get("/api/ui/device/BCDF-GHJK").acting_as(&ada).await.assert_status(404);
    Ok(())
}

/// The page reads the code as `state`, and approving it again is refused (409) with the same word.
async fn ended(app: &Application, ada: &User, user_code: &str, state: &str) {
    app.get(format!("/api/ui/device/{user_code}")).acting_as(ada).await.assert_ok().assert_json_path("state", state);
    app.post(format!("/api/ui/device/{user_code}"))
        .acting_as(ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "approve": true }))
        .await
        .assert_status(409)
        .assert_json_path("error", state);
}

/// Sessions idle longer than their lifetime are swept by the daily job, never by a request (sc-11292): the session
/// lottery, which ran that delete on about 2% of requests, is off.
#[laravel::test]
async fn idle_sessions_are_swept_daily_not_on_requests(app: Application) -> laravel::Result<()> {
    assert_eq!(app.config().session.lottery, laravel::lottery::Lottery::odds(0, 100));
    let lifetime = laravel::time::SignedDuration::try_from(*app.config().session.lifetime).unwrap();
    let now = laravel::now().timestamp();
    let idle = now.checked_sub(lifetime + laravel::time::SignedDuration::from_secs(60)).unwrap();
    let active = now.checked_sub(laravel::time::SignedDuration::from_secs(60)).unwrap();
    for (id, at) in [("idle", idle), ("active", active)] {
        db::query!("INSERT INTO sessions (id, payload, last_activity) VALUES ({id}, '', {at})").insert().await?;
    }
    assert_eq!(app::auth::device::sweep_sessions().await?, 1);
    let left: Option<String> = db::query!("SELECT string_agg(id, ',' ORDER BY id) FROM sessions").scalar().await?;
    assert_eq!(left.as_deref(), Some("active"));
    Ok(())
}
