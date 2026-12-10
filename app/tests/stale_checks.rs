//! sc-12195: a build that never received a snapshot (another branch's run at the same commit, superseded and timed
//! out) never posts a failure over the completed check of its suite at that commit.

use app::models::{Build, Organization, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// A CI build of the `pdf` suite at [`SHA`] on `branch`, as the columns say.
async fn build(
    project_id: i64,
    number: i32,
    branch: &str,
    state: &str,
    conclusion: Option<&str>,
    review: &str,
) -> laravel::Result<Build> {
    let error_code = (state == "failed").then_some(app::domain::processing::TIMED_OUT);
    let error = (state == "failed").then_some("Timed out: no uploads for 30 minutes");
    let id: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, state, \
           conclusion, review_state, error_code, error, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, {number}, 'pdf', {SHA}, {branch}, 'ci', 1, 'ci', {state}, \
           {conclusion}, {review}, {error_code}, {error}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("the build");
    Build::find_or_fail(id).await
}

#[laravel::test]
async fn an_empty_timed_out_build_shows_the_completed_check_of_its_commit(app: Application) -> laravel::Result<()> {
    let _ = app;
    let org = fixtures::organization("docspring-stale").await?;
    let project = fixtures::project(&org, "docspring").await?;
    let org = Organization::find_or_fail(org.id).await?;
    let project = Project::find_or_fail(project.id).await?;
    // Main's build of the suite passed; another branch's run at the same commit timed out before sending anything
    let passed = build(project.id, 856, "main", "completed", Some("unchanged"), "auto_approved").await?;
    let empty = build(project.id, 865, "renovate/pdfbox", "failed", None, "none").await?;
    let check = app::forge::checks::check_for(&empty, &project, &org).await?;
    assert_eq!(check.name, "VisualCI: pdf");
    assert_eq!((check.status.as_str(), check.conclusion.as_deref()), ("completed", Some("success")), "{}", check.title);
    assert!(check.title.ends_with("(build #856)"), "{}", check.title);
    assert!(check.summary.starts_with("Build #865 received no snapshots, and build #856"), "{}", check.summary);
    // The same while it waited for snapshots
    let empty_id = empty.id;
    db::query!("UPDATE builds SET state = 'receiving', error_code = NULL, error = NULL WHERE id = {empty_id}")
        .update()
        .await?;
    let waiting = Build::find_or_fail(empty.id).await?;
    let check = app::forge::checks::check_for(&waiting, &project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("success"), "{}", check.title);
    // With no completed build at the commit, a timed-out build shows its own failure
    let passed_id = passed.id;
    db::query!("DELETE FROM builds WHERE id = {passed_id}").delete().await?;
    let check = app::forge::checks::check_for(&empty, &project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("timed_out"), "{}", check.title);
    Ok(())
}
