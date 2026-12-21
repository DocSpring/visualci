//! A GitHub merge queue's builds carry their queued pull requests' approvals (`domain::merge_queue`): a group of pull
//! requests whose changes were each approved on its pull request passes without a second review, and a change none of
//! them approved still waits for one.

use app::models::Build;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{GREEN, RED, World, review_as, reviewer, snapshot, states, world};

const BLUE: [u8; 3] = [0, 0, 255];

/// A merge queue entry's branch for pull request `pr`.
fn queue(pr: i32) -> String {
    format!("gh-readonly-queue/main/pr-{pr}-{}", "a".repeat(40))
}

/// A finished CI build of pull request `pr` from `branch` into main.
async fn pr_build(
    w: &World,
    app: &Application,
    pr: i32,
    commit: &str,
    branch: &str,
    files: &[(&str, [u8; 3])],
) -> Build {
    let id = Box::pin(w.start(app, commit, branch, Some(("main", Some(pr))), &["m1", "m0"], files, json!({}))).await;
    Box::pin(w.finish(app, &id)).await
}

/// Main's build, then pull request 5 (adds a page) and pull request 6 (changes the home page), each approved by Ada on
/// its pull request.
async fn two_approved_prs(app: &Application) -> laravel::Result<World> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let a = pr_build(&w, app, 5, "a1", "feat-a", &[("web/home", RED), ("web/a", GREEN)]).await;
    review_as(a, Some(ada.id), "approve", &[]).await?;
    let b = pr_build(&w, app, 6, "b1", "feat-b", &[("web/home", BLUE)]).await;
    review_as(b, Some(ada.id), "approve", &[]).await?;
    Ok(w)
}

#[laravel::test]
async fn a_merge_queue_build_carries_its_pull_requests_approvals(app: Application) -> laravel::Result<()> {
    Box::pin(queued(app)).await
}

async fn queued(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;

    // The queue's first entry is main with pull request 5: its new page carries 5's approval
    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q1, "web/a").await?.review.as_deref(), Some("approved"));
    assert_eq!(q1.review_state, "approved", "nothing waits for a second review");
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&q1, &w.project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("success"));
    assert!(check.summary.contains("approved on its pull request by Ada"), "{}", check.summary);

    // The second entry adds pull request 6 on top of the first: it compares with the first entry's build (its parent
    // commit), where 5's page is already approved, and 6's change carries 6's approval
    let q2 = w.build(&app, "q2", &queue(6), &["q1", "m1", "m0"], &[("web/home", BLUE), ("web/a", GREEN)]).await;
    let home = snapshot(&q2, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", Some("approved")));
    assert_eq!(snapshot(&q2, "web/a").await?.state, "unchanged");
    assert_eq!(q2.review_state, "approved");

    // A change no queued pull request approved as it is (the home page in yet another colour) waits for review
    let q3 = w.build(&app, "q3", &queue(6), &["q1", "m1", "m0"], &[("web/home", GREEN), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q3, "web/home").await?.review, None);
    assert_eq!(q3.review_state, "pending");
    Ok(())
}

/// Main's build with web/a, and pull request 5's build without it (removed), not reviewed yet; Ada reviews.
async fn removed_on_pr(app: &Application) -> laravel::Result<(World, app::models::User, Build)> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    let pr = pr_build(&w, app, 5, "a1", "feat-a", &[("web/home", RED)]).await;
    Ok((w, ada, pr))
}

/// A removal approved on the pull request carries into its merge queue build like any other change: the same snapshot
/// removed over the same base (#581: an approved removal came back waiting, so the queue waited on a second review).
/// A removal over a different base doesn't carry.
#[laravel::test]
async fn a_merge_queue_build_carries_an_approved_removal(app: Application) -> laravel::Result<()> {
    Box::pin(removal_carried(app)).await
}

