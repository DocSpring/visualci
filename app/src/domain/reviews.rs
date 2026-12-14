//! Reviews: approving or rejecting a build's changes, who did it, and what follows (baselines, superseded builds).

use laravel::db::{self, Json};
use laravel::model::{create, update};

use super::snapshots::is_change;
use crate::models::{Build, Review, Snapshot, User};

/// How a review was made besides its person, for "Approved by Claude Code for Ada": where it came from (`web`, `oauth`,
/// `personal_token` or `project_token`), the OAuth app, the agent that sent it and the token's name. A review in the web
/// app is `Via::default()`: a person, nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Via {
    pub source: &'static str,
    /// The OAuth app's name.
    pub client: Option<String>,
    /// The agent: the name it gave itself (`agent` on the tool), an `X-Agent` header, or the MCP client's name and
    /// version.
    pub agent: Option<String>,
    /// The personal or project token's name.
    pub token: Option<String>,
    /// The agent named itself: several agents sharing one token tell their reviews apart this way, so its name comes
    /// first ("visualci ci for Ada"), ahead of the token's.
    pub named: bool,
}

impl Default for Via {
    fn default() -> Self {
        Self { source: "web", client: None, agent: None, token: None, named: false }
    }
}

impl Via {
    /// The agent's own name (`agent` on the tool), when it gave one: it replaces the header's or the MCP client's.
    #[must_use]
    pub fn named(self, agent: Option<&str>) -> Self {
        match agent_name(agent) {
            Some(name) => Self { agent: Some(name), named: true, ..self },
            None => self,
        }
    }
}

/// An agent's name as it gave it: control characters dropped, runs of whitespace made one space, trimmed and at most
/// 100 characters. `None` when nothing is left.
#[must_use]
pub fn agent_name(raw: Option<&str>) -> Option<String> {
    let clean: String = raw?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect::<String>();
    let name = name.trim_end().to_string();
    (!name.is_empty()).then_some(name)
}

/// [`by`] for a query row with the review's `source`, `client_name`, `agent`, `token_name` and `agent_named`, and its person's name as
/// `approver`: who made it, or `None` with neither a review nor a person.
///
/// # Errors
/// When a column is missing or of another type.
pub fn by_row(r: &db::AnyRow) -> laravel::Result<Option<String>> {
    let person: Option<String> = r.try_get("approver")?;
    Ok(match r.try_get::<Option<String>>("source")? {
        Some(source) => Some(by(
            &source,
            r.try_get::<Option<String>>("client_name")?.as_deref(),
            r.try_get::<Option<String>>("agent")?.as_deref(),
            r.try_get::<Option<String>>("token_name")?.as_deref(),
            person.as_deref(),
            r.try_get::<Option<bool>>("agent_named")?.unwrap_or(false),
        )),
        None => person,
    })
}

/// Who made a review, as people read it after "Approved by": the person in the web app ("Ada Lovelace"), the agent for
/// its person ("Claude Code for Ada Lovelace"), or a project token ("a project token (GitHub Actions)"). VisualCI is
/// mostly used by agents, so an agent's review never reads as the person's own. An agent that named itself (`named`)
/// comes first: "visualci ci for Ada Lovelace", "visualci ci with a project token (CI)".
#[must_use]
pub fn by(
    source: &str,
    client: Option<&str>,
    agent: Option<&str>,
    token: Option<&str>,
    person: Option<&str>,
    named: bool,
) -> String {
    let person = person.unwrap_or("someone");
    let agent_name = client.or(agent).map(str::trim).filter(|a| !a.is_empty());
    let own = agent.map(str::trim).filter(|a| named && !a.is_empty());
    match (source, own) {
        ("web", _) => person.to_string(),
        ("oauth" | "personal_token", Some(own)) => format!("{own} for {person}"),
        (_, Some(own)) => match token {
            Some(t) => format!("{own} with a project token ({t})"),
            None => format!("{own} with a project token"),
        },
        _ => by_unnamed(source, agent_name, token, person),
    }
}

