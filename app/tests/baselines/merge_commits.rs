//! What a merge commit's build takes from the pull requests merged at it: their unreviewed changes, their removals and
//! failures, their approvals (late ones too), and only what each one changed, up to its head commit.

use super::*;

/// A pull request merged with changes nobody reviewed (its branch deleted, its build closed), and the base branch's CI
/// at the merge commit skipped the jobs, their inputs unchanged since they ran on the pull request (a subset build that
/// sends nothing). The base branch's build takes their snapshots from the pull request's newest build and compares them
/// with its own baseline, so the changes wait for a review there instead of the old baseline silently standing (DocSpring
/// PR #1326: build 159 came out unchanged while every later branch showed the three changes).
#[laravel::test]
async fn a_merge_commit_build_that_skipped_the_jobs_shows_the_pull_requests_unreviewed_changes(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(merged_unreviewed(app)).await
}

async fn merged_unreviewed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m1.review_state, "auto_approved");
    let f1 = w
        .build_into(
            &app,
            "f1",
            "feature",
            "main",
            &["m1", "m0"],
            &[("web/home", GREEN), ("web/about", RED), ("web/new", BLUE)],
        )
        .await;
    assert_eq!(f1.review_state, "pending");
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    app::domain::builds::close_branch(w.project.id, "feature", "the branch was deleted").await?;

    // main at the merge commit: CI ran none of the jobs, and says so.
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "unchanged".into()),
            ("web/home".into(), "changed".into()),
            ("web/new".into(), "added".into())
        ]
    );
    assert_eq!(merged.review_state, "pending", "the changes wait for a review on main");
    let said = warnings(&merged);
    let expected = format!("2 snapshots this run didn't send are from build #{} of feature", f1.number);
    assert!(said.iter().any(|w| w.starts_with(&expected)), "{said:?}");
    let summary = app::domain::summary::summary_line(&merged).await?.unwrap_or_default();
    assert!(summary.contains(&format!("changes merged from feature (as of build #{})", f1.number)), "{summary}");

    // Approved there, the pull request's versions are main's baselines: a build that sends them is unchanged, and so
    // is the next skipped build.
    w.approve(merged).await;
    let full = w
        .build(&app, "m4", "main", &["s1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED), ("web/new", BLUE)])
        .await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    let next = w.skipped(&app, "m5", "main", &["m4", "s1", "m1", "m0"]).await;
    assert_eq!(next.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&next).await?);

    // Away from a merge commit, a skipped build carries the baseline forward unchanged, as before: another pull
    // request's unreviewed change, merged at another commit, isn't this build's.
    w.build_into(&app, "g1", "other", "main", &["m5", "m4"], &[("web/home", BLUE)]).await;
    baselines::record_merge(w.project.id, "other", "main", "s9", Some("g1")).await?;
    let other = w.skipped(&app, "m6", "main", &["m5", "m4"]).await;
    assert_eq!(other.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&other).await?);
    Ok(())
}

/// A snapshot the pull request never touched isn't its change, even when the base branch moved since the pull
/// request's build: another pull request merged first and its approved version is the baseline now. Carrying the
/// merged pull request's copy would show a revert of the other's approved change, and approving it would undo it.
/// The other pull request's own merge commit, skipped, takes its approved change as the baseline, with nothing to
/// review.
#[laravel::test]
async fn a_merge_carries_only_what_the_pull_request_changed_not_what_main_moved_since(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(untouched_snapshot(app)).await
}

async fn untouched_snapshot(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    // The feature changes the about page only.
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    assert_eq!(states(&f1).await?[1], ("web/home".into(), "unchanged".into()));
    // Another pull request changes the home page, is approved, and merges first at m2, skipped there.
    let o1 = w.build_into(&app, "o1", "other", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(o1).await;
    baselines::record_merge(w.project.id, "other", "main", "m2", Some("o1")).await?;
    let m2 = w.skipped(&app, "m2", "main", &["m1", "m0"]).await;
    assert_eq!(m2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m2).await?);
    assert!(!warnings(&m2).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&m2));

    // The feature merges without a rebase.
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![("web/about".into(), "changed".into()), ("web/home".into(), "unchanged".into())]
    );
    Ok(())
}

