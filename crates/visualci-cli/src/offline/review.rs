//! `visualci review`: Local VisualCI's review screen (sc-12046). Runs `visualci verify`'s comparison, then serves the
//! results on 127.0.0.1 to the person who ran it (review_guard.rs says how), answering the hosted app's `/api/ui`
//! requests for one build, so its build and snapshot pages work as they are. Approving writes the new files over their
//! references, where visualci.yml's mappings keep them, and stages them in git; "Also accept this version" writes the
//! new file as the reference's next variant. Rejecting a reference a test tool updated in place restores it from git.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use visualci_core::local::manifest::Snapshot as Entry;

use super::review_api as api;
use super::review_guard::{self, Guard};
pub(crate) use super::review_ops::run_of;
use super::review_ops::{self as ops, Refused, Session, staged};

/// `visualci review`'s arguments.
#[derive(clap::Args)]
pub struct ReviewArgs {
    /// The commit that mappings with `against: git` compare with. Default HEAD.
    #[arg(long, default_value = "HEAD")]
    pub against: String,
    /// The port on 127.0.0.1 (another is chosen when it's taken; 0 picks any).
    #[arg(long, default_value_t = 4417)]
    pub port: u16,
    /// Compare the tests' files here, setting aside the CI run `visualci fetch` brought (the next `visualci verify`
    /// deletes it).
    #[arg(long)]
    pub fresh: bool,
    /// Print the link without opening it in your browser.
    #[arg(long)]
    pub no_open: bool,
    #[command(flatten)]
    pub fetched: super::review_fetched::Start,
}

type Shared = Arc<Mutex<Session>>;

fn not_found(what: &str) -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": format!("{what} isn't in this run") }))).into_response()
}

fn failed(e: &anyhow::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("{e:#}") }))).into_response()
}

/// A review action's answer: the build's summary, or its error ([`answer`]). When git couldn't stage what it wrote,
/// the terminal says so (the screens list what is staged).
fn reviewed(s: &Session, done: Result<ops::Staging>) -> Response {
    match done {
        Ok(staged) => {
            if !staged.ok {
                eprintln!("visualci: git couldn't stage the references this review wrote: run `git add` on them.");
            }
            for path in &staged.differs {
                eprintln!("visualci: {path} changed again after it was approved: the staged copy is the one reviewed.");
            }
            Json(api::summary(&s.manifest, &s.run, &s.reviews)).into_response()
        }
        Err(e) => answer(&e),
    }
}

/// A review action's error as the screens expect it: a refusal is 409 or 404, anything else 500.
fn answer(e: &anyhow::Error) -> Response {
    let conflict = |message: String| (StatusCode::CONFLICT, Json(json!({ "error": message }))).into_response();
    match e.downcast_ref::<Refused>() {
        Some(stale @ Refused::Stale(_)) => {
            conflict(format!("{stale} Stop this server and run `visualci review` again."))
        }
        Some(Refused::Conflict(message)) => conflict((*message).to_string()),
        Some(Refused::Missing(what)) => not_found(what),
        None => failed(e),
    }
}

