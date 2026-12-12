//! `pages` in visualci.yml (sc-12360): only the pages it selects are compared. Every page is still drawn and aligned,
//! so `last` is each side's own last page and a page inserted earlier doesn't shift the rest. A pair of pages outside
//! the selection that differ is `not_compared`, not a change; those pages show as changes once they're compared again.
//! A file that compares fewer pages than its base build's hides more, so it's reviewed.

use app::models::Build;
use app::testing::fixtures;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use super::page_positions::{png, project_token, render_next, result, send_with};

fn build(commit: &str, parent: &str, config: &Value) -> Value {
    json!({ "commit": commit, "branch": "main", "parent_commits": [parent], "config": config })
}

#[laravel::test]
async fn only_the_selected_pages_are_compared(app: Application) -> laravel::Result<()> {
    Box::pin(selected(app)).await
}

async fn selected(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let config = json!({ "pages": { "**": "1,last" } });
    let colour = |n: u8| png([n * 40, 255 - n * 40, 90]);
    let fp = |c: char| c.to_string().repeat(64);

    // #1: five pages, A to E.
    send_with(&app, &token, build("c1", "c0", &config), b"%PDF-1.4 report one").await;
    let five: Vec<(Vec<u8>, String)> = (0..5u8).map(|i| (colour(i), fp(char::from(b'a' + i)))).collect();
    render(&app, &five).await;
    assert_eq!(result(1).await?.0, "added");

    // #2 puts a page in after page 1 and redraws page 3 (C), against #1: six pages, A X B C' D E. Page 1 and the last
    // page (E, on both sides) are compared and unchanged; X and C' differ but are outside "1,last".
    let mut six = five.clone();
    six[2] = (colour(6), fp('7'));
    six.insert(1, (colour(5), fp('8')));
    send_with(&app, &token, build("c2", "c1", &config), b"%PDF-1.4 report two").await;
    render(&app, &six).await;
    let (state, states) = result(2).await?;
    assert_eq!(states, ["unchanged", "not_compared", "unchanged", "not_compared", "unchanged", "unchanged"]);
    assert_eq!(state, "unchanged", "nothing selected changed");

    // #3 redraws the last page, against #1: that's selected, so it's a change.
    let mut last = five.clone();
    last[4] = (colour(5), fp('9'));
    send_with(&app, &token, build("c3", "c1", &config), b"%PDF-1.4 report three").await;
    render(&app, &last).await;
    let (state, states) = result(3).await?;
    assert_eq!(
        (state.as_str(), states),
        ("changed", ["unchanged", "unchanged", "unchanged", "unchanged", "changed"].map(String::from).to_vec())
    );

    // #4 is #2's document without `pages`: every page is compared, so the same two pages are changes.
    send_with(&app, &token, build("c4", "c1", &json!({})), b"%PDF-1.4 report four").await;
    render(&app, &six).await;
    let (state, states) = result(4).await?;
    assert_eq!(state, "changed");
    assert_eq!(states, ["unchanged", "changed", "unchanged", "changed", "unchanged", "unchanged"]);

    // #5 follows #2 with `pages` taken out. #2 was compared with #1, so #5 is too: #2's left-out pages show as changes
    // now, rather than passing as #2's.
    send_with(&app, &token, build("c5", "c2", &json!({})), b"%PDF-1.4 report five").await;
    render(&app, &six).await;
    let (state, states) = result(5).await?;
    assert_eq!(state, "changed", "#2's unseen changes show once compared");
    assert_eq!(states, ["unchanged", "changed", "unchanged", "changed", "unchanged", "unchanged"]);
    reviewed(&five_build().await?).await
}

async fn five_build() -> laravel::Result<Build> {
    Ok(Build::query().filter(Build::number.eq(1)).first().await?.expect("build #1"))
}

/// Fewer pages for some glob hides more than the base build's settings; more pages, or none set (every page), doesn't.
async fn reviewed(with: &Build) -> laravel::Result<()> {
    let project = app::models::Project::find_or_fail(with.project_id).await?;
    let settings_of = |config: Value| {
        let mut b = with.clone();
        b.config = Some(config);
        b
    };
    let (none, wide, narrow, glob) = (
        settings_of(json!({})),
        settings_of(json!({ "pages": "1-5,last" })),
        settings_of(json!({ "pages": "1-3" })),
        settings_of(json!({ "pages": { "**": "1-5,last", "reports/**": "1" } })),
    );
    let s = |b: &Build| app::domain::build_settings::BuildSettings::new(&project, b).expect("validates");
    let (none, wide, narrow, glob) = (s(&none), s(&wide), s(&narrow), s(&glob));
    assert!(wide.hides_more_than(&none), "every page to some");
    assert!(narrow.hides_more_than(&wide), "the last page dropped");
    assert!(!wide.hides_more_than(&narrow), "more pages");
    assert!(!none.hides_more_than(&narrow), "every page again");
    assert!(glob.hides_more_than(&wide), "reports narrowed");
    assert!(!wide.hides_more_than(&glob), "the narrower entry removed: reports get more pages");
    assert_eq!(glob.review_settings()["pages"], json!({ "**": "1-5,last", "reports/**": "1" }));
    Ok(())
}

async fn render(app: &Application, pages: &[(Vec<u8>, String)]) {
    let list: Vec<(&[u8], &str)> = pages.iter().map(|(p, f)| (p.as_slice(), f.as_str())).collect();
    render_next(app, &list).await;
}
