//! `visualci review`: Local VisualCI's review screen (sc-12046). Runs `visualci verify`'s comparison, then serves the
//! results on 127.0.0.1 to the person who ran it (review_guard.rs says how), answering the hosted app's `/api/ui`
//! requests for one build, so its build and snapshot pages work as they are. Approving writes the new files over their
//! references, where visualci.yml's mappings keep them, and stages them in git; "Also accept this version" writes the
//! new file as the reference's next variant. Rejecting a reference a test tool updated in place restores it from git.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use visualci_core::local::manifest::{Manifest, Page, Snapshot as Entry};
use visualci_core::local::{Compiled, State as Compared};

use super::review_api::{self as api, Reviews, Run};
use super::review_guard::{self, Guard};
use super::verify::{self, Layout};

/// `visualci review`'s arguments.
#[derive(clap::Args)]
pub struct ReviewArgs {
    /// The commit that mappings with `against: git` compare with. Default HEAD.
    #[arg(long, default_value = "HEAD")]
    pub against: String,
    /// The port on 127.0.0.1 (another is chosen when it's taken; 0 picks any).
    #[arg(long, default_value_t = 4417)]
    pub port: u16,
}

/// What a session holds: the run, its reviews, and what an Undo needs.
pub struct Session {
    layout: Layout,
    manifest: Manifest,
    run: Run,
    reviews: Reviews,
    /// The link's token, which signs image addresses (review_guard.rs).
    token: String,
    /// Each new file's SHA-256 when the comparison ran: approving refuses a file that has changed since, which isn't
    /// what the reviewer saw (the tests ran again while the page was open).
    shown: HashMap<PathBuf, String>,
    /// Variants this session added, by snapshot: the file, and the pages as they were before.
    added: HashMap<String, (PathBuf, Vec<Page>)>,
}

type Shared = Arc<Mutex<Session>>;

/// What git prints in `base`, trimmed; None when it fails or prints nothing.
fn git(base: &Path, args: &[&str]) -> Option<String> {
    let out = verify::find::git(base, args).ok()?;
    Some(String::from_utf8_lossy(&out).trim().to_string()).filter(|s| !s.is_empty())
}

fn session(args: &ReviewArgs, token: String) -> Result<Session> {
    let layout = verify::layout()?;
    let manifest = verify::verify(&layout, &args.against, true)?;
    let run = run_of(&layout, &manifest);
    let mut shown = HashMap::new();
    for e in &manifest.snapshots {
        if let Some(file) = source(&layout, e) {
            shown.insert(file.clone(), hash(&file)?);
        }
    }
    Ok(Session { layout, manifest, run, reviews: BTreeMap::new(), token, shown, added: HashMap::new() })
}

/// The run as the screens show it: the repository's branch and commit, who ran it, and what it was compared with.
pub(crate) fn run_of(layout: &Layout, manifest: &Manifest) -> Run {
    Run {
        project: api::slug(&layout.base),
        branch: git(&layout.base, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "local".into()),
        commit: git(&layout.base, &["rev-parse", "HEAD"]).unwrap_or_default(),
        created_at: git(&layout.base, &["log", "-1", "--format=%cI"]).unwrap_or_default(),
        user: git(&layout.base, &["config", "user.name"])
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_else(|| "you".into()),
        config: serde_json::to_value(&layout.config).ok(),
        references: references(layout, None),
        against: references(layout, manifest.against.as_deref()),
        dirty: git(&layout.base, &["status", "--porcelain", "--untracked-files=no"]).is_some(),
    }
}

/// Where the references are: each mapping's fixed folders, or visualci.yml's references when a mapping has none
/// (`{dir}/…`, `**/…`). With `against` (the revision an in-place run was compared with), an in-place mapping is that
/// revision, for the screens' "against …".
fn references(l: &Layout, against: Option<&str>) -> String {
    let mut roots: Vec<String> = l
        .mappings
        .iter()
        .map(|m| match m {
            Compiled::Files { reference, .. } => {
                let fixed: Vec<&str> = reference.split('/').take_while(|p| !p.contains(['{', '*'])).collect();
                fixed.join("/")
            }
            Compiled::Git { references } => against.map_or_else(|| references.root(), str::to_string),
        })
        .collect();
    roots.dedup();
    if roots.iter().any(String::is_empty) { "visualci.yml's references".into() } else { roots.join(", ") }
}

