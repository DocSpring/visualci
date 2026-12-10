//! Charging: what a build used ([`Usage`]), charging its organization for it ([`charge`]), and stopping a build whose
//! organization is out of credits ([`stop_if_out_of_credits`], [`OUT_OF_CREDITS`]).

use super::*;

/// `error_code` of a build that wasn't compared because its organization had no credits left.
pub const OUT_OF_CREDITS: &str = "out_of_credits";

/// What a build used, by kind of work.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub snapshot_checks: i64,
    pub text_diffs: i64,
    pub image_diffs: i64,
    pub rendered_pages: i64,
    /// Base pages drawn again only because VisualCI's renderer was upgraded: listed, never charged.
    #[serde(default)]
    pub renderer_update_pages: i64,
    /// Groups that matched their baselines, or 1 for a whole-manifest match.
    #[serde(default)]
    pub groups_checked: i64,
}

impl Usage {
    #[must_use]
    pub fn credits(&self) -> i64 {
        self.snapshot_checks * CREDITS_PER_SNAPSHOT_CHECK
            + self.groups_checked * CREDITS_PER_GROUP_CHECK
            + self.text_diffs * CREDITS_PER_TEXT_DIFF
            + self.image_diffs * CREDITS_PER_IMAGE_DIFF
            + self.rendered_pages * CREDITS_PER_RENDERED_PAGE
    }

