//! A review that answers the branch's open review notes (build-level threads, [`super::comments::start_on_build`]):
//! "Resolve and approve" in the web app, `review` with `resolve: true` over MCP (sc-11779).

use crate::models::Build;

use super::reviews::{Via, review};

/// What a reviewer asked for: the action (`approve` or `reject`), the snapshots (all the build's changes when
/// `None`), their note, whether to resolve the branch's open review notes first (only with `approve`), and the
/// rejection's reason (`flaky`, only with `reject`: [`super::rejections`]).
pub struct Request<'a> {
    pub action: &'a str,
    pub snapshot_ids: Option<Vec<i64>>,
    pub note: Option<&'a str>,
    pub resolve: bool,
    pub reason: Option<&'a str>,
}

/// Review a build under its lock, first resolving its branch's open review notes when the request says so, as
/// `agent` when one acts. A refused review leaves them open: the resolve is rolled back with it.
///
/// # Errors
/// `Ok(Err(message))` for a refused review; `Err` on a database error.
pub async fn review_resolving(
    build_id: i64,
    user_id: Option<i64>,
    via: &Via,
    agent: Option<&str>,
    r: Request<'_>,
) -> laravel::Result<Result<Build, String>> {
    let Request { action, snapshot_ids, note, resolve, reason } = r;
    if resolve && action != "approve" {
        return Ok(Err("`resolve` goes with `approve`: it resolves the build's open review note first".into()));
    }
    if let Some(refused) = super::rejections::refused(action, reason) {
        return Ok(Err(refused));
    }
    let refused = std::sync::Mutex::new(None::<String>);
    let reviewed = laravel::db::transaction(async |_| {
        // Under the build's lock, so two approvals at once can't both record the same baselines.
        super::processing::lock(build_id).await?;
        let fresh = Build::find_or_fail(build_id).await?;
        if resolve {
            super::comments::resolve_on_build(&fresh, user_id, agent).await?;
        }
        let reviewed = Box::pin(review(fresh, user_id, via, action, snapshot_ids.clone(), note)).await?;
        if let (true, Err(message)) = (resolve, &reviewed) {
            *refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
            return Err(laravel::Error::msg("refused"));
        }
        if let Ok(build) = &reviewed {
            super::rejections::record(build.id, reason).await?;
        }
        Ok(reviewed)
    })
    .await;
    match refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        Some(message) => Ok(Err(message)),
        None => reviewed,
    }
}
