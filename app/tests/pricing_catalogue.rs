//! The site's prices and credit costs (frontend/src/lib/pricing.json) are the app's: its plans, its credit pack, its open
//! source pool and what each thing costs in credits. The site reads that file for /pricing, the landing page and the
//! docs' `{{pricing.*}}` placeholders, so the numbers are written in one place, here. A change to a plan or a cost
//! fails this test until `VISUALCI_GOLDEN_UPDATE=1` writes the file again (sc-12361).

use app::billing::{CREDIT_PACK, FREE, MAX_AUTO_RELOAD_PACKS, Plan, TEAM};
use app::domain::builds::{
    CREDITS_PER_GROUP_CHECK, CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK,
    CREDITS_PER_TEXT_DIFF,
};
use app::domain::credits::OPEN_SOURCE_POOL;
use serde_json::{Value, json};

fn plan(p: &Plan) -> Value {
    json!({ "name": p.name, "price_cents": p.price_cents, "included_credits": p.included_credits, "credit_packs": p.credit_packs })
}

#[test]
fn the_sites_prices_are_the_apps() {
    let catalogue = json!({
        "free": plan(&FREE),
        "team": plan(&TEAM),
        "pack": {
            "credits": CREDIT_PACK.credits,
            "price_cents": CREDIT_PACK.price_cents,
            "reload_below": CREDIT_PACK.reload_below,
            "max_auto_reload_packs": MAX_AUTO_RELOAD_PACKS,
        },
        "open_source_pool": OPEN_SOURCE_POOL,
        "credits": {
            "snapshot_check": CREDITS_PER_SNAPSHOT_CHECK,
            "group_check": CREDITS_PER_GROUP_CHECK,
            "text_diff": CREDITS_PER_TEXT_DIFF,
            "image_diff": CREDITS_PER_IMAGE_DIFF,
            "rendered_page": CREDITS_PER_RENDERED_PAGE,
        },
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/src/lib/pricing.json");
    let text = serde_json::to_string_pretty(&catalogue).expect("JSON") + "\n";
    if std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1") {
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        return;
    }
    let today = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    assert!(
        today == text,
        "{} isn't the app's prices: run this test with VISUALCI_GOLDEN_UPDATE=1 and check the site's copy.\n--- file\n{today}\n--- app\n{text}",
        path.display()
    );
}