/// What approving has staged and isn't committed yet: the snapshots' references and the variants this session added.
fn staged(s: &Session) -> Vec<String> {
    let mut paths: Vec<String> = s.manifest.snapshots.iter().map(|e| e.reference.clone()).collect();
    for (file, _) in s.added.values() {
        if let Ok(rel) = file.strip_prefix(&s.layout.base) {
            paths.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    let mut args: Vec<&str> = vec!["diff", "--cached", "--name-only", "--relative", "--"];
    args.extend(paths.iter().map(String::as_str));
    verify::find::git(&s.layout.base, &args)
        .map(|out| String::from_utf8_lossy(&out).lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The file the tests wrote for a snapshot, which approving makes its reference.
fn source(l: &Layout, e: &Entry) -> Option<PathBuf> {
    e.source.as_ref().map(|s| l.base.join(s))
}

/// Whether a snapshot's mapping updates its references in place, compared with git.
fn in_place(l: &Layout, e: &Entry) -> bool {
    matches!(l.mappings.get(e.mapping), Some(Compiled::Git { .. }))
}

fn hash(file: &Path) -> Result<String> {
    Ok(visualci_core::sha256_hex(&std::fs::read(file).with_context(|| format!("reading {}", file.display()))?))
}

/// Refuses when one of these snapshots' new files isn't the one the comparison read (and the page showed).
fn unchanged<'a>(s: &Session, entries: impl IntoIterator<Item = &'a Entry>) -> Result<(), Response> {
    entries.into_iter().filter_map(|e| source(&s.layout, e)).try_for_each(|file| fresh(s, &file))
}

/// Refuses when this new file isn't the one the comparison read.
fn fresh(s: &Session, file: &Path) -> Result<(), Response> {
    if s.shown.get(file).is_some_and(|before| hash(file).ok().as_ref() == Some(before)) {
        return Ok(());
    }
    let message = format!(
        "Changed since you looked: {} is no longer the file this review compared (did the tests run again?). Stop \
         this server and run `visualci review` again.",
        file.strip_prefix(&s.layout.base).unwrap_or(file).display()
    );
    Err((StatusCode::CONFLICT, Json(json!({ "error": message }))).into_response())
}

fn not_found(what: &str) -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": format!("{what} isn't in this run") }))).into_response()
}

fn failed(e: &anyhow::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("{e:#}") }))).into_response()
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
    let wanted = |e: &Entry| {
        !e.state.passes()
            && body.snapshot_ids.as_ref().is_none_or(|ids| ids.contains(&api::id(&e.name)))
            && match body.only.as_deref() {
                Some("added") => e.state == Compared::Added,
                Some("changed") => e.state != Compared::Added,
                _ => true,
            }
    };
    let names: Vec<String> = s.manifest.snapshots.iter().filter(|e| wanted(e)).map(|e| e.name.clone()).collect();
    let verdict = match body.action.as_str() {
        "approve" => "approved",
        "reject" => "rejected",
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": "approve or reject" }))).into_response(),
    };
    if verdict == "approved"
        && let Err(refused) = unchanged(&s, s.manifest.snapshots.iter().filter(|e| names.contains(&e.name)))
    {
        return refused;
    }
    if let Err(e) = decide(&s, &names, verdict == "approved") {
        return failed(&e);
    }
    for name in names {
        s.reviews.insert(name, verdict);
    }
    Json(api::summary(&s.manifest, &s.run, &s.reviews)).into_response()
}

/// Approving writes each new file over its reference and stages it. Rejecting a reference the tool updated in place
/// puts it back as git has it (a new one, which git doesn't have, is left for the person); other rejections write
/// nothing: the new file stays where the tests wrote it.
fn decide(s: &Session, names: &[String], approve: bool) -> Result<()> {
    let l = &s.layout;
    let mut touched = Vec::new();
    for e in s.manifest.snapshots.iter().filter(|e| names.contains(&e.name)) {
        if approve {
            touched.extend(verify::report::accept(e, &l.base, in_place(l, e))?);
        } else if in_place(l, e) && e.state != Compared::Added {
            restore(s, &e.reference)?;
        }
    }
    if !touched.is_empty() {
        verify::report::stage(&l.base, &touched);
    }
    Ok(())
}

/// Puts a reference back as the commit the comparison read has it, in the working tree and the index.
fn restore(s: &Session, reference: &str) -> Result<()> {
    let commit = s.manifest.against.as_deref().unwrap_or("HEAD");
    verify::report::guard(&s.layout.base, &s.layout.base.join(reference))?;
    // Literally: a reference named `a[b].png` puts back only that file
    verify::find::git(&s.layout.base, &["restore", "--source", commit, "--staged", "--worktree", "--", reference])
        .with_context(|| format!("git couldn't restore {reference}"))?;
    Ok(())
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
    let session = session(args, token.clone())?;
    let listener = bind(args.port)?;
    let port = listener.local_addr()?.port();
    let guard = Guard { port, token };
    let waiting = session.manifest.waiting().count();
    let total = session.manifest.snapshots.len();
    let link = format!("http://127.0.0.1:{port}/#t={}", guard.token);
    let shared = Arc::new(Mutex::new(session));
    let app = router(shared.clone(), guard);
    let what = if waiting == 0 {
        format!("All {total} snapshots match their references. Look through them")
    } else {
        format!("Review {waiting} of {total} snapshots")
    };
    if !ui::embedded() {
        eprintln!("visualci: this build has no review screens (run `pnpm build:local` in frontend/, then build again)");
    }
    println!("{what}: {link}\nPress Ctrl-C to stop.");
    std::io::Write::flush(&mut std::io::stdout())?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                tokio::signal::ctrl_c().await.ok();
            })
            .await
    })?;
    Ok(finish(&lock(&shared)))
}

/// What the session did, for the terminal: the exit status, 1 when a snapshot was rejected.
fn finish(s: &Session) -> i32 {
    let with = |verdict: &str| -> Vec<&str> {
        s.reviews.iter().filter(|(_, v)| **v == verdict).map(|(name, _)| name.as_str()).collect()
    };
    let (approved, rejected) = (with("approved"), with("rejected"));
    if !approved.is_empty() {
        let snapshots = if approved.len() == 1 { "snapshot" } else { "snapshots" };
        println!(
            "\nApproved {} {snapshots}: the new references are staged. Commit them with your change.",
            approved.len()
        );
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
