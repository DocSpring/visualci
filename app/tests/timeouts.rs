//! Builds never sit in receiving (sc-8896): a CI build with no uploads for its project's `receive_timeout_minutes`
//! times out (failed, `error_code` `timed_out`, its check completed as `timed_out`), and a CI job that fails closes its
//! build at once with `POST /api/v1/builds/{id}/abort`.

use app::domain::builds::{self, CreateParams};
use app::domain::processing::{self, ABORTED, TIMED_OUT, timed_out_error};
use app::forge::checks::check_state;
use app::models::{Build, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn ci_build(project: &Project, commit: &str) -> laravel::Result<i64> {
    let params: CreateParams = serde_json::from_value(json!({ "commit": commit, "branch": "main", "mode": "ci" }))?;
    let build = builds::create(project, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    Ok(build.id)
}

/// Nothing arrived for the build for `minutes`: it was made then and hasn't changed since.
async fn quiet_for(build_id: i64, minutes: i32) -> laravel::Result<()> {
    db::query!(
        "UPDATE builds SET updated_at = now() - make_interval(mins => {minutes}), \
           created_at = now() - make_interval(mins => {minutes}) WHERE id = {build_id}"
    )
    .update()
    .await?;
    Ok(())
}

async fn set_timeout(project: &Project, minutes: i32) -> laravel::Result<Project> {
    let change = app::domain::projects::SettingsChange { receive_timeout_minutes: Some(minutes), ..Default::default() };
    app::domain::projects::change_settings(project.clone(), None, change)
        .await?
        .map_err(|e| laravel::Error::msg(format!("refused: {e}")))
}

#[laravel::test]
async fn a_ci_build_with_no_uploads_for_the_projects_timeout_times_out(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    assert_eq!(project.receive_timeout_minutes, 60, "an hour by default");
    let stale = ci_build(&project, "a1").await?;
    let recent = ci_build(&project, "a2").await?;
    quiet_for(stale, 61).await?;
    quiet_for(recent, 59).await?;

    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 1);
    let b = Build::find_or_fail(stale).await?;
    assert_eq!(
        (b.state.as_str(), b.conclusion.as_deref(), b.review_state.as_str()),
        ("failed", Some("failed"), "none")
    );
    assert_eq!(b.error_code.as_deref(), Some(TIMED_OUT));
    assert_eq!(
        b.error.as_deref(),
        Some(
            "Timed out: no uploads for 60 minutes, so VisualCI closed this build: the CI job most likely stopped \
             before `visualci build finalize`. Re-run the job to send a new build."
        )
    );
    assert!(b.completed_at.is_some());
    assert_eq!(
        check_state(&b, &project, None),
        ("completed".into(), Some("timed_out".into()), "Timed out: no uploads for 60 minutes".into())
    );
    assert_eq!(builds::shown_state(&b), "timed_out");
    assert_eq!(Build::find_or_fail(recent).await?.state, "receiving", "59 minutes is inside the timeout");
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 0, "a second run finds nothing");
    Ok(())
}

#[laravel::test]
async fn a_project_set_to_ten_minutes_times_out_at_ten(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let quick = set_timeout(&fixtures::project(&org, "quick").await?, 10).await?;
    let default = fixtures::project(&org, "default").await?;
    let quick_build = ci_build(&quick, "b1").await?;
    let default_build = ci_build(&default, "b2").await?;
    quiet_for(quick_build, 11).await?;
    quiet_for(default_build, 11).await?;

    assert_eq!(processing::sweep().await?.expired, 1);
    let b = Build::find_or_fail(quick_build).await?;
    assert_eq!(b.error_code.as_deref(), Some(TIMED_OUT));
    assert_eq!(b.error, Some(timed_out_error(10)));
    assert!(b.error.as_deref().unwrap().starts_with("Timed out: no uploads for 10 minutes, so "));
    assert_eq!(Build::find_or_fail(default_build).await?.state, "receiving", "its project waits an hour");
    Ok(())
}

/// A local build keeps its hour (sc-8795), whatever its project's timeout, and is compared as a subset then.
#[laravel::test]
async fn a_local_build_keeps_its_hour(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = set_timeout(&fixtures::project(&org, "docs").await?, 10).await?;
    let params: CreateParams = serde_json::from_value(json!({ "commit": "c1", "branch": "main", "mode": "local" }))?;
    let id = builds::create(&project, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?.id;
    quiet_for(id, 59).await?;
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 0);
    quiet_for(id, 61).await?;
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 1);
    let b = Build::find_or_fail(id).await?;
    assert_ne!(b.state, "receiving");
    assert_eq!(b.error_code, None, "finished as a subset, not timed out");
    Ok(())
}