/// A build at the merge commit that proved its content matches the baseline (its whole manifest, or every group, by
/// hash) holds the baseline: the merged pull request's unreviewed versions don't override it.
#[laravel::test]
async fn a_merge_commit_build_that_matched_its_baseline_keeps_it(app: Application) -> laravel::Result<()> {
    Box::pin(matched_merge(app)).await
}

async fn matched_merge(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let files = [("web/home", RED), ("web/about", RED)];
    w.build(&app, "m1", "main", &["m0"], &files).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    // The whole manifest, on a full build.
    let whole = w.checked(&app, "s1", "main", &["m1", "m0"], &files, Proof::Manifest).await;
    assert_eq!(whole.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&whole).await?);
    assert!(!warnings(&whole).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&whole));
    // Every group, on a subset build.
    let groups = w.checked(&app, "s1", "main", &["m1", "m0"], &files, Proof::Groups).await;
    assert_eq!(groups.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&groups).await?);
    Ok(())
}

/// What a pull request merged is what its builds up to its head commit said: a later build that CI skipped (it
/// carried the baseline) doesn't hide an earlier build's change, and a build of the branch after its merge (a reused
/// branch name) isn't what merged.
#[laravel::test]
async fn a_merge_takes_the_pull_requests_last_sent_version_up_to_its_head_commit(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(head_commit(app)).await
}

async fn head_commit(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    // Its last commit changed nothing the suite reads: CI skipped it.
    let f2 = w.skipped(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    // The branch name is used again after the merge.
    w.build_into(&app, "f9", "feature", "main", &["s1", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;

    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&f1, "web/home").await.source_blob, "f1's version");
    // The warning names the build that sent that version, not the skipped one at the head commit.
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.contains(&format!("from build #{} of feature", f1.number))), "{said:?}");
    assert!(!said.iter().any(|w| w.contains(&format!("build #{} ", f2.number))), "{said:?}");
    Ok(())
}

/// The pull request's build at its head commit is still running when the merge commit's build is finalized: the merge
/// commit's build waits for it rather than conclude from an older build, and goes on when it finishes, with its
/// versions.
#[laravel::test]
async fn a_merge_commit_build_waits_for_the_pull_requests_head_build(app: Application) -> laravel::Result<()> {
    Box::pin(waits_for_head(app)).await
}

async fn waits_for_head(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let f2 = w.receiving(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_until(&app, "default", "s1", "main", &["m1", "m0"], "processing").await;

    // The head build finishes, and the merge commit's build goes on with its version.
    let f2 = w.send(&app, &f2, &[("web/home", BLUE)], &[]).await;
    let merged = Build::find_or_fail(merged.id).await?;
    assert_eq!(merged.state, "completed");
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&f2, "web/home").await.source_blob, "f2's version");
    assert!(!warnings(&merged).iter().any(|w| w.contains("hadn't finished")), "{:?}", warnings(&merged));
    Ok(())
}

/// The head build never finishes in time: after `MERGE_WAIT_MINUTES` the merge commit's build takes the pull
/// request's newest finished build, says so, and waits for a review even when that build changed nothing.
#[laravel::test]
async fn a_merge_commit_build_stops_waiting_and_holds_for_review(app: Application) -> laravel::Result<()> {
    Box::pin(stops_waiting(app)).await
}

