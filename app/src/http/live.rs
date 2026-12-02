//! The web app's live updates (sc-8897, sc-8900): a project page and a build page each hold one server-sent event
//! stream, and read their data again when it says `changed`. The stream carries no data of its own, only "look
//! again", so it can't show anyone more than the page's own reads do; each read checks access as usual.
//!
//! - `GET /api/ui/orgs/{org}/projects/{project}/live`: the project's builds list changed (a build was created, or a
//!   build's state, review or counts changed).
//! - `GET /api/ui/orgs/{org}/projects/{project}/builds/{number}/live`: that build, its snapshots or its pull request's
//!   changes changed.
//!
//! Anyone who can read the project can follow it: its members, and anyone for a public project. Others get a 404, as
//! the project's own pages do. A burst of changes (a build's pages finishing one by one) arrives as one `changed`
//! within [`COALESCE`]. When notifications may have been missed (the listener reconnected, or this stream fell
//! behind), the stream says `changed` too. Each stream ends after [`LIFETIME`] without an end event, so the browser
//! reconnects and access is checked again; the browser reads again after each reconnection (the `open` event), since
//! nothing is replayed.

use std::time::Duration;

use laravel::db;
use laravel::http::Request;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use laravel::stream::{Stream, stream};
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};

use crate::live::EVERYTHING;
use crate::models::{Project, User};

/// How long a burst of changes is gathered into one `changed`.
pub const COALESCE: Duration = Duration::from_millis(300);
/// How long one stream lasts before the browser reconnects (and access is checked again), unless
/// `VISUALCI_LIVE_STREAM_SECONDS` says otherwise.
pub const LIFETIME: Duration = Duration::from_secs(30 * 60);

/// Where the streams listen, and how long each lasts.
#[derive(Clone, laravel::config::Section)]
pub struct LiveStreams {
    #[env("DATABASE_URL")]
    pub database_url: Option<String>,
    #[env("VISUALCI_LIVE_STREAM_SECONDS")]
    pub seconds: Option<u64>,
}

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/live", project_live);
    route.get("/api/ui/orgs/{org}/projects/{project}/builds/{number}/live", build_live);
}

/// The topic of a project's builds list.
#[must_use]
pub fn project_topic(project_id: i64) -> String {
    format!("project:{project_id}")
}

/// The topic of one build.
#[must_use]
pub fn build_topic(build_id: i64) -> String {
    format!("build:{build_id}")
}

/// `GET /api/ui/orgs/{org}/projects/{project}/live`
pub async fn project_live(
    Params((org, project)): Params<(String, String)>,
    live: laravel::config::Section<LiveStreams>,
    request: Request,
) -> laravel::Result<EventStream> {
    let project = readable(&request, &org, &project).await?;
    stream_of(&live, vec![project_topic(project.id)])
}

/// `GET /api/ui/orgs/{org}/projects/{project}/builds/{number}/live`
pub async fn build_live(
    Params((org, project, number)): Params<(String, String, i32)>,
    live: laravel::config::Section<LiveStreams>,
    request: Request,
) -> laravel::Result<EventStream> {
    let project = readable(&request, &org, &project).await?;
    let project_id = project.id;
    let build: Option<i64> =
        db::query!("SELECT id FROM builds WHERE project_id = {project_id} AND number = {number}").scalar().await?;
    let build = build.ok_or_else(|| laravel::abort(404))?;
    stream_of(&live, vec![build_topic(build)])
}

/// The project, when the person (or a guest, for a public project) may read it; a 404 otherwise.
async fn readable(request: &Request, org: &str, project: &str) -> laravel::Result<Project> {
    let project = crate::http::api::project_by_slugs(org, project).await?.ok_or_else(|| laravel::abort(404))?;
    if project.public {
        return Ok(project);
    }
    let Some(user) = request.user::<User>().await? else { return Err(laravel::abort(404)) };
    let (org_id, user_id) = (project.organization_id, user.id);
    let member: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM memberships WHERE organization_id = {org_id} AND user_id = {user_id})"
    )
    .scalar()
    .await?;
    if member == Some(true) { Ok(project) } else { Err(laravel::abort(404)) }
}

fn stream_of(live: &LiveStreams, topics: Vec<String>) -> laravel::Result<EventStream> {
    let url = live.database_url.as_deref().ok_or_else(|| laravel::abort_with(503, "live updates aren't set up"))?;
    let rx = crate::live::subscribe(url);
    let lifetime = live.seconds.map_or(LIFETIME, Duration::from_secs);
    Ok(EventStream::new(changes(rx, topics, COALESCE, lifetime)).without_end_event())
}

/// A `changed` event for each burst of `topics` (or [`EVERYTHING`], or a missed stretch) that `rx` hears, until
/// `lifetime` has passed.
pub fn changes(
    mut rx: broadcast::Receiver<String>,
    topics: Vec<String>,
    coalesce: Duration,
    lifetime: Duration,
) -> impl Stream<Item = Event> + Send + 'static {
    stream! {
        let until = tokio::time::Instant::now() + lifetime;
        loop {
            let relevant = match tokio::time::timeout_at(until, rx.recv()).await {
                Err(_) | Ok(Err(RecvError::Closed)) => break,
                Ok(Err(RecvError::Lagged(_))) => true,
                Ok(Ok(topic)) => topic == EVERYTHING || topics.contains(&topic),
            };
            if !relevant {
                continue;
            }
            // Gather the rest of the burst: whatever else arrives meanwhile is covered by this one event
            tokio::time::sleep(coalesce).await;
            while let Ok(_) | Err(TryRecvError::Lagged(_)) = rx.try_recv() {}
            yield Event::new("changed", "{}");
        }
    }
}

/// Tell open pages that something changed: the project's page, and the build's page when there's a build. Best
/// effort: a page that misses it reads again when its stream reconnects.
pub async fn tell_pages(project_id: i64, build_id: Option<i64>) {
    let topics = build_id.map(build_topic).into_iter().chain([project_topic(project_id)]);
    for topic in topics {
        if let Err(e) = crate::live::notify(&topic).await {
            tracing::warn!(error = %e, project_id, ?build_id, "live updates: couldn't notify open pages");
        }
    }
}

/// A build's state, review or snapshots changed: its page and its project's page read again.
#[laravel::event::listener]
pub async fn tell_open_pages(event: laravel::event::Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    let build_id = event.build_id;
    let project_id: Option<i64> = db::query!("SELECT project_id FROM builds WHERE id = {build_id}").scalar().await?;
    if let Some(project_id) = project_id {
        tell_pages(project_id, Some(build_id)).await;
    }
    Ok(())
}