async fn removal_carried(app: Application) -> laravel::Result<()> {
    let (w, ada, pr) = removed_on_pr(&app).await?;
    assert_eq!(snapshot(&pr, "web/a").await?.state, "removed");
    let pr = review_as(pr, Some(ada.id), "approve", &[]).await?;

    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", RED)]).await;
    let a = snapshot(&q1, "web/a").await?;
    assert_eq!((a.state.as_str(), a.review.as_deref()), ("removed", Some("approved")));
    assert_eq!(q1.review_state, "approved", "nothing waits for a second review");
    let carried = app::domain::carried_approvals::summary(q1.id).await?.unwrap_or_default();
    assert!(carried.starts_with("1 change approved on its pull request by Ada"), "{carried}");

    // Main moved on and its web/a is another version now, approved: removing that one is a change nobody approved
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED), ("web/a", BLUE)]).await;
    review_as(m2, Some(ada.id), "approve", &[]).await?;
    let requeued = format!("gh-readonly-queue/main/pr-5-{}", "b".repeat(40));
    let q2 = w.build(&app, "q2", &requeued, &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    let a = snapshot(&q2, "web/a").await?;
    assert_eq!((a.state.as_str(), a.review.as_deref()), ("removed", None));
    // It says why, as a change does (#581's build 3864 waited with no word on its removal)
    let hint = app::domain::not_carried::of_build(&q2).await?.remove(&a.id).expect("a hint");
    assert_eq!(hint.reason, "base");
    assert_eq!(hint.label, format!("PR #5's approval didn't carry over: main changed this after build #{}", pr.number));
    Ok(())
}

/// A removal approved on the pull request and then rejected there doesn't carry: the queue build waits for review.
#[laravel::test]
async fn a_rejected_removal_doesnt_carry_into_the_queue(app: Application) -> laravel::Result<()> {
    Box::pin(removal_rejected(app)).await
}

async fn removal_rejected(app: Application) -> laravel::Result<()> {
    let (w, ada, pr) = removed_on_pr(&app).await?;
    let pr = review_as(pr, Some(ada.id), "approve", &[]).await?;
    let pr = review_as(pr, Some(ada.id), "reject", &["web/a"]).await?;

    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", RED)]).await;
    let a = snapshot(&q1, "web/a").await?;
    assert_eq!((a.state.as_str(), a.review.as_deref()), ("removed", None));
    assert_eq!(q1.review_state, "pending");
    let hint = app::domain::not_carried::of_build(&q1).await?.remove(&a.id).expect("a hint");
    assert_eq!((hint.reason, hint.label), ("rejected", format!("PR #5 rejected this in build #{}", pr.number)));
    Ok(())
}

/// Another branch's build of the same content never carries: only the queued pull requests' approvals count.
#[laravel::test]
async fn a_merge_queue_build_ignores_pull_requests_that_arent_queued(app: Application) -> laravel::Result<()> {
    Box::pin(not_queued(app)).await
}

async fn not_queued(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let other = pr_build(&w, &app, 8, "c1", "feat-c", &[("web/home", RED), ("web/a", GREEN)]).await;
    review_as(other, Some(ada.id), "approve", &[]).await?;
    let q = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q, "web/a").await?.review, None, "pull request 8 isn't in the queue");
    assert_eq!(q.review_state, "pending");
    Ok(())
}

/// The group's earlier entries count while their own builds still run: the second entry compares with main (the first
/// entry's build hasn't finished), and pull request 5's change, found through the first entry's commit, carries too.
#[laravel::test]
async fn a_merge_queue_build_carries_its_earlier_entries_approvals(app: Application) -> laravel::Result<()> {
    Box::pin(earlier_entries(app)).await
}