fn by_unnamed(source: &str, agent_name: Option<&str>, token: Option<&str>, person: &str) -> String {
    match source {
        "oauth" => format!("{} for {person}", agent_name.unwrap_or("an agent")),
        // A token's name is what its person called it ("Claude Code on the laptop"): it says more than the MCP
        // client's library name ("rmcp 3.12.0"), so it comes first.
        "personal_token" => format!("{} for {person}", token.or(agent_name).unwrap_or("an agent")),
        _ => match token {
            Some(t) => format!("a project token ({t})"),
            None => "a project token".to_string(),
        },
    }
}

pub use visualci_report::comment::Shown;

/// A build's reviews, newest first, at most `limit`.
///
/// # Errors
/// On a database error.
pub async fn shown(build_id: i64, limit: i64) -> laravel::Result<Vec<Shown>> {
    let reviews: Vec<Review> =
        db::query!("SELECT * FROM reviews WHERE build_id = {build_id} ORDER BY id DESC LIMIT {limit}")
            .select_as()
            .await?;
    let user_ids: Vec<i64> = reviews.iter().filter_map(|r| r.user_id).collect();
    let people: std::collections::HashMap<i64, String> = if user_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        User::query().filter(User::id.is_in(user_ids)).get().await?.into_iter().map(|u| (u.id, u.name)).collect()
    };
    Ok(reviews
        .into_iter()
        .map(|r| {
            let person = r.user_id.and_then(|id| people.get(&id)).map(String::as_str);
            Shown {
                by: by(
                    &r.source,
                    r.client_name.as_deref(),
                    r.agent.as_deref(),
                    r.token_name.as_deref(),
                    person,
                    r.agent_named,
                ),
                action: r.action,
                note: r.note,
                snapshots: r.snapshot_ids.len(),
                created_at: r.created_at.to_string(),
            }
        })
        .collect())
}

/// The note on a build approved with uncommitted changes.
pub const DIRTY_APPROVAL: &str = "This build ran with uncommitted changes, so approving it set baselines for its own \
environment's screenshots only: approved documents and text weren't made baselines. Commit, run again and approve that \
build.";

