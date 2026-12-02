use laravel::testing::prelude::*;

#[laravel::test]
async fn the_api_says_its_version(app: Application) {
    app.get("/api/v1/version")
        .await
        .assert_ok()
        .assert_json(json!({ "visualci": env!("CARGO_PKG_VERSION"), "laravel": laravel::VERSION }));
}

#[laravel::test]
async fn the_migrations_run(app: Application) {
    app.assert_database_empty("users").await;
    app.get("/up").await.assert_ok();
}