fn entry<'a>(s: &'a Session, id: &str) -> Option<&'a Entry> {
    s.manifest.snapshots.iter().find(|e| api::id(&e.name) == id)
}

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Session> {
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the page needs before it can route: the project, and where the references live.
async fn info(State(s): State<Shared>) -> Json<Value> {
    let s = lock(&s);
    Json(json!({
        "project": s.run.project,
        "references": s.run.references,
        "build": format!("/{}/{}/builds/{}", api::ORG, s.run.project, api::BUILD),
        // A run fetched from CI: the page says whose files these are, and when this checkout isn't at its commit
        "fetched": s.fetched.as_ref().map(|f| json!({ "run": f.run, "commit": f.commit, "fork": f.fork, "head": f.head })),
    }))
}

async fn me(State(s): State<Shared>) -> Json<Value> {
    Json(api::me(&lock(&s).run))
}

async fn project(State(s): State<Shared>) -> Json<Value> {
    let s = lock(&s);
    Json(api::project(&s.manifest, &s.run, &s.reviews))
}

async fn build(State(s): State<Shared>) -> Json<Value> {
    let s = lock(&s);
    Json(api::build(&s.token, &s.manifest, &s.run, &s.reviews, staged(&s)))
}

async fn snapshot(State(s): State<Shared>, UrlPath((_, _, _, id)): UrlPath<(String, String, u32, String)>) -> Response {
    let s = lock(&s);
    match entry(&s, &id) {
        Some(e) => Json(api::snapshot(&s.token, e, &s.reviews)).into_response(),
        None => not_found("That snapshot"),
    }
}

#[derive(Deserialize)]
struct ReviewBody {
    action: String,
    snapshot_ids: Option<Vec<String>>,
    only: Option<String>,
}

/// `POST …/review`: approve (the new files become the references, staged) or reject, all waiting snapshots or those
/// named.
async fn review(State(shared): State<Shared>, Json(body): Json<ReviewBody>) -> Response {
    let mut s = lock(&shared);
    let approve = match body.action.as_str() {
        "approve" => true,
        "reject" => false,
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": "approve or reject" }))).into_response(),
    };
    let names = ops::waiting(&s, body.snapshot_ids.as_deref(), body.only.as_deref());
    let done = ops::review(&mut s, names, approve);
    reviewed(&s, done)
}

#[path = "review_pages.rs"]
pub(crate) mod pages;
#[path = "review_ui.rs"]
pub(crate) mod ui;

/// The server's routes, behind the guard.
pub fn router(shared: Shared, guard: Guard) -> axum::Router {
    let build_path = "/api/ui/orgs/{org}/projects/{project}/builds/{number}";
    axum::Router::new()
        .route("/api/local/info", get(info))
        .route("/api/ui/me", get(me))
        .route("/api/ui/orgs/{org}/projects/{project}", get(project))
        .route(build_path, get(build))
        .route(&format!("{build_path}/snapshots/{{id}}"), get(snapshot))
        .route(&format!("{build_path}/review"), post(review))
        .route(
            &format!("{build_path}/snapshots/{{id}}/pages/{{position}}/{{action}}"),
            post(pages::page_action).delete(pages::undo_page_action),
        )
        .route("/api/local/images/{id}/{position}/{side}", get(pages::image))
        .fallback(get(ui::page))
        .with_state(shared)
        .layer(axum::middleware::from_fn_with_state(guard, review_guard::layer))
}

/// Binds 127.0.0.1 on the port, or on any free one when it's taken.
fn bind(port: u16) -> Result<std::net::TcpListener> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .or_else(|_| std::net::TcpListener::bind(("127.0.0.1", 0)))
        .context("listening on 127.0.0.1")?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// `visualci review`: compares, prints the review link, and serves until Ctrl-C. Then it says what was approved and
/// which snapshots were rejected, and exits 1 when any were (so a script can stop), else 0.
///
/// # Errors
/// The comparison's errors, or no port to listen on.
pub fn run(args: &ReviewArgs) -> Result<i32> {
    let token = review_guard::random_token()?;
    let session = ops::session(&args.against, token.clone(), args.fresh, args.fetched)?;
    if let Some(f) = &session.fetched {
        let commit = f.commit.get(..12).unwrap_or(&f.commit);
        eprintln!(
            "visualci: reviewing the new files of CI's run {} (commit {commit}), compared here with this checkout's \
             references; `--fresh` compares the tests' files here instead",
            f.run
        );
        if f.fork {
            eprintln!("visualci: this run may be from a fork's pull request: look at every change before approving it");
        }
        if let Some(head) = &f.head {
            eprintln!("visualci: warning: this checkout is at {}, not {commit}", head.get(..12).unwrap_or(head));
        }
    }
    let listener = bind(args.port)?;
    let port = listener.local_addr()?.port();
    let guard = Guard { port, token };
    let waiting = session.manifest.waiting().count();
    let total = session.manifest.snapshots.len();
    let link = format!("http://127.0.0.1:{port}/#t={}", guard.token);
    let shared = Arc::new(Mutex::new(session));
    let app = router(shared.clone(), guard);
    let what = opening(waiting, total);
    if !ui::embedded() {
        eprintln!("visualci: this build has no review screens (run `pnpm build:local` in frontend/, then build again)");
    }
    // Ctrl-C is caught from before the link appears: a Ctrl-C (or a test's SIGINT) as soon as it's printed would
    // otherwise end the process by the signal, with no exit status and nothing said (CI, 15 Dec 2026)
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut stop = {
        let _entered = runtime.enter();
        interrupt()?
    };
    println!("{what}: {link}\nPress Ctrl-C to stop.");
    std::io::Write::flush(&mut std::io::stdout())?;
    if !args.no_open {
        crate::login::open_browser(&link);
    }
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                stop.recv().await;
            })
            .await
    })?;
    Ok(finish(&lock(&shared)))
}

/// Ctrl-C, listened for from when this returns. `tokio::signal::ctrl_c` only starts listening when first awaited.
#[cfg(unix)]
fn interrupt() -> std::io::Result<tokio::signal::unix::Signal> {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
}

/// Ctrl-C, listened for from when this returns. `tokio::signal::ctrl_c` only starts listening when first awaited.
#[cfg(windows)]
fn interrupt() -> std::io::Result<tokio::signal::windows::CtrlC> {
    tokio::signal::windows::ctrl_c()
}

/// What the session did, for the terminal: the exit status, 1 when a snapshot was rejected.
fn finish(s: &Session) -> i32 {
    let with = |verdict: &str| -> Vec<&str> {
        s.reviews.iter().filter(|(_, v)| **v == verdict).map(|(name, _)| name.as_str()).collect()
    };
    let (approved, rejected) = (with("approved"), with("rejected"));
    if !approved.is_empty() {
        println!("\n{}", approved_line(approved.len()));
    }
    if rejected.is_empty() {
        return 0;
    }
    println!("\nRejected {} to fix:", rejected.len());
    for name in rejected {
        println!("  {name}");
    }
    1
}

/// The line before the link: how many snapshots wait for review, in words that agree with the count.
fn opening(waiting: usize, total: usize) -> String {
    match (waiting, total) {
        (0, 1) => "The snapshot matches its reference. Look through it".into(),
        (0, _) => format!("All {total} snapshots match their references. Look through them"),
        (_, 1) => "Review 1 snapshot".into(),
        _ => format!("Review {waiting} of {total} snapshots"),
    }
}

/// What approving did, when the review ends. An approval writes a new reference or deletes a removed one.
fn approved_line(n: usize) -> String {
    if n == 1 {
        "Approved 1 snapshot: its reference is updated and staged. Commit it with your change.".into()
    } else {
        format!("Approved {n} snapshots: their references are updated and staged. Commit them with your change.")
    }
}

#[cfg(test)]
#[path = "review_text_tests.rs"]
mod text_tests;