    /// "120 snapshots checked, 2 image diffs, 3 pages drawn", leaving out what's zero.
    #[must_use]
    pub fn describe(&self) -> String {
        let plural = |n: i64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        [
            (self.snapshot_checks, "snapshot checked", "snapshots checked"),
            (self.groups_checked, "group checked", "groups checked"),
            (self.text_diffs, "text diff", "text diffs"),
            (self.image_diffs, "image diff", "image diffs"),
            (self.rendered_pages, "page drawn", "pages drawn"),
            (
                self.renderer_update_pages,
                "page redrawn (renderer update, not charged)",
                "pages redrawn (renderer update, not charged)",
            ),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(n, one, many))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// Charge the organization for this build: every snapshot it sent (carried-forward snapshots weren't sent), the text
/// and image diffs it computed, the PDF pages it drew and the groups it checked. Charges only what wasn't charged
/// before (an early comparison charges as it goes), and records the total in `builds.charged`.
///
/// # Errors
/// On a database error.
pub async fn charge(build: &Build) -> laravel::Result<()> {
    // Its own short transaction under the build's advisory lock (a savepoint inside the conclusion's), so two charges
    // of one build (a run's, an early comparison's) never both charge the same delta.
    db::transaction(async |_| {
        lock(build.id).await?;
        charge_locked(build).await
    })
    .await
}

pub(super) async fn charge_locked(build: &Build) -> laravel::Result<()> {
    let project = Project::find_or_fail(build.project_id).await?;
    let mut fresh = Build::find_or_fail(build.id).await?;
    let charged: Usage = serde_json::from_value(fresh.charged.clone()).unwrap_or_default();
    let id = build.id;
    let row = db::query!(
        "SELECT \
           (SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND state <> 'removed')::BIGINT AS checks, \
           (SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND kind = 'text' AND state = 'changed')::BIGINT AS text_diffs, \
           (SELECT COALESCE(SUM(jsonb_array_length(r.pages)), 0) FROM renders r \
             WHERE r.made_by_build_id = {id} AND NOT r.renderer_update)::BIGINT AS pages, \
           (SELECT COALESCE(SUM(jsonb_array_length(r.pages)), 0) FROM renders r \
             WHERE r.made_by_build_id = {id} AND r.renderer_update)::BIGINT AS renderer_update_pages, \
           (SELECT COUNT(DISTINCT d.id) FROM diffs d JOIN snapshot_pages p ON p.diff_id = d.id \
             JOIN snapshots s ON s.id = p.snapshot_id WHERE s.build_id = {id} AND d.made_by_build_id = {id})::BIGINT AS image_diffs"
    )
    .select_one()
    .await?;
    let get = |name: &str| -> i64 { row.as_ref().and_then(|r| r.try_get(name).ok()).unwrap_or(0) };
    let usage = Usage {
        snapshot_checks: get("checks"),
        text_diffs: get("text_diffs"),
        image_diffs: get("image_diffs"),
        rendered_pages: get("pages"),
        renderer_update_pages: get("renderer_update_pages"),
        groups_checked: groups::checks(&fresh).await?,
    };
    let delta = Usage {
        snapshot_checks: (usage.snapshot_checks - charged.snapshot_checks).max(0),
        text_diffs: (usage.text_diffs - charged.text_diffs).max(0),
        image_diffs: (usage.image_diffs - charged.image_diffs).max(0),
        rendered_pages: (usage.rendered_pages - charged.rendered_pages).max(0),
        renderer_update_pages: (usage.renderer_update_pages - charged.renderer_update_pages).max(0),
        groups_checked: (usage.groups_checked - charged.groups_checked).max(0),
    };
    let amount = delta.credits();
    // Pages redrawn for a renderer update cost nothing, but the credit history still lists them (a 0-credit line when
    // they come alone).
    if amount > 0 || delta.renderer_update_pages > 0 {
        let reference = format!("build {}/{}: {}", project.slug, build.number, delta.describe());
        credits::spend(
            project.organization_id,
            amount,
            "build",
            Some(&reference),
            Some(Spender::for_build(&project, &fresh)),
            Some(build.id),
        )
        .await?;
    }
    let total = Usage {
        snapshot_checks: usage.snapshot_checks.max(charged.snapshot_checks),
        text_diffs: usage.text_diffs.max(charged.text_diffs),
        image_diffs: usage.image_diffs.max(charged.image_diffs),
        rendered_pages: usage.rendered_pages.max(charged.rendered_pages),
        renderer_update_pages: usage.renderer_update_pages.max(charged.renderer_update_pages),
        groups_checked: usage.groups_checked.max(charged.groups_checked),
    };
    let charged = serde_json::to_value(total).unwrap_or_default();
    update!(fresh { charged }).await?;
    Ok(())
}

/// [`stop_if_out_of_credits`] for a request (finalizing a build through the API or MCP): it fails the build at once
/// only when no automatic pack could help. When one could, the build stays processing and its job, which runs this
/// check again before comparing anything, buys the pack: a request never waits on Stripe's calls (sc-9146).
///
/// # Errors
/// On a database error.
pub async fn stop_if_out_of_credits_without_reloading(build: Build) -> laravel::Result<Build> {
    if build.state != "processing" {
        return Ok(build);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let spender = Spender::for_build(&project, &build);
    if credits::out_of_credits_for(&org, spender).await?
        && !spender.pool_only
        && crate::billing::reload::may_reload(&org).await?
    {
        return Ok(build);
    }
    stop_if_out_of_credits(build).await
}

/// Fail a build that's processing when its organization is out of credits, after billing's chance to reload (the
/// `CreditsRanOut` event's listeners run first). Billing's listeners hear `BuildStoppedForCredits` (the monthly email).
///
/// # Errors
/// On a database error.
pub async fn stop_if_out_of_credits(mut build: Build) -> laravel::Result<Build> {
    if build.state != "processing" {
        return Ok(build);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let spender = Spender::for_build(&project, &build);
    let org = Organization::find_or_fail(project.organization_id).await?;
    if !credits::out_of_credits_for(&org, spender).await? {
        return Ok(build);
    }
    // A fork pull request's build only ever had the open source pool: it never buys a pack
    if spender.pool_only {
        let error = Some(
            "This fork pull request's build wasn't compared: the open source pool is used up for the month, and \
             builds from forks never spend the organization's own credits. Send its snapshots from a workflow_run \
             workflow instead."
                .to_string(),
        );
        update!(build { state: "failed", error_code: Some(OUT_OF_CREDITS.to_string()), error }).await?;
        return Ok(build);
    }
    CreditsRanOut { organization_id: org.id }.dispatch().await?;
    let org = Organization::find_or_fail(org.id).await?;
    if !credits::out_of_credits_for(&org, spender).await? {
        return Ok(build);
    }
    let plan = crate::billing::plan_by_id(&org.plan);
    let what_now = if plan.credit_packs {
        "Buy a credit pack on the billing page, or raise the limit on automatic reloads."
    } else {
        "Upgrade to Team on the billing page, or wait for the allowance to renew on the 1st."
    };
    let error = Some(format!(
        "{} has used this month's {} credits on the {} plan and has no pack credits left, so this build wasn't \
         compared. {what_now}",
        org.name,
        credits::thousands(crate::domain::credit_overrides::allowance_of(org.id, &org.plan).await?),
        plan.name
    ));
    update!(build { state: "failed", error_code: Some(OUT_OF_CREDITS.to_string()), error }).await?;
    BuildStoppedForCredits { build_id: build.id, organization_id: org.id }.dispatch().await?;
    Ok(build)
}