/// Approve or reject the build, or some of its changed snapshots (by id). Approving every change approves the build.
/// Only the build's own rows are ever written: a snapshot it reads from an earlier build is unchanged, so it's never a
/// target.
///
/// # Errors
/// `Ok(Err(message))` when the build can't be reviewed (not completed, a bad action, an open comment thread on an
/// approval); `Err` on a database error.
pub async fn review(
    mut build: Build,
    user_id: Option<i64>,
    via: &Via,
    action: &str,
    snapshot_ids: Option<Vec<i64>>,
    note: Option<&str>,
) -> laravel::Result<Result<Build, String>> {
    if build.state != "completed" {
        return Ok(Err("only completed builds can be reviewed".into()));
    }
    if let Some(id) = build.covered_by_build_id {
        let number = Build::find(id).await?.map(|b| b.number).unwrap_or_default();
        return Ok(Err(super::reruns::not_reviewable(number)));
    }
    let verdict = match action {
        "approve" => "approved",
        "reject" => "rejected",
        _ => return Ok(Err("action must be approve or reject".into())),
    };
    let snapshots = super::snapshots::of_build(build.id).await?;
    // A snapshot whose test crashed (sc-9177) has nothing to approve: approving it would pass CI over the crash. Named,
    // it's refused; "approve all" approves the rest and leaves it failed (`failed_skipped` says how many).
    if verdict == "approved"
        && let Some(ids) = &snapshot_ids
        && let Some(failed) = snapshots.iter().find(|s| s.state == "failed" && ids.contains(&s.id))
    {
        return Ok(Err(format!("{} failed to generate: fix the test, then push", failed.name)));
    }
    let targets: Vec<&Snapshot> = snapshots
        .iter()
        .filter(|s| is_change(s) && !s.sourced)
        .filter(|s| snapshot_ids.as_ref().is_none_or(|ids| ids.contains(&s.id)))
        .collect();
    // Nothing to reject: a rejection over no snapshots would read "Rejected" on a build that stays approved. A failed
    // snapshot is something to reject: a build with only failures can still be rejected.
    let failed =
        snapshots.iter().any(|s| s.state == "failed" && snapshot_ids.as_ref().is_none_or(|ids| ids.contains(&s.id)));
    if verdict == "rejected" && targets.is_empty() && !failed {
        return Ok(Err(format!("build #{} has no changes to reject", build.number)));
    }
    // An open comment thread blocks approving its snapshot, and an open build-level one every change on the branch:
    // someone asked something, and it needs an answer first. Rejecting still works.
    if verdict == "approved" {
        let keys: Vec<(String, String)> = targets.iter().map(|s| (s.name.clone(), s.platform.clone())).collect();
        let open = super::comments::open_on(build.project_id, &build.branch, &keys).await?;
        if let Some(t) = open.first() {
            let line = super::comments::first_line(t.id).await?;
            let more =
                if open.len() > 1 { format!(" (and {} more open threads)", open.len() - 1) } else { String::new() };
            let on = match t.build_id {
                Some(id) if id != build.id => {
                    format!(" on build #{}", Build::find(id).await?.map(|b| b.number).unwrap_or_default())
                }
                _ => String::new(),
            };
            let what = if super::comments::is_build_level(t) {
                format!("{} has an open review note", build.branch)
            } else {
                format!("{} has an open comment thread", t.snapshot_name)
            };
            return Ok(Err(format!(
                "{what}{on} (thread {}): \"{line}\"{more}. Answer it, then resolve it (resolve_comment with thread \
                 \"{}\", or review with resolve: true) before approving, or reject.",
                t.pid, t.pid
            )));
        }
    }
    let ids: Vec<i64> = targets.iter().map(|s| s.id).collect();
    if !ids.is_empty() {
        db::query!("UPDATE snapshots SET review = {verdict}, updated_at = now() WHERE id IN ({...ids})")
            .update()
            .await?;
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(2000).collect::<String>());
    let review = create!(Review {
        build_id: build.id,
        user_id: user_id,
        action: action,
        snapshot_ids: Json(ids.clone()),
        client_name: via.client.clone(),
        agent: via.agent.clone(),
        source: via.source,
        token_name: via.token.clone(),
        agent_named: via.named,
        note: note,
    })
    .await?;
    let mut skipped = 0;
    if verdict == "approved" {
        // Each approved snapshot is a baseline for this branch (and environment, for screenshots) from now on.
        let fresh: Vec<&Snapshot> =
            targets.iter().filter(|s| s.review.as_deref() != Some("approved")).copied().collect();
        skipped = super::baselines::record(&build, &fresh, user_id, Some(review.id), "review").await?;
        // Approved here too, where a base-branch build's approval had settled it: the approval is this review's now,
        // and rejecting that build no longer takes it back (`inherited::unsettle_on_rejection`).
        // By name and platform: a removal's row has no snapshot id.
        let (bid, rid) = (build.id, review.id);
        for s in targets.iter().filter(|s| s.review.as_deref() == Some("approved")) {
            let (name, platform) = (s.name.as_str(), s.platform.as_str());
            db::query!(
                "UPDATE baselines SET approval = 'review', approved_by = {user_id}, review_id = {rid}, \
                   inherited_from_build_id = NULL \
                 WHERE build_id = {bid} AND approval = 'inherited' AND name = {name} AND platform = {platform}"
            )
            .update()
            .await?;
        }
        // Pictures of what's approved now settle (`derived`), before the approvals reach a merge's base branch.
        super::derived::apply(&build).await?;
        // Approved after its pull request merged: the approvals reach the base branch too.
        super::baselines::reach_merges(&build).await?;
    } else {
        // Rejecting what was approved withdraws the baselines that approval made.
        let was_approved: Vec<&Snapshot> =
            targets.iter().filter(|s| s.review.as_deref() == Some("approved")).copied().collect();
        super::baselines::withdraw(&build, &was_approved).await?;
        // A picture of a snapshot rejected now waits again
        super::derived::apply(&build).await?;
    }

    let snapshots = super::snapshots::of_build(build.id).await?;
    let changes: Vec<&Snapshot> = snapshots.iter().filter(|s| is_change(s)).collect();
    let review_state = if changes.iter().any(|s| s.review.as_deref() == Some("rejected")) {
        "rejected"
    } else if snapshots.iter().any(|s| s.state == "failed") {
        // Never approved while a test crashed: the build stays failed whatever its other changes' reviews
        "none"
    } else if changes.iter().all(|s| s.review.as_deref() == Some("approved")) {
        "approved"
    } else {
        "pending"
    };
    let mut warnings: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    if skipped > 0 && !warnings.iter().any(|w| w == DIRTY_APPROVAL) {
        warnings.push(DIRTY_APPROVAL.to_string());
    }
    let warnings = serde_json::json!(warnings);
    let review_state = review_state.to_string();
    update!(build { review_state, warnings }).await?;
    Ok(Ok(build))
}

