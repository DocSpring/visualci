//! The docs: HTML pages, their Markdown copies, `Accept: text/markdown`, redirects and 404s. Served from a fixture
//! (tests/fixtures/site/docs) instead of the frontend build.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::app::App;

fn use_fixture() {
    // SAFETY: the docs tests run serially, and nothing else reads this variable.
    unsafe { std::env::set_var("VISUALCI_DOCS_DIR", "tests/fixtures/site/docs") };
}

#[tokio::test]
#[serial]
async fn serves_pages_as_html_and_markdown() {
    use_fixture();
    request::<App, _, _>(|request, _ctx| async move {
        let home = request.get("/docs/").await;
        assert_eq!(home.status_code(), 200);
        assert!(home.text().contains("<h1>VisualCI docs</h1>"));

        let page = request.get("/docs/agents/").await;
        assert_eq!(page.status_code(), 200);
        assert!(page.text().contains("<h1>Coding agents</h1>"));

        let md = request.get("/docs/agents.md").await;
        assert_eq!(md.status_code(), 200);
        assert_eq!(md.header("content-type"), "text/markdown; charset=utf-8");
        assert!(md.text().starts_with("# Coding agents"));

        let index_md = request.get("/docs/index.md").await;
        assert_eq!(index_md.status_code(), 200);
        assert!(index_md.text().starts_with("# VisualCI docs"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn accept_text_markdown_gets_the_markdown() {
    use_fixture();
    request::<App, _, _>(|request, _ctx| async move {
        let md = request.get("/docs/agents/").add_header("accept", "text/markdown").await;
        assert_eq!(md.status_code(), 200);
        assert_eq!(md.header("content-type"), "text/markdown; charset=utf-8");
        assert!(md.text().starts_with("# Coding agents"));

        let home = request.get("/docs/").add_header("accept", "text/markdown, text/html;q=0.9").await;
        assert!(home.text().starts_with("# VisualCI docs"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn redirects_to_the_trailing_slash_and_404s_unknown_pages() {
    use_fixture();
    request::<App, _, _>(|request, _ctx| async move {
        let home = request.get("/docs").await;
        assert_eq!(home.status_code(), 308);
        assert_eq!(home.header("location"), "/docs/");

        let redirect = request.get("/docs/agents").await;
        assert_eq!(redirect.status_code(), 308);
        assert_eq!(redirect.header("location"), "/docs/agents/");

        assert_eq!(request.get("/docs/nope/").await.status_code(), 404);
        assert_eq!(request.get("/docs/nope.md").await.status_code(), 404);
        assert_eq!(request.get("/docs/nope").await.status_code(), 404);
        assert_eq!(request.get("/docs/../Cargo.toml").await.status_code(), 404);
        assert_eq!(request.get("/docs/agents/../../Cargo.toml.md").await.status_code(), 404);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn llms_txt_is_served_as_utf8_text() {
    use_fixture();
    request::<App, _, _>(|request, _ctx| async move {
        let llms = request.get("/llms.txt").await;
        assert_eq!(llms.status_code(), 200);
        assert_eq!(llms.header("content-type"), "text/plain; charset=utf-8");
        assert!(llms.text().contains("→"));

        // Not generated in the fixture: a 404, not the app's HTML.
        assert_eq!(request.get("/llms-full.txt").await.status_code(), 404);
    })
    .await;
}
