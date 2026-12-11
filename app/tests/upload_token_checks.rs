//! What every build upload token (`forge::upload_tokens`: a fork pull request's, a GitHub Actions run's) may and may
//! not do, checked the same way for each kind.

use app::models::Build;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::testing::prelude::*;
use serde_json::json;

/// The build with this pid.
pub async fn build(pid: &str) -> laravel::Result<Build> {
    let pid = pid.to_string();
    let id: i64 = db::query!("SELECT id FROM builds WHERE pid = {pid}::uuid").scalar().await?.expect("the build");
    Build::find_or_fail(id).await
}

/// `token` works on its build's routes (`pid`, in project `project_id`), and nothing else: not another build, not a
/// new build or a retry, and not as a forged token of its kind.
pub async fn only_its_own_build(app: &Application, project_id: i64, pid: &str, token: &str) -> laravel::Result<()> {
    let auth = format!("Bearer {token}");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_ok();
    let other: String = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
           created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 99, 'default', 'abc', 'main', 'ci', 1, 'ci', now(), now()) \
         RETURNING pid::text"
    )
    .scalar()
    .await?
    .unwrap();
    app.get(format!("/api/v1/builds/{other}")).header("authorization", &auth).await.assert_status(404);
    app.post(format!("/api/v1/builds/{other}/finalize"))
        .header("authorization", &auth)
        .json(json!({}))
        .await
        .assert_status(404);
    app.post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "a", "branch": "b" }))
        .await
        .assert_status(401);
    app.post(format!("/api/v1/builds/{pid}/retry"))
        .header("authorization", &auth)
        .json(json!({}))
        .await
        .assert_status(401);
    // A token that isn't one, or one for another build with its signature moved over
    let prefix = &token[..4];
    let nonsense = format!("Bearer {prefix}nonsense");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &nonsense).await.assert_status(401);
    let (_, signature) = token.rsplit_once('.').unwrap();
    let forged = format!("Bearer {prefix}1.9999999999.{signature}");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &forged).await.assert_status(401);
    Ok(())
}

/// Once its build isn't receiving (aborted here), `token` only reads it.
pub async fn only_reads_once_closed(app: &Application, pid: &str, token: &str) {
    let auth = format!("Bearer {token}");
    app.post(format!("/api/v1/builds/{pid}/abort")).header("authorization", &auth).json(json!({})).await.assert_ok();
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_status(403);
}

/// GitHub's answers for a build's check and its pull request (repository 42, #7) comment, added to `fake`.
pub fn check_and_comment(fake: HttpFake) -> HttpFake {
    fake.with("api.github.com/repositories/42/commits/*", json!({ "total_count": 0, "check_runs": [] }))
        .with("api.github.com/repositories/42/check-runs*", json!({ "id": 1 }))
        .with("api.github.com/repositories/42/issues/7/comments?*", json!([]))
        .with("api.github.com/repositories/42/issues/7/comments", json!({ "id": 700 }))
}