/// How many of a build's snapshots failed to generate: an approval of the whole build skips them (`review`).
///
/// # Errors
/// On a database error.
pub async fn failed_skipped(build: &Build) -> laravel::Result<usize> {
    Ok(super::snapshots::of_build(build.id).await?.iter().filter(|s| s.state == "failed").count())
}

/// Once this build is approved or rejected, the older pending builds it covers are superseded: the same project, build
/// name and environment, finished, on this build's history (their commit is among its ancestors), and on its branch or
/// the default branch. Another branch's build (a stacked pull request's, under this one) keeps its own verdict: a
/// "Superseded" check is neutral, which passes a required check, and its changes were never reviewed (sc-11034). On
/// this branch, its head's check carries the verdict. Returns their ids, for their checks.
///
/// # Errors
/// On a database error.
pub async fn supersede_older(build: &Build) -> laravel::Result<Vec<i64>> {
    if !matches!(build.review_state.as_str(), "approved" | "rejected") || build.parent_commits.is_empty() {
        return Ok(Vec::new());
    }
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let parents: Vec<String> = build.parent_commits.to_vec();
    let rows = db::query!(
        "UPDATE builds SET review_state = 'superseded', superseded_by_build_id = {id}, updated_at = now() \
         WHERE project_id = {project_id} AND name = {name} AND environment = {environment} AND id < {id} \
           AND state = 'completed' AND review_state = 'pending' AND commit_sha IN ({...parents}) \
           AND (branch = {branch} OR branch = (SELECT default_branch FROM projects WHERE id = {project_id})) \
         RETURNING id"
    )
    .select()
    .await?;
    Ok(rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()).collect())
}

/// Accept a changed page as a variant (an alternative baseline image for that page: both versions are fine), or ignore
/// its change (this exact diff, by fingerprint, in every later build). The snapshot stops being changed when none of
/// its pages are. Returns the build, recounted. A snapshot the build reads from an earlier build is unchanged there,
/// and its rows are that build's: it's refused.
///
/// # Errors
/// `Ok(Err(message))` when the page isn't a changed page or the action is unknown; `Err` on a database error.
pub async fn page_action(
    snapshot: Snapshot,
    build: Build,
    project_id: i64,
    position: i32,
    action: &str,
    user_id: Option<i64>,
    agent: Option<&str>,
) -> laravel::Result<Result<Build, String>> {
    use crate::models::SnapshotPage;
    let agent = agent_name(agent);
    let refused = || Ok(Err("only a changed page can be accepted as a variant or ignored".to_string()));
    if snapshot.sourced {
        return refused();
    }
    let Some(mut page) = SnapshotPage::query()
        .filter(SnapshotPage::snapshot_id.eq(snapshot.id) & SnapshotPage::position.eq(position))
        .first()
        .await?
    else {
        return refused();
    };
    if page.state != "changed" || page.op != "changed" {
        return refused();
    }
    let new_state = match action {
        "variant" => {
            let Some(image) = page.head_image.clone() else { return Ok(Err("the page has no image".into())) };
            // The same image accepted already (from another build, or a second click) is the same variant: keep the
            // first and still mark this page (VISUALCI-PROD-SERVER-V).
            let (name, platform, index) =
                (snapshot.name.as_str(), snapshot.platform.as_str(), page.head_index.unwrap_or(0));
            let (build_id, snapshot_id) = (build.id, snapshot.id);
            db::query!(
                "INSERT INTO variants (project_id, name, platform, page_index, image, build_id, snapshot_id,
                   created_by, created_agent, created_at, updated_at)
                 VALUES ({project_id}, {name}, {platform}, {index}, {image}, {build_id}, {snapshot_id}, {user_id},
                   {agent}, now(), now())
                 ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
            "variant"
        }
        "ignore" => {
            let Some(diff_id) = page.diff_id else { return Ok(Err("the page has no diff to ignore".into())) };
            let Some(fingerprint) = crate::models::Diff::find_or_fail(diff_id).await?.fingerprint else {
                return Ok(Err("the diff has no fingerprint".into()));
            };
            // The same change ignored already (in another build, or a second click) is the same ignored change: keep
            // the first and still mark this page (VISUALCI-PROD-SERVER-V).
            let (name, platform, index) =
                (snapshot.name.as_str(), snapshot.platform.as_str(), page.head_index.unwrap_or(0));
            let (build_id, snapshot_id) = (build.id, snapshot.id);
            db::query!(
                "INSERT INTO ignored_changes (project_id, name, platform, fingerprint, page_index, diff_id, build_id,
                   snapshot_id, created_by, created_agent, created_at, updated_at)
                 VALUES ({project_id}, {name}, {platform}, {fingerprint}, {index}, {diff_id}, {build_id},
                   {snapshot_id}, {user_id}, {agent}, now(), now())
                 ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
            "ignored"
        }
        _ => return Ok(Err("action must be variant or ignore".into())),
    };
    update!(page { state: new_state }).await?;
    let id = snapshot.id;
    // Its changed-page count changed: the build page rereads the rows changed since its last read (sc-10101).
    db::query!("UPDATE snapshots SET updated_at = now() WHERE id = {id}").update().await?;
    let remaining = SnapshotPage::query()
        .filter(SnapshotPage::snapshot_id.eq(id) & SnapshotPage::state.eq("changed"))
        .count()
        .await?;
    if remaining == 0 && snapshot.state == "changed" {
        let ignored = SnapshotPage::query()
            .filter(SnapshotPage::snapshot_id.eq(id) & SnapshotPage::state.eq("ignored"))
            .count()
            .await?;
        let state = if ignored > 0 { "ignored" } else { "unchanged" };
        db::query!("UPDATE snapshots SET state = {state}, updated_at = now() WHERE id = {id}").update().await?;
    }
    Ok(Ok(super::processing::recount(build).await?))
}