async fn stops_waiting(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let run_after_the_wait = async |b: &Build| -> laravel::Result<Build> {
        let id = b.id;
        db::query!("UPDATE builds SET finalized_at = now() - interval '2 hours' WHERE id = {id}").update().await?;
        app::jobs::process_build::ProcessBuild { build_id: id }.dispatch().await?;
        Build::find_or_fail(id).await
    };
    // Its earlier build changed the home page.
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.receiving(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_until(&app, "default", "s1", "main", &["m1", "m0"], "processing").await;
    let merged = run_after_the_wait(&merged).await?;
    assert_eq!(merged.state, "completed");
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(merged.review_state, "pending");
    let said = warnings(&merged);
    assert!(
        said.iter().any(|w| w.contains("hadn't finished") && w.contains(&format!("build #{}", f1.number))),
        "{said:?}"
    );
    assert!(said.iter().any(|w| w.starts_with("1 snapshot this run didn't send is from")), "{said:?}");
    // Reviewed, so the next build on main doesn't carry its change as unreviewed (#280).
    w.approve(merged).await;

    // Another pull request whose earlier build changed nothing: unchanged, and still never approved on its own.
    w.build_into(&app, "q1", "quiet", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    w.receiving(&app, "q2", "quiet", &["q1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "quiet", "main", "s2", Some("q2")).await?;
    let quiet = w.skipped_until(&app, "default", "s2", "main", &["m1", "m0"], "processing").await;
    let quiet = run_after_the_wait(&quiet).await?;
    assert!(states(&quiet).await?.iter().all(|(_, state)| state == "unchanged"), "{:?}", states(&quiet).await?);
    assert_eq!(
        (quiet.conclusion.as_deref(), quiet.review_state.as_str()),
        (Some("changes"), "pending"),
        "it never saw the head build: a person looks"
    );
    // Its check waits for that review rather than pass.
    let (status, conclusion, title) = app::forge::checks::check_state(&quiet, &w.project, None);
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    assert!(title.ends_with("waiting for review"), "{title}");
    Ok(())
}

/// The same content in other bytes (an image re-encoded with the same pixels: its fingerprint) isn't a change: the
/// merge commit's build keeps its baseline's row rather than carrying the pull request's.
#[laravel::test]
async fn a_merge_doesnt_carry_a_version_with_the_baselines_fingerprint(app: Application) -> laravel::Result<()> {
    Box::pin(same_fingerprint(app)).await
}

async fn same_fingerprint(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    // Another pull request made the same change in other bytes, approved, and merged first.
    let other = World { project: w.project.clone(), token: w.token.clone(), nonce: format!("{}-other", w.nonce) };
    let o1 = other.build_into(&app, "o1", "other", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(o1.clone()).await;
    baselines::record_merge(w.project.id, "other", "main", "m2", Some("o1")).await?;

    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert_eq!(merged.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&merged).await?);
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&o1, "web/home").await.source_blob, "main's own");
    assert!(!warnings(&merged).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&merged));
    Ok(())
}

/// Main's last build changed the home page and waits for a review; a pull request changed it again, was approved and
/// merged. The merge commit's build that skipped its jobs takes the pull request's head (the baseline its approval
/// made), not main's stale unreviewed version: nothing to review there (#279 with #280).
#[laravel::test]
async fn a_merged_approval_stands_over_mains_unreviewed_change(app: Application) -> laravel::Result<()> {
    Box::pin(merged_over_unreviewed(app)).await
}

async fn merged_over_unreviewed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "pending");
    let f1 = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)])
        .await;
    w.approve(f1).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert!(states(&merged).await?.iter().all(|(_, state)| state == "unchanged"), "{:?}", states(&merged).await?);
    assert!(!warnings(&merged).iter().any(|w| w.contains("and not approved")), "{:?}", warnings(&merged));
    Ok(())
}

/// Several pull requests merged at one commit (a merge queue): each brings its own unreviewed changes, each one's
/// approvals become the base branch's, and where two disagree on a snapshot the build says so.
#[laravel::test]
async fn several_pull_requests_merged_at_one_commit_each_count(app: Application) -> laravel::Result<()> {
    Box::pin(several_merges(app)).await
}

async fn several_merges(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let parents = ["m1", "m0"];
    let base = [("web/home", RED), ("web/about", RED), ("web/contact", RED)];
    w.build(&app, "m1", "main", &["m0"], &base).await;
    w.build_into(&app, "a1", "a", "main", &parents, &[("web/home", GREEN), ("web/about", RED), ("web/contact", RED)])
        .await;
    let b = w
        .build_into(&app, "b1", "b", "main", &parents, &[("web/home", RED), ("web/about", BLUE), ("web/contact", RED)])
        .await;
    let c = w
        .build_into(&app, "c1", "c", "main", &parents, &[("web/home", BLUE), ("web/about", RED), ("web/contact", RED)])
        .await;
    let d = w
        .build_into(&app, "d1", "d", "main", &parents, &[("web/home", RED), ("web/about", RED), ("web/contact", GREEN)])
        .await;
    // b and d were approved; a and c weren't.
    w.approve(b).await;
    w.approve(d).await;
    // Merged in this order (a merge queue), c last: newest wins, not the branch names' order.
    for (minutes_ago, branch, head) in [(4, "a", "a1"), (3, "b", "b1"), (2, "d", "d1"), (1, "c", "c1")] {
        baselines::record_merge(w.project.id, branch, "main", "s1", Some(head)).await?;
        let pid = w.project.id;
        db::query!(
            "UPDATE merges SET created_at = now() - make_interval(mins => {minutes_ago}) \
             WHERE project_id = {pid} AND head_branch = {branch}"
        )
        .update()
        .await?;
    }
    let merged = w.skipped(&app, "s1", "main", &parents).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "unchanged".into()),
            ("web/contact".into(), "unchanged".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.starts_with("web/home differs between")), "{said:?}");
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&c, "web/home").await.source_blob, "c merged last");

    // Approved there, main holds every pull request's version: b's and d's approvals both moved at s1.
    w.approve(merged).await;
    let full = w
        .build(
            &app,
            "m3",
            "main",
            &["s1", "m1", "m0"],
            &[("web/home", BLUE), ("web/about", BLUE), ("web/contact", GREEN)],
        )
        .await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// A snapshot the pull request removed is removed at the merge commit (waiting for a review), and one that failed in
