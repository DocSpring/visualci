//! The gallery's per-address limit (`VISUALCI_GALLERY_PER_MINUTE`): past it, an address's gallery requests get a 429
//! that costs nothing, and other addresses are still served. The suite raises the limit for every other test
//! (`testing::configure`), so this one sets a small limit of its own, from an address no other test uses.

use crate::gallery_documents::{Pdfs, world};
use laravel::testing::prelude::*;

fn limited() -> Application {
    app::testing::configure().with_env("VISUALCI_GALLERY_PER_MINUTE", "3").create()
}

#[laravel::test(app = limited)]
async fn an_address_past_the_limit_gets_a_429_that_costs_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(limit(app)).await
}

async fn limit(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build_pdf(&app, "A", &[], "first", true, 1).await;
    let image = format!("/g/{}/web/samples/home.png", w.org.slug);
    // The counter is the process's, shared by every test here: an address of this test's own
    let last = laravel::str::uuid7().as_bytes()[15];
    let address = [203, 0, 113, last];
    for _ in 0..3 {
        app.get(&image).with_ip(address).await.assert_ok();
    }
    assert_eq!(w.credits().await, 3);

    // The fourth in the minute: refused, told when to come back, and free, whatever it asks for
    let refused = app.get(&image).with_ip(address).await;
    refused.assert_status(429);
    assert_eq!(refused.header("retry-after"), Some("60"));
    assert_eq!(refused.header("cache-control"), Some("no-store"), "a refusal is never cached");
    app.get(format!("/g/{}/web/samples/invoice.pdf", w.org.slug)).with_ip(address).await.assert_status(429);
    app.get(format!("/g/{}/web/gallery.json", w.org.slug)).with_ip(address).await.assert_status(429);
    assert_eq!(w.credits().await, 3, "a refused request costs no credit");

    // Another address is still served
    app.get(&image).with_ip([198, 51, 100, last]).await.assert_ok();
    assert_eq!(w.credits().await, 4);
    Ok(())
}