/// A project and a project token for it, as CI has.
async fn project_token(org_slug: &str, slug: &str) -> laravel::Result<(String, Project)> {
    let org = fixtures::organization(org_slug).await?;
    let project = fixtures::project(&org, slug).await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok((token, project))
}

async fn create(app: &Application, auth: &str, commit: &str) -> Value {
    let created = app
        .post("/api/v1/builds")
        .header("authorization", auth)
        .json(json!({ "commit": commit, "branch": "main" }))
        .await;
    created.assert_ok();
    created.json().clone()
}

/// A build with an upload a minute ago isn't timed out, however old the build: its last upload counts.
#[laravel::test]
async fn a_build_with_a_recent_upload_doesnt_time_out(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (token, project) = project_token("acme", "docs").await?;
    let auth = format!("Bearer {token}");
    let build = create(&app, &auth, "d1").await;
    let pid = build["id"].as_str().unwrap().to_string();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "invoice", "kind": "text", "fingerprint": "b".repeat(64), "sha256": "a".repeat(64), "size": 10,
            "content_type": "text/plain"
        }]}))
        .await
        .assert_ok();
    let id = Build::query().filter(Build::project_id.eq(project.id)).first().await?.unwrap().id;
    // Created an hour and a half ago, with an upload a minute ago: the clock counts from the last upload.
    quiet_for(id, 90).await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '1 minute' WHERE build_id = {id}").update().await?;
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 0);
    assert_eq!(Build::find_or_fail(id).await?.state, "receiving");

    db::query!("UPDATE snapshots SET updated_at = now() - interval '61 minutes' WHERE build_id = {id}")
        .update()
        .await?;
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 1);
    assert_eq!(Build::find_or_fail(id).await?.error_code.as_deref(), Some(TIMED_OUT));

    // A job still sending after that is told plainly, not lost quietly.
    let late = app
        .post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "receipt", "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 10,
            "content_type": "text/plain"
        }]}))
        .await;
    late.assert_status(400);
    let text = late.text();
    assert!(text.contains("build 1 timed out") && text.contains("re-run the CI job to send a new build"), "{text}");
    Ok(())
}

#[laravel::test]
async fn a_ci_job_aborts_its_build(app: Application) -> laravel::Result<()> {
    let (token, project) = project_token("acme", "docs").await?;
    let auth = format!("Bearer {token}");

    // With a message: trimmed, and kept to 1,000 characters.
    let build = create(&app, &auth, "e1").await;
    let url = format!("/api/v1/builds/{}/abort", build["id"].as_str().unwrap());
    let message = format!("  uploading snapshots failed: 409 Conflict {}  ", "x".repeat(2000));
    let aborted = app.post(&url).header("authorization", &auth).json(json!({ "message": message })).await;
    aborted.assert_ok();
    let aborted = aborted.json().clone();
    assert_eq!((aborted["state"].as_str(), aborted["conclusion"].as_str()), (Some("failed"), Some("failed")));
    assert_eq!(aborted["review_state"], "none");
    assert_eq!(aborted["error_code"], ABORTED);
    let error = aborted["error"].as_str().unwrap();
    let kept: String = message.trim().chars().take(1000).collect();
    assert_eq!(error, format!("The CI job sending this build failed, so VisualCI closed it: {kept}"));
    let b = Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(1)).first().await?.unwrap();
    assert!(b.completed_at.is_some());
    assert_eq!(
        check_state(&b, &project, None),
        ("completed".into(), Some("failure".into()), "The CI job sending this build failed".into())
    );

    // Twice: nothing changes, and the answer is the build as it is.
    let again = app.post(&url).header("authorization", &auth).json(json!({ "message": "another" })).await;
    again.assert_ok();
    assert_eq!(again.json()["error"], aborted["error"]);

    // Without a message, and with an empty body.
    let build = create(&app, &auth, "e2").await;
    let url = format!("/api/v1/builds/{}/abort", build["id"].as_str().unwrap());
    let plain = app.post(&url).header("authorization", &auth).await;
    plain.assert_ok();
    assert_eq!(
        plain.json()["error"],
        "The CI job sending this build failed, so VisualCI closed it: the CI job stopped before `visualci build \
         finalize`"
    );
    let build = create(&app, &auth, "e3").await;
    let url = format!("/api/v1/builds/{}/abort", build["id"].as_str().unwrap());
    let blank = app.post(&url).header("authorization", &auth).json(json!({ "message": "   " })).await;
    assert_eq!(blank.json()["error"], plain.json()["error"]);

    // A field it doesn't take is refused, as everywhere.
    let build = create(&app, &auth, "e4").await;
    let url = format!("/api/v1/builds/{}/abort", build["id"].as_str().unwrap());
    // (Not a misspelt "message": the typos pre-commit hook would correct it back to a valid field.)
    app.post(&url).header("authorization", &auth).json(json!({ "reason": "unknown" })).await.assert_status(422);
    Ok(())
}

