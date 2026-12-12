//! A rejected build says how to clear it (sc-10003). A rejected change fails its suite's check until a build sends that
//! suite's snapshots again: a build that skips the suite follows or carries the rejection (`reruns`), and must never pass
//! over it (#280). So the build page, the check and the MCP answers name the way out: push a fix, or re-run the capture
//! on the newest commit when the change was flaky. A reviewer can reject a change as flaky (`review` with
//! `reason: "flaky"`): the check then reads "rejected as flaky: re-capture", the flaky hint lists the snapshot, and the
//! rejection still fails the check until a fresh capture.

use laravel::db;
use serde_json::{Value, json};

use crate::models::{Build, Review};

/// The one rejection reason there is.
pub const FLAKY: &str = "flaky";

/// Refuse a reason this review can't take: only `flaky`, and only with `reject`.
#[must_use]
pub fn refused(action: &str, reason: Option<&str>) -> Option<String> {
    match reason {
        None => None,
        Some(FLAKY) if action == "reject" => None,
        Some(FLAKY) => Some("`reason` goes with `reject`".into()),
        Some(other) => Some(format!("unknown reason {other:?}: the only one is \"flaky\"")),
    }
}

/// After a review of build `build_id`: record its reason on the review just made, and on the snapshots it reviewed (an
/// approval or a plain rejection clears an earlier "flaky").
///
/// # Errors
/// On a database error.
pub async fn record(build_id: i64, reason: Option<&str>) -> laravel::Result<()> {
    let Some(review) =
        Review::query().filter(Review::build_id.eq(build_id)).order_by(Review::id.desc()).first().await?
    else {
        return Ok(());
    };
    let (rid, ids) = (review.id, review.snapshot_ids.0.clone());
    if reason.is_some() {
        db::query!("UPDATE reviews SET reason = {reason} WHERE id = {rid}").update().await?;
    }
    if !ids.is_empty() {
        db::query!("UPDATE snapshots SET rejected_reason = {reason} WHERE id IN ({...ids})").update().await?;
    }
    Ok(())
}

/// The names and platforms of a build's changes rejected as flaky: one more source of the flaky hint.
///
/// # Errors
/// On a database error.
pub async fn flaky_of(build_id: i64) -> laravel::Result<Vec<(String, String)>> {
    let rows = db::query!(
        "SELECT name, platform FROM snapshots WHERE build_id = {build_id} AND review = 'rejected' \
           AND rejected_reason = 'flaky'"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok((r.try_get("name")?, r.try_get("platform")?))).collect()
}

/// How a rejected build is cleared: whether its rejected changes were all rejected as flaky, the build the rejection
/// came from when this one only follows or carries it, its suite, and its CI job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub flaky: bool,
    /// What the changes rejected as flaky likely have in common ([`super::unstable::advice`]).
    likely: Option<String>,
    pub from_build: Option<i32>,
    suite: String,
    job_url: Option<String>,
}

/// A rejected build's [`Hint`]; none for any other build.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<Option<Hint>> {
    if build.review_state != "rejected" {
        return Ok(None);
    }
    let job_url = build.environment_info.get("job_url").and_then(Value::as_str).map(str::to_string);
    // A build that follows another (it was sent no snapshots: `reruns::follow`) shows that build's result
    if let Some(covered) = build.covered_by_build_id
        && let Some(covered) = Build::find(covered).await?
    {
        let (flaky, likely) = (all_flaky(covered.id).await?, super::unstable::advice(covered.id, true).await?);
        let suite = build.name.clone();
        return Ok(Some(Hint { flaky, likely, from_build: Some(covered.number), suite, job_url }));
    }
    let id = build.id;
    let reviewed_here: Option<i64> =
        db::query!("SELECT id FROM reviews WHERE build_id = {id} AND action = 'reject' LIMIT 1").scalar().await?;
    let from_build = match reviewed_here {
        Some(_) => None,
        // Carried from the branch's newest rejected build of the suite (`reruns::keep_rejections`)
        None => {
            let (project_id, branch, name, mode, environment) =
                (build.project_id, &build.branch, &build.name, &build.mode, &build.environment);
            db::query!(
                "SELECT MAX(number) FROM builds WHERE project_id = {project_id} AND branch = {branch} \
                   AND name = {name} AND mode = {mode} AND environment = {environment} AND id < {id} \
                   AND review_state = 'rejected' AND covered_by_build_id IS NULL"
            )
            .scalar::<Option<i32>>()
            .await?
            .flatten()
        }
    };
    let (flaky, likely) = (all_flaky(id).await?, super::unstable::advice(id, true).await?);
    Ok(Some(Hint { flaky, likely, from_build, suite: build.name.clone(), job_url }))
}