#[cfg(test)]
mod tests {
    use super::{agent_name, by};

    #[test]
    fn says_who_and_through_what() {
        let by = |s, c, a, t, p| by(s, c, a, t, p, false);
        assert_eq!(by("web", None, None, None, Some("Ada")), "Ada");
        assert_eq!(by("oauth", Some("Claude Code"), Some("claude-code 2.1"), None, Some("Ada")), "Claude Code for Ada");
        let named = by("personal_token", None, Some("rmcp 3.12.0"), Some("Claude Code on the laptop"), Some("Ada"));
        assert_eq!(named, "Claude Code on the laptop for Ada");
        assert_eq!(by("personal_token", None, Some("codex 1.0"), None, Some("Ada")), "codex 1.0 for Ada");
        assert_eq!(by("personal_token", None, None, None, Some("Ada")), "an agent for Ada");
        assert_eq!(by("project_token", None, None, Some("GitHub Actions"), None), "a project token (GitHub Actions)");
        assert_eq!(by("project_token", None, Some("claude-code 2.1"), Some("CI"), None), "a project token (CI)");
    }

    /// An agent that named itself (sc-10641) leads, ahead of the token's name and the OAuth app's.
    #[test]
    fn a_named_agent_comes_first() {
        let named = |s, c, a, t, p| by(s, c, a, t, p, true);
        assert_eq!(
            named("personal_token", None, Some("visualci ci"), Some("laptop"), Some("Ada")),
            "visualci ci for Ada"
        );
        assert_eq!(named("oauth", Some("Claude Code"), Some("worker 3"), None, Some("Ada")), "worker 3 for Ada");
        let ci = named("project_token", None, Some("visualci ci"), Some("CI"), None);
        assert_eq!(ci, "visualci ci with a project token (CI)");
        assert_eq!(named("web", None, Some("visualci ci"), None, Some("Ada")), "Ada", "the web app is the person");
    }

    #[test]
    fn an_agents_name_is_cleaned_up() {
        assert_eq!(agent_name(Some("  visualci\u{7}  ci\n")).as_deref(), Some("visualci ci"));
        assert_eq!(agent_name(Some(&"x".repeat(300))).map(|n| n.chars().count()), Some(100));
        assert_eq!(agent_name(Some("\n\t\u{1b}")), None);
        assert_eq!(agent_name(None), None);
    }
}
