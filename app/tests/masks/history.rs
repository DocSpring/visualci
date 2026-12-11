//! snapshot_history with no platform: a snapshot taken on one platform only (antvis/l7's `arc`, on chromium-linux)
//! has its history on that platform, not a column of nulls; one taken on several asks which.

use super::*;

#[laravel::test]
async fn snapshot_history_uses_the_snapshots_only_platform(app: Application) -> laravel::Result<()> {
    Box::pin(history(app)).await
}

async fn history(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, _, token) = project_with_token().await?;
    let none = json!({});
    run(&app, &token, "c1", &none, &[("arc", png(&[])), ("map", png(&[]))]).await;
    run(&app, &token, "c2", &none, &[("arc", png(&[(9, 9)])), ("map", png(&[]))]).await;
    db::query!("UPDATE snapshots SET platform = 'chromium-linux'").update().await?;

    let arc = tool(&app, &token, "snapshot_history", json!({ "name": "arc" })).await;
    assert_eq!(arc["platform"], "chromium-linux", "{arc}");
    let states: Vec<&Value> = arc["history"].as_array().unwrap().iter().map(|h| &h["state"]).collect();
    assert!(states.iter().all(|s| s.is_string()), "{arc}");

    // On two platforms, it asks which rather than picking one.
    let first = Build::query().filter(Build::number.eq(1)).first().await?.unwrap().id;
    db::query!("UPDATE snapshots SET platform = 'firefox-linux' WHERE name = 'map' AND build_id = {first}")
        .update()
        .await?;
    let map = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "snapshot_history", "arguments": { "name": "map" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    let map = map.json().clone();
    assert_eq!(map["result"]["isError"], true, "{map}");
    assert!(map.to_string().contains("several platforms (chromium-linux, firefox-linux)"), "{map}");
    let named = tool(&app, &token, "snapshot_history", json!({ "name": "map", "platform": "firefox-linux" })).await;
    assert_eq!(named["history"].as_array().unwrap().iter().filter(|h| h["state"].is_string()).count(), 1, "{named}");
    Ok(())
}