/// Whether a build has rejected changes and every one was rejected as flaky.
async fn all_flaky(build_id: i64) -> laravel::Result<bool> {
    let counts = db::query!(
        "SELECT COUNT(*) AS total, COUNT(*) FILTER (WHERE rejected_reason = 'flaky') AS flaky FROM snapshots \
         WHERE build_id = {build_id} AND review = 'rejected' AND state IN ('changed', 'added', 'removed')"
    )
    .select()
    .await?;
    let Some(row) = counts.first() else { return Ok(false) };
    let (total, flaky): (i64, i64) = (row.try_get("total")?, row.try_get("flaky")?);
    Ok(total > 0 && flaky == total)
}

impl Hint {
    /// "this suite", or "the android suite".
    fn suite(&self) -> String {
        if self.suite == "default" { "this suite".into() } else { format!("the {} suite", self.suite) }
    }

    /// The build page's line: "Rejected: push a fix, or re-run the capture if it was flaky".
    #[must_use]
    pub fn short(&self) -> String {
        let what = if self.flaky { "Rejected as flaky" } else { "Rejected" };
        let from = self.from_build.map_or_else(String::new, |n| format!(" in build #{n}"));
        let how = if self.flaky {
            "re-run the capture on the newest commit"
        } else {
            "push a fix, or re-run the capture if it was flaky"
        };
        format!("{what}{from}: {how}")
    }

    /// The whole explanation, for the check summary, MCP answers and the build page's tooltip.
    #[must_use]
    pub fn full(&self) -> String {
        let suite = self.suite();
        let mut text = match self.from_build {
            Some(n) => format!(
                "Build #{n} rejected these changes, and this build didn't send {suite}'s snapshots again, so it \
                 carries the rejection. "
            ),
            None => String::new(),
        };
        text.push_str(&if self.flaky {
            format!(
                "The changes were rejected as flaky. To clear them, re-run {suite}'s capture on the newest commit: a \
                 build that sends {suite}'s snapshots again compares them afresh. Until then, builds that skip {suite} \
                 carry the rejection, and its check fails."
            ) + &self.likely.as_ref().map_or_else(String::new, |l| format!(" {l}"))
        } else {
            format!(
                "A rejected change fails {suite}'s check until a build sends {suite}'s snapshots again: builds that \
                 skip {suite} carry the rejection. Push a fix, or if the change was flaky, re-run {suite}'s capture \
                 on the newest commit."
            )
        });
        if let Some(url) = &self.job_url {
            text.push_str(&format!(" This build's CI job: {url}"));
        }
        text
    }

    /// `{short, full, flaky, from_build}`, for the build page and MCP answers.
    #[must_use]
    pub fn json(&self) -> Value {
        json!({ "short": self.short(), "full": self.full(), "flaky": self.flaky, "from_build": self.from_build })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(flaky: bool, from_build: Option<i32>, suite: &str) -> Hint {
        Hint { flaky, likely: None, from_build, suite: suite.into(), job_url: None }
    }

    #[test]
    fn the_short_line_names_the_way_out() {
        assert_eq!(hint(false, None, "default").short(), "Rejected: push a fix, or re-run the capture if it was flaky");
        assert_eq!(hint(true, None, "default").short(), "Rejected as flaky: re-run the capture on the newest commit");
        assert_eq!(
            hint(false, Some(7), "android").short(),
            "Rejected in build #7: push a fix, or re-run the capture if it was flaky"
        );
        assert_eq!(
            hint(true, Some(7), "android").short(),
            "Rejected as flaky in build #7: re-run the capture on the newest commit"
        );
    }

    #[test]
    fn the_full_text_names_the_suite_where_the_rejection_came_from_and_the_job() {
        let carried = hint(false, Some(7), "android").full();
        assert!(carried.starts_with("Build #7 rejected these changes, and this build didn't send the android suite's"));
        assert!(carried.contains("re-run the android suite's capture on the newest commit."), "{carried}");
        let mut flaky = hint(true, None, "default");
        flaky.job_url = Some("https://ci.example/job/1".into());
        let flaky = flaky.full();
        assert!(flaky.starts_with("The changes were rejected as flaky. To clear them, re-run this suite's capture"));
        assert!(flaky.ends_with(" This build's CI job: https://ci.example/job/1"), "{flaky}");
        // With a likely cause from the captures' pixels, it says what to fix before the job
        let mut likely = hint(true, None, "default");
        likely.likely = Some("1 unstable change. Likely an image that hadn't loaded.".into());
        assert!(likely.full().ends_with("its check fails. 1 unstable change. Likely an image that hadn't loaded."));
        assert!(!hint(false, None, "default").full().contains("Likely"), "only with a cause");
    }

    #[test]
    fn only_flaky_and_only_with_reject() {
        assert_eq!(refused("reject", Some("flaky")), None);
        assert_eq!(refused("approve", None), None);
        assert!(refused("approve", Some("flaky")).is_some_and(|e| e.contains("goes with `reject`")));
        assert!(refused("reject", Some("ugly")).is_some_and(|e| e.contains("the only one is \"flaky\"")));
    }
}
