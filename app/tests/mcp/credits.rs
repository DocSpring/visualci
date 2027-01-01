//! Plans and credits through MCP: a free organization over its allowance, the staff plan, and a team's allowance
//! then pack credits.

use super::*;

/// The messages name the day the allowance renews ("until 1 January 2027"), which moves with the clock: the tests that
/// record them run on a fixed day. It's in the past, so the rows the database dates with its own `now()` still fall in
/// this month's period.
fn mid_december(app: &Application) {
    app.travel_to("2026-12-15T12:00:00Z".parse::<laravel::time::Timestamp>().expect("a valid time"));
}

async fn set_plan(organization_id: i64, plan: &str) -> laravel::Result<()> {
    db::query!("UPDATE organizations SET plan = {plan} WHERE id = {organization_id}").update().await?;
    Ok(())
}

#[laravel::test]
async fn a_free_organization_over_its_allowance_gets_a_failed_build_that_says_why(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "a_free_organization_over_its_allowance_gets_a_failed_build_that_says_why";
    use app::domain::credits;
    mid_december(&app);
    let f = fixture().await?;
    credits::spend(f.organization_id, 25_000, "build", Some("earlier builds"), None, None).await?;
    let t = &f.project_token;
    // Out of credits from the start: whoami and the new build say so, with what fixes it.
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert_eq!(me["blocked"]["reason"], "out_of_credits", "{me}");
    let (_, created) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert_eq!(created["blocked"]["reason"], "out_of_credits", "{created}");
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1" })).await;
    assert!(!err, "{done}");
    assert_eq!(done["state"], "failed");
    assert!(done["error"].as_str().unwrap().contains("this month's 25,000 credits on the Free plan"), "{done}");
    let blocked = &done["blocked"];
    assert_eq!(blocked["credits_used"], 25_000, "{blocked}");
    assert_eq!(blocked["credits_limit"], 25_000);
    assert_eq!(blocked["fixes"][0]["action"], "upgrade");
    assert!(blocked["fixes"][0]["url"].as_str().unwrap().ends_with(&format!("/{}/billing", f.org)), "{blocked}");
    let message = blocked["message"].as_str().unwrap();
    assert!(message.contains("is out of VisualCI credits until") && message.contains("upgrade to Team"), "{message}");
    assert!(blocked["renews_at"].is_string());

    // On Team the same usage is fine.
    set_plan(f.organization_id, "team").await?;
    call(&app, TEST, t, "create_build", json!({ "commit": "def", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "2", "allow_empty": true })).await;
    assert_ne!(done["state"], "failed", "{done}");
    assert!(done["blocked"].is_null(), "{done}");
    // The build that stopped says the organization has credits again.
    let (_, first) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(first["blocked"]["resolved"], true, "{first}");
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert!(me["blocked"].is_null(), "{me}");
    Ok(())
}

#[laravel::test]
async fn staff_plan_records_usage_but_never_runs_out(app: Application) -> laravel::Result<()> {
    const TEST: &str = "staff_plan_records_usage_but_never_runs_out";
    use app::domain::credits;
    let f = fixture().await?;
    set_plan(f.organization_id, "staff").await?;
    // Far past any allowance: pack credits untouched, usage still recorded, never out of credits.
    credits::spend(f.organization_id, 50_000_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(f.organization_id).await?;
    assert_eq!(o.credits_balance, 0);
    assert_eq!(credits::used_this_month(o.id).await?, 50_000_000);
    assert!(!credits::out_of_credits(&o).await?);
    let usage = credits::usage(&o).await?;
    assert_eq!(usage["unlimited"], true);
    assert_eq!(usage["out_of_credits"], false);
    assert_eq!(usage["plan"]["id"], "staff", "{usage}");

    // Builds still finish.
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1", "allow_empty": true })).await;
    assert_ne!(done["state"], "failed", "{done}");
    Ok(())
}

#[laravel::test]
async fn team_uses_its_allowance_first_then_pack_credits_and_stops_when_both_run_out(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "team_uses_its_allowance_first_then_pack_credits_and_stops_when_both_run_out";
    use app::domain::credits;
    mid_december(&app);
    let f = fixture().await?;
    let id = f.organization_id;
    set_plan(id, "team").await?;

    // Within the allowance, pack credits aren't touched.
    assert!(credits::add_purchased_credits(id, 500_000, "packs: cs_1").await?);
    assert!(!credits::add_purchased_credits(id, 500_000, "packs: cs_1").await?);
    credits::spend(id, 900_000, "build", None, None, None).await?;
    assert_eq!(Organization::find_or_fail(id).await?.credits_balance, 500_000);

    // Past it, the rest comes from packs.
    credits::spend(id, 300_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(id).await?;
    assert_eq!(o.credits_balance, 300_000);
    assert_eq!(credits::credits_left(&o).await?, 300_000);
    assert!(!credits::out_of_credits(&o).await?);

    // With both used up (and no Stripe here to reload), finalizing fails the build and says what to do.
    credits::spend(id, 300_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(id).await?;
    assert!(credits::out_of_credits(&o).await?);
    let usage = credits::usage(&o).await?;
    assert_eq!(usage["out_of_credits"], true);
    assert_eq!(usage["pack_credits"], 0);
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1" })).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done["error"].as_str().unwrap().contains("Buy a credit pack"), "{done}");
    let actions: Vec<&str> =
        done["blocked"]["fixes"].as_array().unwrap().iter().filter_map(|f| f["action"].as_str()).collect();
    assert_eq!(actions, ["buy_pack", "turn_on_auto_buy"], "{done}");
    Ok(())
}