/// its build keeps the baseline there, which the build says.
#[laravel::test]
async fn a_merge_carries_the_pull_requests_removals_and_names_its_failures(app: Application) -> laravel::Result<()> {
    Box::pin(removed_and_failed(app)).await
}

async fn removed_and_failed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED), ("web/contact", RED)]).await;
    let f1 = w
        .build_failing(
            &app,
            "f1",
            "feature",
            &["m1", "m0"],
            &[("web/home", GREEN), ("web/contact", BLUE)],
            &["web/contact"],
        )
        .await;
    assert_eq!(
        states(&f1).await?,
        vec![
            ("web/about".into(), "removed".into()),
            ("web/contact".into(), "failed".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "removed".into()),
            ("web/contact".into(), "unchanged".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.starts_with("2 snapshots this run didn't send are from")), "{said:?}");
    assert!(said.iter().any(|w| w.contains("failed in the pull request") && w.contains("web/contact")), "{said:?}");
    Ok(())
}

/// A pull request's later subset build that sent part of a group and skipped the rest (DocSpring's jest names have no
/// `/`, so the whole suite is one group): what it skipped says nothing, so an earlier build's unreviewed change to it
/// still comes through at the merge commit, and the merge commit's build waits for a review rather than approve itself.
#[laravel::test]
async fn a_partly_skipped_group_doesnt_hide_the_pull_requests_change(app: Application) -> laravel::Result<()> {
    Box::pin(partly_skipped(app)).await
}

async fn partly_skipped(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.jest(&app, "m1", "main", None, &["m0"], &[("A", "a"), ("B", "b")]).await;
    w.jest(&app, "f1", "feature", Some("main"), &["m1", "m0"], &[("A", "a2"), ("B", "b")]).await;
    // Its last commit ran only B's test: unchanged, and A skipped, which carries f1's unreviewed change to A (#280).
    let f2 = w.jest(&app, "f2", "feature", Some("main"), &["f1", "m1", "m0"], &[("B", "b")]).await;
    assert_eq!(states(&f2).await?, vec![("A".into(), "changed".into()), ("B".into(), "unchanged".into())]);
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&merged).await?, vec![("A".into(), "changed".into()), ("B".into(), "unchanged".into())]);
    assert_eq!(merged.review_state, "pending");

    // Had the last commit reverted A (sent, unchanged) while skipping B, the merge holds no change: the pull request's
    // head stands for A, not main's unreviewed change to it from the merge above (#280).
    w.jest(&app, "g1", "revert", Some("main"), &["m1", "m0"], &[("A", "a2"), ("B", "b")]).await;
    w.jest(&app, "g2", "revert", Some("main"), &["g1", "m1", "m0"], &[("A", "a")]).await;
    baselines::record_merge(w.project.id, "revert", "main", "s2", Some("g2")).await?;
    // s1, main's previous merge, is s2's first parent.
    let reverted = w.skipped_suite(&app, "jest", "s2", "main", &["s1", "m1", "m0"]).await;
    assert_eq!(reverted.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&reverted).await?);
    Ok(())
}

/// A long-lived branch merged again counts only its builds since its previous merge into the base branch: a change
/// that merged the first time (and was approved there, then replaced by another pull request's) isn't merged again.
#[laravel::test]
async fn a_branch_merged_again_counts_only_its_builds_since_its_last_merge(app: Application) -> laravel::Result<()> {
    Box::pin(merged_again(app)).await
}

