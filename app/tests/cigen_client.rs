//! cigen's own client against cigen's pass-record store (sc-9205): the released `cigen` binary (`CIGEN_BIN`, which
//! `scripts/ci/cigen.sh` downloads, pinned) runs `cigen plan --github-decide --store-url` and `cigen record` with a
//! GitHub Actions job's environment, as cigen's own `tests/cigen_store_plan.rs` runs them against its reference store.
//! A loopback port stands in for the API host: it answers the job's ID token request with a token for the run, and
//! passes `/cigen/v1/*` to the app. This holds the store to cigen's client until cigen's black-box conformance suite
//! runs here too.
//!
//! CI must set `CIGEN_BIN`. Elsewhere, without it, these tests say so and pass.

use std::process::Stdio;

use crate::cigen_support::{Repo, SHA, installed, repo, token, with_github, with_two_passes_each};
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const HASH: &str = "9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c9f2c";
const OTHER: &str = "1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b1a2b";
const MAIN: &str = "refs/heads/main";

/// The cigen binary, or `None` outside CI when `CIGEN_BIN` isn't set.
fn cigen() -> Option<String> {
    match std::env::var("CIGEN_BIN") {
        Ok(bin) if !bin.is_empty() => Some(bin),
        _ => {
            assert!(std::env::var_os("CI").is_none(), "CI runs cigen's client: set CIGEN_BIN (scripts/ci/cigen.sh)");
            eprintln!("cigen's client wasn't run: set CIGEN_BIN (scripts/ci/cigen.sh prints a path)");
            None
        }
    }
}

/// A job: its repository, event and ref, and whether it may ask for an ID token (a fork's pull request may not).
#[derive(Clone, Copy)]
struct Job {
    repo: Repo,
    event: &'static str,
    git_ref: &'static str,
    token: bool,
}

const fn job(repo: Repo, event: &'static str, git_ref: &'static str) -> Job {
    Job { repo, event, git_ref, token: true }
}

/// Run `cigen <args>` (`{store}` is the store's URL) as `job`, answering its requests meanwhile: its stdout, and what
/// it wrote to `$GITHUB_OUTPUT`.
async fn run(app: &Application, bin: &str, job: Job, args: &[&str]) -> (String, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("output");
    std::fs::write(&output, "").unwrap();
    let store = format!("{base}/cigen");
    let args: Vec<String> = args.iter().map(|a| a.replace("{store}", &store)).collect();
    let mut command = tokio::process::Command::new(bin);
    command
        .args(&args)
        .current_dir(dir.path())
        .env("GITHUB_OUTPUT", &output)
        .env("GITHUB_EVENT_NAME", job.event)
        .env("GITHUB_REF", job.git_ref)
        .env("GITHUB_SHA", SHA)
        .env("GITHUB_REPOSITORY_ID", job.repo.id.to_string())
        .env("GITHUB_RUN_ID", "99")
        .env("GITHUB_RUN_ATTEMPT", "1")
        .env("GITHUB_REPOSITORY", "acme/site")
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env_remove("ACT")
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_URL")
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if job.token {
        command
            .env("ACTIONS_ID_TOKEN_REQUEST_URL", format!("{base}/_oidc"))
            .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "request-token");
    }
    let mut child = command.spawn().expect("cigen runs");
    let (mut stdout, mut stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let said = tokio::spawn(async move {
        let mut text = String::new();
        stdout.read_to_string(&mut text).await.unwrap();
        text
    });
    let errors = tokio::spawn(async move {
        let mut text = String::new();
        stderr.read_to_string(&mut text).await.unwrap();
        text
    });
    let id_token = token(job.repo, job.event, job.git_ref);
    let status = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            tokio::select! {
                status = child.wait() => break status.unwrap(),
                accepted = listener.accept() => answer(app, accepted.unwrap().0, &id_token).await,
            }
        }
    })
    .await
    .expect("cigen finishes within a minute");
    let (said, errors) = (said.await.unwrap(), errors.await.unwrap());
    assert!(status.success(), "cigen {args:?} failed: {said}\n{errors}");
    (said, std::fs::read_to_string(&output).unwrap())
}

