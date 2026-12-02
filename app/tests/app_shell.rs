//! The React app's pages: any page path gets public/index.html; a missing file, an API path, or a POST doesn't.

use laravel::testing::prelude::*;

#[laravel::test]
async fn client_side_routes_get_the_app(app: Application) {
    let index = laravel::config().app.public_path("index.html");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let had = std::fs::read_to_string(&index).ok();
    if had.is_none() {
        std::fs::write(&index, "<!doctype html><title>VisualCI</title><script>theme()</script>").unwrap();
    }
    app.get("/docspring/billing")
        .await
        .assert_ok()
        .assert_see("<title>VisualCI</title>")
        .assert_header("cache-control", "no-cache");
    app.get("/logo.png").await.assert_status(404);
    app.get("/api/ui/nothing-here").await.assert_status(404);
    app.post("/docspring/billing").header("sec-fetch-site", "same-origin").await.assert_status(404);
    if had.is_none() {
        std::fs::remove_file(&index).unwrap();
    }
}