async fn earlier_entries(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    // The first entry's build has started, not finished
    let files = [("web/home", RED), ("web/a", GREEN)];
    Box::pin(w.start(&app, "q1", &queue(5), None, &["m1", "m0"], &files, json!({}))).await;
    let q2 = w.build(&app, "q2", &queue(6), &["q1", "m1", "m0"], &[("web/home", BLUE), ("web/a", GREEN)]).await;
    let new = snapshot(&q2, "web/a").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", Some("approved")));
    assert_eq!(snapshot(&q2, "web/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(q2.review_state, "approved");
    Ok(())
}

/// A group that has merged is no part of the next one: main sits at its last commit, and the next group's walk back
/// through parent commits stops there, so pull request 5's branch isn't one pull request 7's entry carries from (its
/// approvals reached main when it merged).
#[laravel::test]
async fn a_merge_queue_build_stops_at_a_merged_group(app: Application) -> laravel::Result<()> {
    Box::pin(merged_group(app)).await
}

async fn merged_group(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let files = [("web/home", RED), ("web/a", GREEN)];
    Box::pin(w.start(&app, "q1", &queue(5), None, &["m1", "m0"], &files, json!({}))).await;
    let q2 = w.build(&app, "q2", &queue(6), &["q1", "m1", "m0"], &files).await;
    let walked = app::domain::merge_queue::source_branches(&q2).await?;
    assert!(walked.contains(&"feat-a".to_string()), "before the merge: {walked:?}");
    app::domain::baselines::record_merge(w.project.id, "feat-a", "main", "q1", Some("a1")).await?;
    let walked = app::domain::merge_queue::source_branches(&q2).await?;
    assert_eq!(walked, vec![queue(6), "feat-b".to_string()], "pull request 5 merged in an earlier group");
    Ok(())
}

/// A change rejected in the queue stays rejected: the queue's next build of it doesn't carry the pull request's
/// approval over the rejection.
#[laravel::test]
async fn a_rejection_in_the_merge_queue_blocks_the_carry(app: Application) -> laravel::Result<()> {
    Box::pin(rejected_in_queue(app)).await
}

async fn rejected_in_queue(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let files = [("web/home", RED), ("web/a", GREEN)];
    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &files).await;
    review_as(q1, None, "reject", &["web/a"]).await?;
    let again = w.build(&app, "q1b", &queue(5), &["m1", "m0"], &files).await;
    assert_eq!(snapshot(&again, "web/a").await?.review, None);
    Ok(())
}

/// A change approved only on a merge queue's build counts for `matching` as its pull request's once the queue's commit
/// is on main: a pull request made before it merged, whose CI ran on GitHub's merge with main (so it shows that
/// change against its older baseline), matches it (build #3162 and PR #411's queue build #3099, 8 Dec 2026).
#[laravel::test]
async fn a_change_approved_in_the_merge_queue_matches_once_it_has_merged(app: Application) -> laravel::Result<()> {
    Box::pin(matched_from_queue(app)).await
}

async fn matched_from_queue(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Pull request 7 turns the home page blue, approved only in the queue
    pr_build(&w, &app, 7, "c1", "feat-c", &[("web/home", BLUE)]).await;
    let q1 = w.build(&app, "q1", &queue(7), &["m1", "m0"], &[("web/home", BLUE)]).await;
    review_as(q1.clone(), Some(ada.id), "approve", &[]).await?;
    let matched = |b: &Build| {
        let id = b.id;
        async move { app::domain::matching::of_build(id).await }
    };

    // Pull request 8 was made from m1; its CI ran on its merge with main, so it shows 7's change too. While the queue's
    // commit isn't on main, nothing matches
    let early = pr_build(&w, &app, 8, "d1", "feat-d", &[("web/home", BLUE)]).await;
    assert_eq!(snapshot(&early, "web/home").await?.state, "changed");
    assert!(matched(&early).await?.is_empty(), "the queue hasn't merged");

    // Main builds the queue's commit: the change matches 7's approval in the queue, named for pull request 7
    w.build(&app, "q1", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    let later = pr_build(&w, &app, 8, "d2", "feat-d", &[("web/home", BLUE)]).await;
    let home = snapshot(&later, "web/home").await?;
    assert_eq!((home.state.as_str(), home.matches_build_id), ("changed", Some(q1.id)));
    let m = matched(&later).await?.remove(&home.id).expect("a match");
    assert_eq!((m.pr_number, m.label.as_str()), (Some(7), "matches PR #7's approved change"));
    Ok(())
}

/// Main builds only a queue group's last commit, whose build carries the earlier entries' approvals: a match through it
/// names the pull request whose review approved the change, not the group's last one.
#[laravel::test]
async fn a_match_through_a_queue_group_names_the_pull_request_that_made_the_change(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(matched_through_group(app)).await
}

async fn matched_through_group(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Pull request 5 turns the home page blue; pull request 6 adds a page. Each approved on its pull request
    let fifth = pr_build(&w, &app, 5, "a1", "feat-a", &[("web/home", BLUE)]).await;
    review_as(fifth.clone(), Some(ada.id), "approve", &[]).await?;
    let sixth = pr_build(&w, &app, 6, "b1", "feat-b", &[("web/home", RED), ("web/b", GREEN)]).await;
    review_as(sixth, Some(ada.id), "approve", &[]).await?;
    // The group's second entry, 6's, is built before the first finished: it shows 5's change too, carried from 5
    let both = [("web/home", BLUE), ("web/b", GREEN)];
    Box::pin(w.start(&app, "q1", &queue(5), None, &["m1", "m0"], &[("web/home", BLUE)], json!({}))).await;
    let q2 = w.build(&app, "q2", &queue(6), &["q1", "m1", "m0"], &both).await;
    assert_eq!(snapshot(&q2, "web/home").await?.review.as_deref(), Some("approved"), "carried from pull request 5");
    // Main builds only the group's last commit
    w.build(&app, "q2", "main", &["q1", "m1", "m0"], &both).await;

    // Pull request 9, made from m1, shows 5's home page: the match names 5, not the group's last entry
    let ours = pr_build(&w, &app, 9, "e1", "feat-e", &[("web/home", BLUE)]).await;
    let home = snapshot(&ours, "web/home").await?;
    assert_eq!(home.matches_build_id, Some(fifth.id));
    let m = app::domain::matching::of_build(ours.id).await?.remove(&home.id).expect("a match");
    assert_eq!(m.label, "matches PR #5's approved change");
    Ok(())
}

/// Main's build of a queue group's commit can finish before anyone reviews the queue build: approving the queue build
/// settles it, as it settles the pull request builds on top (`inherited::settle_on_approval`).
#[laravel::test]
async fn approving_a_queue_build_settles_mains_build_of_the_same_commit(app: Application) -> laravel::Result<()> {
    Box::pin(same_commit(app)).await
}

async fn same_commit(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Nobody approved the change on its pull request, so the queue build waits; the group lands and main builds it
    let q = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(q.review_state, "pending");
    let main = w.build(&app, "q1", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(main.review_state, "pending");
    let q = review_as(q, Some(ada.id), "approve", &[]).await?;
    assert_eq!(app::domain::inherited::settle_on_approval(&q).await?, vec![main.id]);
    let main = Build::find_or_fail(main.id).await?;
    assert_eq!(main.review_state, "approved");
    assert_eq!(snapshot(&main, "web/home").await?.review.as_deref(), Some("approved"));
    Ok(())
}

/// A merge queue entry's build that waits for review says so on its pull request's comment (`forge::queue_notice`):
/// with no pull request of its own it posted nowhere, and a queue group's builds waited unseen until the queue timed
/// out (8 Dec 2026). Approved, the line goes.
#[laravel::test]
async fn a_queue_entry_waiting_for_review_says_so_on_its_pull_request(app: Application) -> laravel::Result<()> {
    Box::pin(queue_notice(app)).await
}

async fn queue_notice(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let q = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(q.review_state, "pending");
    let lines = app::forge::queue_notice::lines(&w.project, &org, 5).await?;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with(&format!("**Merge queue** · [build #{}](", q.number)), "{}", lines[0]);
    assert!(lines[0].ends_with(
        "1 change · waiting for review: this pull request's queue entry can't merge until someone reviews it."
    ));
    assert!(app::forge::queue_notice::lines(&w.project, &org, 6).await?.is_empty(), "another pull request's entry");
    // It goes above the comment's footer
    let body = app::forge::queue_notice::with_queue(visualci_report::comment::render(&[], "PR"), &lines);
    assert!(
        body.ends_with(&format!(
            "{}\n\n<sub>Updated as builds change. Agents can review with VisualCI's MCP tools.</sub>",
            lines[0]
        )),
        "{body}"
    );

    review_as(q, Some(ada.id), "approve", &[]).await?;
    assert!(app::forge::queue_notice::lines(&w.project, &org, 5).await?.is_empty());
    Ok(())
}

/// An older commit's build still pending on a branch whose newer build completed waits for nobody: the waiting lists
/// leave it out (`builds::replaced`).
#[laravel::test]
async fn a_build_replaced_by_a_newer_one_leaves_the_waiting_list(app: Application) -> laravel::Result<()> {
    Box::pin(replaced(app)).await
}

async fn replaced(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let old = pr_build(&w, &app, 6, "b2", "feat-b", &[("web/home", GREEN)]).await;
    assert_eq!(old.review_state, "pending");
    let waiting = |builds: Vec<Build>| builds.into_iter().map(|b| b.number).collect::<Vec<_>>();
    let before = app::domain::builds::recent_in_state(w.project.id, None, true, None, 100).await?;
    assert_eq!(waiting(before), [old.number]);
    // The branch is pushed again, back to what 6 approved: the old build no longer waits
    let new = pr_build(&w, &app, 6, "b3", "feat-b", &[("web/home", BLUE)]).await;
    assert_ne!(new.review_state, "pending");
    let after = app::domain::builds::recent_in_state(w.project.id, None, true, None, 100).await?;
    assert!(after.is_empty(), "{:?}", waiting(after));
    Ok(())
}

/// Main's builds nobody reviewed, each against the first one: the older ones read as covered by the newest, which waits
/// in their place, and approving it settles them (netizencrane's main builds 5, 7 and 9 behind 11, 21 Dec 2026).
#[laravel::test]
async fn older_unreviewed_builds_read_as_covered_by_the_newest(app: Application) -> laravel::Result<()> {
    Box::pin(covered_by_newest(app)).await
}

async fn covered_by_newest(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m0", "main", &[], &[("web/home", RED)]).await;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", GREEN)]).await;
    assert_eq!(m1.review_state, "pending");
    // A newer build whose snapshots failed asks nobody for a review: it doesn't take m1's place
    let failed = w.build(&app, "m1b", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let failed = failed.id;
    laravel::db::query!(
        "UPDATE builds SET conclusion = 'failed', review_state = 'none', updated_at = now() WHERE id = {failed}"
    )
    .update()
    .await?;
    assert_eq!(app::domain::waiting::replaced_by(std::slice::from_ref(&m1)).await?.get(&m1.id), None);
    let m2 = w.build(&app, "m2", "main", &["m1b", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(m2.review_state, "pending");
    let covered = app::domain::waiting::replaced_by(&[m1.clone(), m2.clone()]).await?;
    assert_eq!(covered.get(&m1.id), Some(&m2.number), "{covered:?}");
    assert_eq!(covered.get(&m2.id), None, "the newest waits for review itself");
    // Approved as the web app and the MCP server do: the review, then the older builds it covers
    let m2 = review_as(m2, Some(ada.id), "approve", &[]).await?;
    assert_eq!(app::domain::reviews::supersede_older(&m2).await?, [m1.id]);
    let m1 = Build::find_or_fail(m1.id).await?;
    assert_eq!(m1.review_state, "superseded");
    assert!(app::domain::waiting::replaced_by(&[m1]).await?.is_empty(), "a settled build isn't covered");
    Ok(())
}

/// A queue into another branch than the default one compares with that branch (the CLI sends no pull request or base
/// branch for a merge group's run, so the queue branch's name says it).
#[laravel::test]
async fn a_merge_queue_into_a_release_branch_compares_with_that_branch(app: Application) -> laravel::Result<()> {
    Box::pin(into_release(app)).await
}

async fn into_release(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // release/v2 has its own approved home page.
    let r1 = w.build(&app, "r1", "release/v2", &["m1", "m0"], &[("web/home", GREEN)]).await;
    review_as(r1, Some(ada.id), "approve", &[]).await?;
    // Its queue's entry has the same home page: nothing changed against release/v2, whatever main has.
    let queue = format!("gh-readonly-queue/release/v2/pr-7-{}", "b".repeat(40));
    let q = w.build(&app, "q1", &queue, &["r1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(snapshot(&q, "web/home").await?.state, "unchanged");
    assert_eq!(q.conclusion.as_deref(), Some("unchanged"));
    // main then approves a blue home page, after release/v2 branched. A queue entry with that page is a change against
    // release/v2: main's approval isn't in its history, so it doesn't pass as one of main's (compare.rs's exact-match
    // passes take the same base as baselines::base_branch).
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    review_as(m2, Some(ada.id), "approve", &[]).await?;
    let queue = format!("gh-readonly-queue/release/v2/pr-8-{}", "c".repeat(40));
    let q = w.build(&app, "q2", &queue, &["r1", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(snapshot(&q, "web/home").await?.state, "changed");
    Ok(())
}

/// A review note left open on a queued pull request's branch (sc-11779) holds that branch's builds, never its merge
/// queue build: the queue carries the pull request's approvals as before.
#[laravel::test]
async fn a_pull_request_s_review_note_doesnt_hold_its_merge_queue_build(app: Application) -> laravel::Result<()> {
    Box::pin(noted_in_queue(app)).await
}

async fn noted_in_queue(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let project_id = w.project.id;
    laravel::db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name) \
         VALUES (gen_random_uuid(), {project_id}, 'feat-a', '')"
    )
    .insert()
    .await?;
    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q1, "web/a").await?.review.as_deref(), Some("approved"));
    assert_eq!(q1.review_state, "approved");
    Ok(())
}

/// Pull request 6 (the home page in blue, approved by Ada over main's red) merged at commit q6. Then pull request 7's
/// queue entry at q7, on top of it, showed the home page in green and was approved, and merged: an approval on its
/// queue branch, not main's (builds #4928, then #4936 and #4937, 10 Dec 2026).
async fn merged_then_other_content(app: &Application) -> laravel::Result<(World, app::models::User)> {
    let w = two_approved_prs(app).await?;
    // Ada, who approved pull request 6
    let pid = w.project.id;
    let approver: Option<i64> =
        laravel::db::query!("SELECT approved_by FROM baselines WHERE project_id = {pid} AND branch = 'feat-b' LIMIT 1")
            .scalar::<Option<i64>>()
            .await?
            .flatten();
    let ada = app::models::User::find_or_fail(approver.expect("pull request 6 was approved")).await?;
    app::domain::baselines::record_merge(w.project.id, "feat-b", "main", "q6", Some("b1")).await?;
    let q7 = w.build(app, "q7", &queue(7), &["q6", "m1", "m0"], &[("web/home", GREEN)]).await;
    review_as(q7, Some(ada.id), "approve", &[]).await?;
    // Pull request 7 merged at q7 too, so later queue entries don't count its queue branch as theirs
    app::domain::baselines::record_merge(w.project.id, "feat-c", "main", "q7", None).await?;
    Ok((w, ada))
}

#[laravel::test]
async fn a_merged_pull_requests_approved_content_carries_over_an_older_base(app: Application) -> laravel::Result<()> {
    Box::pin(merged_content(app)).await
}

async fn merged_content(app: Application) -> laravel::Result<()> {
    let (w, _) = merged_then_other_content(&app).await?;
    // The next queue entry and main's build of q7 compare with q7's green: blue is what pull request 6 approved and
    // merged, so it carries, though 6's reviewer saw it over red
    let q8 = w.build(&app, "q8", &queue(8), &["q7", "q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&q8, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", Some("approved")));
    assert_eq!(q8.review_state, "approved");
    let main = w.build(&app, "q7", "main", &["q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&main, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", Some("approved")));
    // Content pull request 6 never approved still waits
    let other = w.build(&app, "q9", &queue(9), &["q7", "q6", "m1", "m0"], &[("web/home", [9, 9, 9])]).await;
    assert_eq!(snapshot(&other, "web/home").await?.review, None);
    assert_eq!(other.review_state, "pending");
    Ok(())
}

#[laravel::test]
async fn a_merged_pull_requests_content_doesnt_carry_once_main_approved_another(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(main_moved_on(app)).await
}

async fn main_moved_on(app: Application) -> laravel::Result<()> {
    let (w, ada) = merged_then_other_content(&app).await?;
    // Main's build of q7 takes blue (carried), then main approves green over it after the merge
    w.build(&app, "q7", "main", &["q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let m2 = w.build(&app, "m2", "main", &["q7", "q6", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(snapshot(&m2, "web/home").await?.state, "changed");
    review_as(m2, Some(ada.id), "approve", &[]).await?;
    // Going back to blue is a change to review: main's newer approval of green stands
    let q8 = w.build(&app, "q8", &queue(8), &["m2", "q7", "q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&q8, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review), ("changed", None));
    Ok(())
}

#[laravel::test]
async fn a_merged_approval_over_a_version_main_moved_past_still_waits(app: Application) -> laravel::Result<()> {
    Box::pin(moved_before_merge(app)).await
}

/// Pull request 6 approved blue over main's red; before it merged, main approved green at m2 (a flaky variant, say:
/// main build #4933 between #718's approval and its merge, 10 Dec 2026). Blue merged over a version main had moved
/// past, so nobody compared it with main's green: the queue's later build waits for review.
async fn moved_before_merge(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let pid = w.project.id;
    let approver: Option<i64> =
        laravel::db::query!("SELECT approved_by FROM baselines WHERE project_id = {pid} AND branch = 'feat-b' LIMIT 1")
            .scalar::<Option<i64>>()
            .await?
            .flatten();
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(snapshot(&m2, "web/home").await?.state, "changed");
    review_as(m2, approver, "approve", &[]).await?;
    app::domain::baselines::record_merge(pid, "feat-b", "main", "q6", Some("b1")).await?;
    let q7 = w.build(&app, "q7", &queue(7), &["q6", "m2", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&q7, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review), ("changed", None));
    assert_eq!(q7.review_state, "pending");
    Ok(())
}

#[laravel::test]
async fn a_fork_pull_requests_build_never_takes_a_merged_approval(app: Application) -> laravel::Result<()> {
    Box::pin(fork_after_merge(app)).await
}

/// After pull request 6's blue merged, a pull request's build with the same blue over q7's green takes 6's approval,
/// but a fork pull request's build with it waits for a person: its images come from code nobody reviewed.
async fn fork_after_merge(app: Application) -> laravel::Result<()> {
    let (w, _) = merged_then_other_content(&app).await?;
    let parents = ["q7", "q6", "m1", "m0"];
    let own = w.build_into(&app, "c1", "feat-own", "main", &parents, &[("web/home", BLUE)]).await;
    assert_eq!(snapshot(&own, "web/home").await?.review.as_deref(), Some("approved"));
    // Fork builds spend only the open source pool
    let pid = w.project.id;
    laravel::db::query!("UPDATE projects SET public = true, open_source = true WHERE id = {pid}").update().await?;
    let id = Box::pin(w.start(
        &app,
        "d1",
        "someone:fix",
        Some(("main", Some(9))),
        &parents,
        &[("web/home", BLUE)],
        json!({}),
    ))
    .await;
    laravel::db::query!("UPDATE builds SET from_fork = true WHERE pid = {id}::UUID").update().await?;
    let fork = Box::pin(w.finish(&app, &id)).await;
    let home = snapshot(&fork, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review), ("changed", None));
    assert_eq!(fork.review_state, "pending");
    Ok(())
}

#[laravel::test]
async fn a_skipped_queue_build_doesnt_hide_an_earlier_queue_entry_s_merged_approval(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(skipped_queue_anchor(app)).await
}

/// Pull request 6 (the home page blue, approved over main's red) is the queue's first entry, at q6. Pull request 7's
/// entry on top of it, at q7, skips its suite before 6 has merged: it copies main's red, and passes as unchanged. Then
/// 6 merges at q6, and main's build of q7, which runs, anchors on 7's entry at its own commit: blue is 6's merged
/// approval, not a change (fleetlayer's iOS builds #3400 and #3467, 10 Dec 2026).
async fn skipped_queue_anchor(app: Application) -> laravel::Result<()> {
    let w = two_approved_prs(&app).await?;
    let entry = w.skipped(&app, "q7", &queue(7), &["q6", "m1", "m0"]).await;
    assert_eq!(entry.review_state, "auto_approved", "the skipped entry passes with main's red");
    app::domain::baselines::record_merge(w.project.id, "feat-b", "main", "q6", Some("b1")).await?;
    let main = w.build(&app, "q7", "main", &["q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(main.base_build_id, Some(entry.id), "main's build anchors on the skipped entry");
    assert_eq!(snapshot(&main, "web/home").await?.state, "unchanged", "{:?}", states(&main).await?);
    Ok(())
}

/// A new suite's merge queue build: main has no build of it, and its pull request's first build was approved as it was
/// sent (nothing to compare with). The queue build has no pull request, so it isn't approved as sent itself, and it
/// carries that first build's baseline for the same content instead of asking for the same review again (renderer
/// build #6437 over #914's #6426, 14 Dec 2026). Other content, or content rejected since, waits for review.
#[laravel::test]
async fn a_merge_queue_build_carries_a_new_suites_first_build(app: Application) -> laravel::Result<()> {
    Box::pin(first_build_carried(app)).await
}

async fn first_build_carried(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let pr = pr_build(&w, &app, 5, "a1", "feat-a", &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(pr.review_state, "auto_approved", "a pull request's first build, with nothing to compare");

    let q1 = w.build(&app, "q1", &queue(5), &["m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(states(&q1).await?, vec![("web/a".into(), "added".into()), ("web/home".into(), "added".into())]);
    assert_eq!(snapshot(&q1, "web/a").await?.review.as_deref(), Some("approved"));
    assert_eq!(q1.review_state, "approved", "nothing waits for a second review");
    let carried = app::domain::carried_approvals::summary(q1.id).await?.unwrap_or_default();
    assert_eq!(carried, "2 changes: the baseline its pull request's first build set.");

    // A later group of its own (another queue branch, nothing to compare with either): content the first build didn't
    // send waits
    let group = |c: &str| format!("gh-readonly-queue/main/pr-5-{}", c.repeat(40));
    let q2 = w.build(&app, "q2", &group("b"), &["m0"], &[("web/home", BLUE), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q2, "web/home").await?.review, None);
    assert_eq!(snapshot(&q2, "web/a").await?.review.as_deref(), Some("approved"));
    assert_eq!(q2.review_state, "pending");

    // So does content rejected on the pull request since
    review_as(pr, Some(ada.id), "reject", &["web/a"]).await?;
    let q3 = w.build(&app, "q3", &group("c"), &["m0"], &[("web/home", RED), ("web/a", GREEN)]).await;
    assert_eq!(snapshot(&q3, "web/a").await?.review, None);
    assert_eq!(snapshot(&q3, "web/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(q3.review_state, "pending");
    Ok(())
}