async fn merged_again(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let pid = w.project.id;
    w.jest(&app, "m1", "main", None, &["m0"], &[("home", "red"), ("about", "red")]).await;
    let d1 = w.jest(&app, "d1", "develop", Some("main"), &["m1", "m0"], &[("home", "green"), ("about", "red")]).await;
    baselines::record_merge(pid, "develop", "main", "s1", Some("d1")).await?;
    // Every request in a test shares one transaction's now(): the first merge, and the build before it, come earlier.
    let d1_id = d1.id;
    db::query!("UPDATE builds SET created_at = now() - interval '2 hours' WHERE id = {d1_id}").update().await?;
    db::query!(
        "UPDATE merges SET created_at = now() - interval '1 hour' WHERE project_id = {pid} AND merge_commit = 's1'"
    )
    .update()
    .await?;
    let s1 = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&s1).await?[1], ("home".into(), "changed".into()));
    w.approve(s1).await;
    // Another pull request changes the home page again, approved, merged at m2.
    let o1 = w.jest(&app, "o1", "other", Some("main"), &["s1", "m1"], &[("home", "blue"), ("about", "red")]).await;
    w.approve(o1).await;
    baselines::record_merge(pid, "other", "main", "m2", Some("o1")).await?;

    // develop's next build ran only the about page's test, and merges at s2.
    w.jest(&app, "d2", "develop", Some("main"), &["m2", "s1", "m1"], &[("about", "blue")]).await;
    baselines::record_merge(pid, "develop", "main", "s2", Some("d2")).await?;
    let s2 = w.skipped_suite(&app, "jest", "s2", "main", &["m2", "s1", "m1"]).await;
    assert_eq!(
        states(&s2).await?,
        vec![("about".into(), "changed".into()), ("home".into(), "unchanged".into())],
        "d1's home page merged at s1: it isn't merged again over o1's"
    );
    Ok(())
}

/// A merge delivered again after the branch name was reused copies nothing of the new branch's approvals at the old
/// merge commit.
#[laravel::test]
async fn a_merge_delivered_again_copies_only_what_the_pull_request_had_approved(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(redelivered(app)).await
}

async fn redelivered(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(f1).await;
    assert_eq!(baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?, 1);
    // The branch name is used again, and its new pull request's change approved.
    let f9 = w.build_into(&app, "f9", "feature", "main", &["s1", "m1"], &[("web/home", BLUE)]).await;
    w.approve(f9).await;
    assert_eq!(baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?, 0);
    Ok(())
}

/// The pull request's build is approved only after the merge was recorded (its head build finished after the merge,
/// then someone approved it): the approval reaches main at the merge commit then, so the merge commit's skipped build
/// and main's later builds compare with it.
#[laravel::test]
async fn an_approval_after_the_merge_reaches_the_base_branch(app: Application) -> laravel::Result<()> {
    Box::pin(late_approval(app)).await
}

async fn late_approval(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    w.approve(f1).await;
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(merged.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&merged).await?);
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// An older pull request build approved after the head build (someone working through a queue of superseded builds)
/// doesn't take over main's baseline: the head's approval stands, and an older approval never covers a newer change
/// still waiting for review.
#[laravel::test]
async fn a_late_approval_of_an_older_build_doesnt_override_the_heads(app: Application) -> laravel::Result<()> {
    Box::pin(older_late_approval(app)).await
}

async fn older_late_approval(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let f2 = w.build_into(&app, "f2", "feature", "main", &["f1", "m1", "m0"], &[("web/home", BLUE)]).await;
    w.approve(f2).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    w.approve(f1).await;
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "the head's approval stands: {:?}", states(&full).await?);

    Ok(())
}

/// The head build's change wasn't reviewed: approving an older build late doesn't make main's baseline that older
/// version over the head's change, which waits for review on main.
#[laravel::test]
async fn a_late_approval_of_an_older_build_doesnt_cover_a_newer_change(app: Application) -> laravel::Result<()> {
    Box::pin(older_late_approval_unreviewed_head(app)).await
}