#[laravel::test]
async fn aborting_a_finalized_build_changes_nothing(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("acme", "docs").await?;
    let auth = format!("Bearer {token}");
    let build = create(&app, &auth, "f1").await;
    let pid = build["id"].as_str().unwrap().to_string();
    let done = app
        .post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", &auth)
        .json(json!({ "allow_empty": true }))
        .await;
    done.assert_ok();
    let done = done.json().clone();
    assert_ne!(done["state"], "receiving");
    let after = app.post(format!("/api/v1/builds/{pid}/abort")).header("authorization", &auth).await;
    after.assert_ok();
    let after = after.json().clone();
    for field in ["state", "conclusion", "review_state", "error", "error_code"] {
        assert_eq!(after[field], done[field], "{field}: {after}");
    }
    Ok(())
}

#[laravel::test]
async fn another_projects_token_cant_abort_a_build(app: Application) -> laravel::Result<()> {
    let (token, project) = project_token("acme", "docs").await?;
    let (other, _) = project_token("globex", "web").await?;
    let build = create(&app, &format!("Bearer {token}"), "g1").await;
    let url = format!("/api/v1/builds/{}/abort", build["id"].as_str().unwrap());
    app.post(&url).header("authorization", format!("Bearer {other}")).await.assert_status(404);
    app.post(&url).await.assert_status(401);
    let b = Build::query().filter(Build::project_id.eq(project.id)).first().await?.unwrap();
    assert_eq!(b.state, "receiving");
    Ok(())
}

#[laravel::test]
async fn the_receive_timeout_is_10_to_360_minutes(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    for minutes in [9, 361, 0, -5] {
        let change =
            app::domain::projects::SettingsChange { receive_timeout_minutes: Some(minutes), ..Default::default() };
        let refused = app::domain::projects::change_settings(project.clone(), None, change).await?;
        assert_eq!(refused.err().as_deref(), Some("receive_timeout_minutes must be 10 to 360 minutes"), "{minutes}");
    }
    assert_eq!(Project::find_or_fail(project.id).await?.receive_timeout_minutes, 60);
    for minutes in [10, 360] {
        assert_eq!(set_timeout(&project, minutes).await?.receive_timeout_minutes, minutes);
        assert_eq!(Project::find_or_fail(project.id).await?.receive_timeout_minutes, minutes);
    }
    Ok(())
}

/// `visualci test` keeps its build open while a long suite runs: `alive` restarts a receiving build's clock, leaves a
/// closed build as it is, and takes only the build's own project's token.
#[laravel::test]
async fn a_build_kept_alive_doesnt_time_out(app: Application) -> laravel::Result<()> {
    let (token, project) = project_token("acme", "docs").await?;
    let (other, _) = project_token("globex", "web").await?;
    let auth = format!("Bearer {token}");
    let build = create(&app, &auth, "k1").await;
    let pid = build["id"].as_str().unwrap().to_string();
    let id = Build::query().filter(Build::project_id.eq(project.id)).first().await?.unwrap().id;
    quiet_for(id, 61).await?;

    let url = format!("/api/v1/builds/{pid}/alive");
    app.post(&url).header("authorization", format!("Bearer {other}")).await.assert_status(404);
    app.post(&url).await.assert_status(401);
    let kept = app.post(&url).header("authorization", &auth).await;
    kept.assert_ok();
    assert_eq!(kept.json()["state"], "receiving");
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 0, "its clock started again");

    quiet_for(id, 61).await?;
    assert_eq!(processing::expire_abandoned(Some(project.id)).await?, 1);
    let late = app.post(&url).header("authorization", &auth).await;
    late.assert_ok();
    assert_eq!(late.json()["state"], "failed", "a timed-out build stays closed");
    assert_eq!(late.json()["error_code"], TIMED_OUT);
    Ok(())
}
