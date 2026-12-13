//! `recompare_build` (sc-12763): a project's reviewers settle one finished build again against today's settings, for
//! a build compared before a tolerance applied, from its stored diffs ([`domain::retolerate`]): no new renders, no
//! credits, and reviews already given stay.

use schemars::JsonSchema;
use serde::Deserialize;

use super::*;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecompareArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
    /// Only say what would change.
    #[serde(default)]
    pub dry_run: bool,
}

#[tool_router(router = recompare_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Compare a finished build again against the project's settings today (max_changed, and the 4 px default for screenshots), from the diffs it has: for a build compared before a tolerance applied. Each change the tolerance now allows becomes within tolerance, and a build left with no changes passes. No new renders or credits, and snapshots already reviewed keep their review. Only a completed build waiting for a review; dry_run says what would change. Answers the snapshot counts before and after.",
        annotations(
            title = "Compare a build again",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn recompare_build(
        &self,
        Parameters(args): Parameters<RecompareArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "compare builds again"));
        // Settling a change clears it without an approval, so it takes the right to approve
        need!(Self::may_review(&rc, &project, "approve"));
        let Some(build) = Self::find_build(&project, &args.build).await? else {
            return Ok(tool_error(format!("no build {} in this project", &*args.build)));
        };
        let (id, number) = (build.id, build.number);
        let before = domain::retolerate::counts(id).await.map_err(internal)?;
        let settled = match domain::retolerate::apply(&project, build, args.dry_run).await.map_err(internal)? {
            Ok(settled) => settled,
            Err(why) => return Ok(tool_error(why)),
        };
        if !args.dry_run && settled.pages > 0 {
            // Its check and pull request comment follow: the build is pending, so its pull request is still open
            Self::changed(&Build::find_or_fail(id).await.map_err(internal)?).await?;
        }
        let after = if args.dry_run { None } else { Some(domain::retolerate::counts(id).await.map_err(internal)?) };
        let summary = match (settled.pages, settled.snapshots.len(), args.dry_run) {
            (0, _, _) => "Nothing changed: every change is still over the tolerance.".to_string(),
            (pages, unchanged, true) => {
                format!("{pages} page(s) would be within tolerance, leaving {unchanged} snapshot(s) unchanged.")
            }
            (pages, unchanged, false) => {
                format!("{pages} page(s) are now within tolerance, and {unchanged} snapshot(s) unchanged.")
            }
        };
        Ok(structured(json!({
            "build": number,
            "dry_run": args.dry_run,
            "summary": summary,
            "pages_within_tolerance": settled.pages,
            "now_unchanged": settled.snapshots,
            "before": before,
            "after": after,
            "conclusion": settled.conclusion,
            "review_state": settled.review_state,
        })))
    }
}