async fn older_late_approval_unreviewed_head(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let g1 = w.build_into(&app, "g1", "other", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.build_into(&app, "g2", "other", "main", &["g1", "m1", "m0"], &[("web/home", BLUE)]).await;
    baselines::record_merge(w.project.id, "other", "main", "s2", Some("g2")).await?;
    w.approve(g1).await;
    let after = w.build(&app, "m4", "main", &["s2", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(after.conclusion.as_deref(), Some("changes"), "GREEN isn't main's: {:?}", states(&after).await?);
    Ok(())
}

/// A version the pull request approved that never reached main at the merge (approved before this release copied
/// late approvals) is carried at the merge commit and approved there under the pull request's review: no second review
/// for content the pull request already approved.
#[laravel::test]
async fn a_merge_carries_an_approved_version_main_never_got_as_approved(app: Application) -> laravel::Result<()> {
    Box::pin(approved_not_copied(app)).await
}

async fn approved_not_copied(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let pid = w.project.id;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    baselines::record_merge(pid, "feature", "main", "s1", Some("f1")).await?;
    let f1_id = f1.id;
    w.approve(f1).await;
    // As if the approval had never been copied to main.
    db::query!("DELETE FROM baselines WHERE project_id = {pid} AND approval = 'merged' AND commit_sha = 's1'")
        .delete()
        .await?;
    let review_id: Option<i64> =
        db::query!("SELECT id FROM reviews WHERE build_id = {f1_id} ORDER BY id DESC LIMIT 1").scalar().await?;

    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(merged.review_state, "approved", "its pull request approved this content");
    let home = row(&merged, "web/home").await;
    assert_eq!(home.review.as_deref(), Some("approved"));
    let (merged_id, home_id) = (merged.id, home.id);
    let recorded: Option<i64> = db::query!(
        "SELECT review_id FROM baselines WHERE build_id = {merged_id} AND snapshot_id = {home_id} AND approval = 'merged'"
    )
    .scalar()
    .await?;
    assert_eq!(recorded, review_id, "under the pull request's review");
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// DocSpring's jest suite: text snapshots split out of Jest `.snap` files (`visualci upload --from jest`) into a
/// subset build named "jest". main's run of the suite is skipped (its inputs unchanged since the pull request's run),
/// and finalizes an empty subset build at the merge commit. There, the pull request's approved change is main's
/// baseline (unchanged), its unreviewed change waits for a review, and a later pull request built on main shows
/// neither as its own; once main's build is approved, nothing.
#[laravel::test]
async fn a_skipped_jest_suite_at_a_merge_commit_takes_the_pull_requests_text_snapshots(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(jest_merge(app)).await
}

async fn jest_merge(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let old = [
        ("Button renders 1", "<button>Save</button>"),
        ("Button label 1", "\"Save\""),
        ("Modal renders 1", "<div class=\"modal\" />"),
    ];
    let new = [
        ("Button renders 1", "<button>Save now</button>"),
        ("Button label 1", "\"Save now\""),
        ("Modal renders 1", "<div class=\"modal\" />"),
    ];
    let m1 = w.jest(&app, "m1", "main", None, &["m0"], &old).await;
    assert_eq!(m1.review_state, "auto_approved");
    let p1 = w.jest(&app, "p1", "feature", Some("main"), &["m1", "m0"], &new).await;
    assert_eq!(
        states(&p1).await?,
        vec![
            ("Button label 1".into(), "changed".into()),
            ("Button renders 1".into(), "changed".into()),
            ("Modal renders 1".into(), "unchanged".into())
        ]
    );
    // The reviewer approves the markup change and leaves the label's.
    let renders = row(&p1, "Button renders 1").await;
    reviews::review(p1, None, &reviews::Via::default(), "approve", Some(vec![renders.id]), None).await?.unwrap();
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("p1")).await?;

    let merged = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("Button label 1".into(), "changed".into()),
            ("Button renders 1".into(), "unchanged".into()),
            ("Modal renders 1".into(), "unchanged".into())
        ]
    );
    assert_eq!(merged.review_state, "pending");
    let label = row(&merged, "Button label 1").await;
    assert_eq!((label.kind.as_str(), label.render_id), ("text", None), "compared as text, never drawn");

    // A pull request built on main after the merge: the approved change is main's, not the pull request's.
    let q1 = w.jest(&app, "q1", "next", Some("main"), &["s1", "m1", "m0"], &new).await;
    let q1_states = states(&q1).await?;
    assert_eq!(q1_states[1], ("Button renders 1".into(), "unchanged".into()), "{q1_states:?}");
    // Once main's build is approved, the next one shows nothing.
    w.approve(merged).await;
    let q2 = w.jest(&app, "q2", "next", Some("main"), &["s1", "m1", "m0"], &new).await;
    assert_eq!(q2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&q2).await?);
    Ok(())
}
