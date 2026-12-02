//! Render durations are recorded, and the renderer metrics report them.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::renders::{self, RenderPage},
};

#[tokio::test]
#[serial]
async fn renders_record_their_wait_and_duration_and_metrics_report_them() {
    request::<App, _, _>(|request, ctx| async move {
        let fp = format!("{:064x}", rand_suffix());
        let blob = format!("{:064x}", rand_suffix() + 1);
        visualci_server::models::blobs::Model::register(&ctx.db, &blob, 10, "application/pdf").await.unwrap();
        let owner = {
            use loco_rs::prelude::*;
            visualci_server::models::_entities::users::ActiveModel {
                pid: Set(Uuid::new_v4()),
                email: Set(format!("metrics-{}@example.com", Uuid::new_v4())),
                password: Set(String::new()),
                api_key: Set(format!("lo-{}", Uuid::new_v4())),
                name: Set("metrics".into()),
                ..Default::default()
            }
            .insert(&ctx.db)
            .await
            .unwrap()
        };
        let slug = format!("metrics-{:x}", rand_suffix());
        let org = visualci_server::models::organizations::Model::create_with_admin(&ctx.db, &slug, "Metrics", owner.id)
            .await
            .unwrap();
        let project = visualci_server::models::projects::Model::create(&ctx.db, org.id, "pdfs", "PDFs").await.unwrap();
        let render =
            renders::Model::find_or_queue(&ctx.db, project.id, &fp, "pdfbox/140dpi/metrics-test", &blob).await.unwrap();
        assert_eq!(render.state, "queued");
        let (claimed, token) = renders::Model::claim(&ctx.db, "metrics-test").await.unwrap().expect("claimed");
        assert_eq!(claimed.id, render.id);
        // Completing a render takes its claim's token as well as the renderer token.
        let complete = |token: Option<&str>| {
            let mut r = request
                .post(&format!("/internal/renderer/renders/{}/complete", claimed.id))
                .add_header("authorization", "Bearer dev-renderer-token");
            if let Some(t) = token {
                r = r.add_header("x-render-token", t.to_string());
            }
            r.json(&serde_json::json!({ "error": "never mind" }))
        };
        assert_eq!(complete(None).await.status_code(), 401);
        assert_eq!(complete(Some("not-the-claims-token")).await.status_code(), 401);
        assert!(claimed.claimed_with(&token));
        assert!(claimed.wait_ms.is_some(), "the wait is recorded at the claim");
        let page = |i: u32| RenderPage {
            image: format!("{i:064x}"),
            image_fingerprint: format!("{i:064x}"),
            fingerprint: format!("{i:064x}"),
            width: 10,
            height: 10,
            text: String::new(),
        };
        use sea_orm::IntoActiveModel;
        let done = claimed.into_active_model().complete(&ctx.db, &[page(1), page(2)]).await.unwrap();
        assert!(done.completed_at.is_some());
        assert!(done.render_ms.is_some_and(|ms| ms >= 0));

        let unauthorized = request.get("/internal/renderer/metrics").await;
        assert_eq!(unauthorized.status_code(), 401);
        // The renderers' token doesn't open metrics: a renderer runs untrusted PDFs (sc-8726).
        let renderer =
            request.get("/internal/renderer/metrics").add_header("authorization", "Bearer dev-renderer-token").await;
        assert_eq!(renderer.status_code(), 401);
        let response =
            request.get("/internal/renderer/metrics").add_header("authorization", "Bearer dev-metrics-token").await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let text = response.text();
        assert!(text.contains("# TYPE visualci_render_page_seconds summary"), "{text}");
        assert!(text.contains("visualci_render_page_seconds{quantile=\"0.5\"}"), "{text}");
        assert!(text.contains("visualci_render_page_seconds_sum "), "{text}");
        assert!(text.contains("visualci_render_queue_wait_seconds_sum "), "{text}");
        assert!(text.contains("visualci_render_pages_24h"), "{text}");
        assert!(text.contains("visualci_renders_now{state=\"queued\"}"), "{text}");
    })
    .await;
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
}