/// Answer one HTTP/1.1 request on `stream`: the ID token request, or a store request passed to the app.
async fn answer(app: &Application, mut stream: tokio::net::TcpStream, id_token: &str) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let head_end = loop {
        let n = stream.read(&mut chunk).await.unwrap();
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
    let header = |name: &str| {
        head.split("\r\n").skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    let length: usize = header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
    while buf.len() < head_end + length {
        let n = stream.read(&mut chunk).await.unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = buf[head_end..(head_end + length).min(buf.len())].to_vec();
    let (status, text) = if method == "GET" && path.starts_with("/_oidc") {
        assert!(path.contains("audience=cigen"), "cigen asks for a token for `cigen`: {path}");
        (200, json!({ "value": id_token }).to_string())
    } else if method == "POST" && path.starts_with("/cigen/v1/") {
        let mut request = app.post(&path).header("content-type", "application/json");
        if let Some(authorization) = header("authorization") {
            request = request.header("authorization", authorization);
        }
        let response = request.body(body).await;
        (response.status().as_u16(), response.text())
    } else {
        (404, "{}".to_string())
    };
    let reply = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    stream.write_all(reply.as_bytes()).await.unwrap();
    let _ = stream.shutdown().await;
}

/// The plan for `test` at `hash`: `run` or `skip`.
async fn plan(app: &Application, bin: &str, job: Job, hash: &str) -> String {
    let hash = format!("test={hash}");
    let args = ["plan", "--github-decide", "--github-job", "test", "--store-url", "{store}", "--hash", &hash];
    let (said, output) = run(app, bin, job, &args).await;
    output
        .lines()
        .find_map(|l| l.strip_prefix("plan_test="))
        .unwrap_or_else(|| panic!("no plan_test in {output} ({said})"))
        .to_string()
}

/// `cigen record` for `test` at each hash: its stdout. A record never fails the job.
async fn record(app: &Application, bin: &str, job: Job, hashes: &[&str]) -> String {
    let jobs: Vec<String> = hashes.iter().enumerate().map(|(i, h)| format!("test{i}={h}")).collect();
    let mut args = vec!["record", "--store-url", "{store}"];
    for j in &jobs {
        args.extend(["--job", j]);
    }
    run(app, bin, job, &args).await.0
}

async fn passes(repo: Repo) -> laravel::Result<i64> {
    let id = repo.id;
    Ok(db::query!("SELECT count(*) FROM cigen_passes WHERE repository_id = {id}").scalar::<i64>().await?.unwrap_or(0))
}

/// `record` with `test`'s name, so `plan` finds what it recorded.
async fn record_test(app: &Application, bin: &str, job: Job, hash: &str) -> String {
    let test = format!("test={hash}");
    run(app, bin, job, &["record", "--store-url", "{store}", "--job", &test]).await.0
}

#[laravel::test(app = with_github)]
async fn cigen_skips_on_main_and_pull_requests_what_main_recorded(app: Application) -> laravel::Result<()> {
    let Some(bin) = cigen() else { return Ok(()) };
    let r = repo();
    let _github = installed(r, true).await?;
    let main = job(r, "push", MAIN);
    assert_eq!(plan(&app, &bin, main, HASH).await, "run");
    let said = record_test(&app, &bin, main, HASH).await;
    assert!(said.contains(&format!("recorded cigen/1/0/test/{HASH}")), "{said}");
    assert_eq!(plan(&app, &bin, main, HASH).await, "skip");
    assert_eq!(plan(&app, &bin, job(r, "pull_request", "refs/pull/1/merge"), HASH).await, "skip");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn cigen_never_skips_main_or_another_pull_request_on_a_pull_request_s_pass(
    app: Application,
) -> laravel::Result<()> {
    let Some(bin) = cigen() else { return Ok(()) };
    let r = repo();
    let _github = installed(r, true).await?;
    let pr = job(r, "pull_request", "refs/pull/1/merge");
    let said = record_test(&app, &bin, pr, OTHER).await;
    assert!(said.contains("recorded"), "{said}");
    assert_eq!(plan(&app, &bin, pr, OTHER).await, "skip");
    assert_eq!(plan(&app, &bin, job(r, "push", MAIN), OTHER).await, "run");
    assert_eq!(plan(&app, &bin, job(r, "pull_request", "refs/pull/2/merge"), OTHER).await, "run");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_s_pull_request_skips_on_a_public_repository_s_trusted_passes(app: Application) -> laravel::Result<()> {
    let Some(bin) = cigen() else { return Ok(()) };
    let r = repo();
    let _github = installed(r, false).await?;
    record_test(&app, &bin, job(r, "push", MAIN), HASH).await;
    let fork = Job { token: false, ..job(r, "pull_request", "refs/pull/3/merge") };
    assert_eq!(plan(&app, &bin, fork, HASH).await, "skip");
    // Its own records go nowhere: it has no token
    record_test(&app, &bin, fork, OTHER).await;
    assert_eq!(passes(r).await?, 1);
    Ok(())
}

#[laravel::test(app = with_two_passes_each)]
async fn over_its_limit_cigen_is_told_a_record_wasn_t_kept_and_carries_on(app: Application) -> laravel::Result<()> {
    let Some(bin) = cigen() else { return Ok(()) };
    let r = repo();
    let _github = installed(r, true).await?;
    let said = record(&app, &bin, job(r, "push", MAIN), &[HASH, OTHER, &"3c".repeat(32)]).await;
    assert_eq!(said.matches("cigen record: recorded").count(), 2, "{said}");
    assert!(said.contains("wasn't recorded"), "{said}");
    assert_eq!(passes(r).await?, 2);
    Ok(())
}
