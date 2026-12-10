//! A merge queue build's text snapshot settles by composition (`domain::composition_text`) when its change is exactly
//! its pull request's approved hunks, applied over a base the other pull request already changed: two pull requests
//! that each added to one MCP tool list (queue build #5070, 10 Dec 2026). Two pull requests changing the same lines,
//! or a line nobody approved, waits for a person.

use app::models::Build;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, review_as, reviewer, snapshot, world};

const NAMES: [&str; 12] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];

/// A JSON tool list, one tool per line group, with these names in place of `NAMES` at the given positions.
fn tools(renamed: &[(usize, &str)]) -> String {
    let mut names = NAMES.to_vec();
    for &(i, n) in renamed {
        names[i] = n;
    }
    let items: Vec<String> = names.iter().map(|n| format!("    {{\n      \"name\": \"{n}\"\n    }}")).collect();
    format!("{{\n  \"tools\": [\n{}\n  ]\n}}", items.join(",\n"))
}

async fn build(w: &World, app: &Application, at: (&str, &str), pr: Option<i32>, parents: &[&str], text: &str) -> Build {
    let (commit, branch) = at;
    let mut body = json!({ "commit": commit, "branch": branch, "parent_commits": parents });
    if let Some(pr) = pr {
        body["base_branch"] = json!("main");
        body["pr_number"] = json!(pr);
    }
    Box::pin(w.texts(app, body, &[("mcp/tools.json", text)])).await
}

/// Main at m1, pull request 5 (renames b) and 6 (`sixth`) from m1, each approved; then 5 merged as m2, approved.
async fn merged_one(app: &Application, sixth: &[(usize, &str)]) -> laravel::Result<World> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    build(&w, app, ("m1", "main"), None, &["m0"], &tools(&[])).await;
    for (pr, commit, branch, renamed) in [(5, "a1", "feat-a", &[(1, "b2")][..]), (6, "b1", "feat-b", sixth)] {
        let b = build(&w, app, (commit, branch), Some(pr), &["m1", "m0"], &tools(renamed)).await;
        assert_eq!(snapshot(&b, "mcp/tools.json").await?.state, "changed");
        review_as(b, Some(ada.id), "approve", &[]).await?;
    }
    let m2 = build(&w, app, ("m2", "main"), None, &["m1", "m0"], &tools(&[(1, "b2")])).await;
    review_as(m2, Some(ada.id), "approve", &[]).await?;
    Ok(w)
}

/// Pull request 6's queue build over m2, with `text`.
async fn queued(w: &World, app: &Application, text: &str) -> laravel::Result<app::models::Snapshot> {
    let branch = format!("gh-readonly-queue/main/pr-6-{}", "c".repeat(40));
    let q = build(w, app, ("q6", &branch), None, &["m2", "m1", "m0"], text).await;
    snapshot(&q, "mcp/tools.json").await
}

#[laravel::test]
async fn two_prs_editing_different_parts_of_one_json_settle(app: Application) -> laravel::Result<()> {
    Box::pin(async {
        let w = merged_one(&app, &[(10, "k2")]).await?;
        let s = queued(&w, &app, &tools(&[(1, "b2"), (10, "k2")])).await?;
        assert_eq!((s.state.as_str(), s.review.as_deref()), ("changed", Some("approved")));
        let composed = app::domain::composition::of_snapshot(&s).expect("settled by composition");
        assert_eq!(composed["prs"], json!([6]));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_prs_changing_the_same_lines_wait(app: Application) -> laravel::Result<()> {
    Box::pin(async {
        // 6 renamed b too: the queue build shows its b3 over 5's b2, which nobody approved
        let w = merged_one(&app, &[(1, "b3")]).await?;
        let s = queued(&w, &app, &tools(&[(1, "b3")])).await?;
        assert_eq!((s.state.as_str(), s.review.as_deref()), ("changed", None));
        assert!(app::domain::composition::of_snapshot(&s).is_none());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_prs_changing_neighbouring_lines_wait(app: Application) -> laravel::Result<()> {
    Box::pin(async {
        // c, right after 5's b: 6's hunk is found by its context, which 5 changed
        let w = merged_one(&app, &[(2, "c2")]).await?;
        let s = queued(&w, &app, &tools(&[(1, "b2"), (2, "c2")])).await?;
        assert_eq!((s.state.as_str(), s.review.as_deref()), ("changed", None));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_approved_hunk_plus_an_unapproved_line_waits(app: Application) -> laravel::Result<()> {
    Box::pin(async {
        let w = merged_one(&app, &[(10, "k2")]).await?;
        let s = queued(&w, &app, &tools(&[(1, "b2"), (7, "h2"), (10, "k2")])).await?;
        assert_eq!((s.state.as_str(), s.review.as_deref()), ("changed", None));
        assert!(app::domain::composition::of_snapshot(&s).is_none());
        Ok(())
    })
    .await
}
