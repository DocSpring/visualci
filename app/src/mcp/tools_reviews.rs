//! The MCP server's tools ([`super::VisualCi`]), part of them: Reviews and comments.

use schemars::JsonSchema;
use serde::Deserialize;

use super::*;
use crate::domain::review_notes::Request;

#[tool_router(router = reviews_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Approve or reject a build's changes, some snapshots' changes (`snapshots`), only its new or only its changed ones (`only`), or a change group's (`group`). Approved snapshots become the baseline, and the pull request's VisualCI check updates. Approve only changes the person you work for asked for. A build that's still comparing (straight after a run) is waited for, up to 20 seconds. Agents sharing one token: pass `agent` with your own name, so the review reads \"<agent> for <person>\". Reject a flaky change with `reason: \"flaky\"` (`rejected` says how to clear it).",
        annotations(title = "Review build", read_only_hint = false, destructive_hint = true, open_world_hint = false)
    )]
    async fn review(
        &self,
        Parameters(args): Parameters<ReviewArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "review builds"));
        need!(Self::may_review(&rc, &project, &args.action));
        let Some(build) = Self::find_build(&project, &args.build).await? else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        // Straight after a run the build may still be comparing: wait for it rather than refusing.
        let build = refuse!(domain::builds::wait_until_reviewable(build, MAX_WAIT));
        let all = snaps::of_build(build.id).await.map_err(internal)?;
        if [args.snapshots.is_some(), args.only.is_some(), args.group.is_some()].iter().filter(|g| **g).count() > 1 {
            return Ok(tool_error("pass one of `snapshots`, `only` and `group`"));
        }
        let ids = match (&args.snapshots, args.only.as_deref(), args.group.as_deref()) {
            (_, _, Some(group)) => Some(refuse!(domain::change_groups::members(build.id, group))),
            (Some(names), _, _) => {
                // A name that isn't in the build is a mistake to say, never an empty review.
                if let Some(missing) = names.iter().find(|n| !all.iter().any(|s| &s.name == *n)) {
                    return Ok(tool_error(format!("no snapshot {missing:?} in build {}", build.number)));
                }
                Some(all.iter().filter(|s| names.contains(&s.name)).map(|s| s.id).collect())
            }
            (None, Some(only), None) => Some(refuse!(snaps::picked_by(build.id, only))),
            (None, None, None) => None,
        };
        if args.comment.is_some() && args.action != "reject" {
            return Ok(tool_error("a comment goes with `reject`; to comment otherwise, use post_comment"));
        }
        let named = ids.is_some();
        // A review with a project token is recorded without a user.
        let via = Self::via(&rc).named(args.agent.as_deref());
        let rejected_ids = ids.clone();
        let reviewed = domain::review_notes::review_resolving(
            build.id,
            user_id(&rc),
            &via,
            args.agent.as_deref(),
            Request {
                action: &args.action,
                snapshot_ids: ids.clone(),
                note: args.note.as_deref(),
                resolve: args.resolve,
                reason: args.reason.as_deref(),
            },
        )
        .await;
        let build = match reviewed.map_err(internal)? {
            Ok(b) => b,
            Err(message) => return Ok(tool_error(message)),
        };
        if let Some(body) = &args.comment {
            let author = Self::author_as(&rc, args.agent.as_deref());
            // A whole build's rejection is one thread, resolved once, not one per change.
            if !named {
                refuse!(comments::start_on_build(&build, &author, body));
                return Self::reviewed(&project, &build).await;
            }
            let place = comments::Place { page: None, side: "head".into(), anchor: comments::Anchor::Image };
            for s in all {
                let named = rejected_ids.as_ref().is_none_or(|ids| ids.contains(&s.id));
                if named && snaps::is_change(&s) && !s.sourced {
                    refuse!(comments::start(&build, &s, &place, &author, body));
                }
            }
        }
        let mut answer = Self::reviewed(&project, &build).await?;
        // "Approve all" leaves a snapshot whose test crashed failed (sc-9177): it says how many
        if args.action == "approve" && ids.is_none() {
            let skipped = domain::reviews::failed_skipped(&build).await.map_err(internal)?;
            if let (true, Some(out)) = (skipped > 0, answer.structured_content.as_mut()) {
                out["skipped_failed"] = json!(skipped);
                out["skipped_why"] = json!(format!(
                    "{skipped} failed to generate and can't be approved: fix the tests, then push. The check stays red until then."
                ));
            }
        }
        Ok(answer)
    }

    #[tool(
        description = "Comment threads on a build's branch: each with the build it was drawn on (`started_in_build`; its pin is on that build's image, and an open one still blocks approving the snapshot in newer builds), its snapshot, page, side (base or head), anchor (point, box or the whole image, in that image's pixels), whether it's resolved, and its comments with their authors (a person, or an agent and its name). Open threads only unless `include_resolved`. An open thread blocks approving its snapshot.",
        annotations(title = "List comments", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn list_comments(
        &self,
        Parameters(args): Parameters<ListCommentsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let Some(build) = Self::find_build(&project, &args.build).await? else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let snapshot = match &args.snapshot {
            Some(key) => Some(need!(Self::find_snapshot(&build, key, &args.platform))),
            None => None,
        };
        let threads = comments::list(
            project.id,
            &build.branch,
            snapshot.as_ref().map(|s| (s.name.as_str(), s.platform.as_str())),
            args.include_resolved,
        )
        .await
        .map_err(internal)?;
        Ok(structured(json!({ "branch": build.branch, "threads": threads })))
    }

    #[tool(
        description = "Comment on a snapshot: start a thread pinned to a point or a box (in that image's pixels, like get_snapshot's regions) or the whole image of a page's head (new) or base (old) side, or reply in a thread (`thread`). Markdown. Use it to ask about a change you can't judge, or to say why you rejected one; a person's open thread on a snapshot stops `review` from approving it until someone resolves the thread. Replying reopens a resolved thread.",
        annotations(title = "Post comment", read_only_hint = false, destructive_hint = false, open_world_hint = false)
    )]
    async fn post_comment(
        &self,
        Parameters(args): Parameters<PostCommentArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        // Members only, as in the web app: an open thread blocks approving its snapshot, and its text reaches the
        // members' agents, so nobody outside (a public project's visitors) or read-only may start or reopen one.
        need!(Self::need_role(&rc, &project, Role::Member, "comment"));
        let Some(build) = Self::find_build(&project, &args.build).await? else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let author = Self::author_as(&rc, args.agent.as_deref());
        if let Some(thread) = &args.thread {
            let Ok(pid) = laravel::str::Uuid::parse_str(thread) else {
                return Ok(tool_error("thread is the thread's id"));
            };
            let Some(t) = comments::thread(project.id, pid).await.map_err(internal)? else {
                return Ok(tool_error(format!("no thread {thread} in this project")));
            };
            let c = refuse!(comments::reply(t, &author, &args.body));
            return Ok(structured(json!({ "comment": c.pid, "thread": pid })));
        }
        let Some(key) = &args.snapshot else {
            return Ok(tool_error("name the snapshot to start a thread on, or the `thread` to reply in"));
        };
        let snapshot = need!(Self::find_snapshot(&build, key, &args.platform));
        let place = comments::Place {
            page: args.page,
            side: args.side.unwrap_or_else(|| "head".into()),
            anchor: args.anchor.unwrap_or(comments::Anchor::Image),
        };
        let t = refuse!(comments::start(&build, &snapshot, &place, &author, &args.body));
        Ok(structured(json!({ "thread": t.pid, "snapshot": t.snapshot_name, "branch": t.branch })))
    }

    #[tool(
        description = "Edit one of your own comments (`body`, Markdown).",
        annotations(
            title = "Update comment",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn update_comment(
        &self,
        Parameters(args): Parameters<CommentIdArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Read, "change comments"));
        let Some(body) = &args.body else { return Ok(tool_error("give the new `body`")) };
        let Ok(pid) = laravel::str::Uuid::parse_str(&args.comment) else {
            return Ok(tool_error("comment is the comment's id"));
        };
        let Some((c, _)) = comments::comment(project.id, pid).await.map_err(internal)? else {
            return Ok(tool_error(format!("no comment {} in this project", args.comment)));
        };
        let c = refuse!(comments::edit(c, &Self::author(&rc), body));
        Ok(structured(json!({ "comment": c.pid, "body": c.body })))
    }

    #[tool(
        description = "Resolve a comment thread once its question is answered (or reopen it with `resolved: false`). Resolving the open threads on a snapshot lets `review` approve it.",
        annotations(
            title = "Resolve comment",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn resolve_comment(
        &self,
        Parameters(args): Parameters<ResolveArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "resolve comment threads"));
        let Ok(pid) = laravel::str::Uuid::parse_str(&args.thread) else {
            return Ok(tool_error("thread is the thread's id"));
        };
        let Some(t) = comments::thread(project.id, pid).await.map_err(internal)? else {
            return Ok(tool_error(format!("no thread {} in this project", args.thread)));
        };
        let resolved = args.resolved.unwrap_or(true);
        let t = comments::resolve(t, resolved, user_id(&rc), args.agent.as_deref()).await.map_err(internal)?;
        Ok(structured(json!({ "thread": t.pid, "resolved": t.resolved_at.is_some() })))
    }

    #[tool(
        description = "Delete a comment (your own; an organization admin can delete anyone's). A thread left with no comments goes too.",
        annotations(
            title = "Delete comment",
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_comment(
        &self,
        Parameters(args): Parameters<CommentIdArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Read, "change comments"));
        let Ok(pid) = laravel::str::Uuid::parse_str(&args.comment) else {
            return Ok(tool_error("comment is the comment's id"));
        };
        let Some((c, _)) = comments::comment(project.id, pid).await.map_err(internal)? else {
            return Ok(tool_error(format!("no comment {} in this project", args.comment)));
        };
        let admin = Self::role_in(&rc, &project).await? == Some(Role::Admin);
        let thread_gone = refuse!(comments::delete(c, &Self::author(&rc), admin));
        Ok(structured(json!({ "deleted": pid, "thread_deleted": thread_gone })))
    }

    #[tool(
        description = "Review one changed page. `variant` (\"Also accept this version\" in the web app): builds that render this page exactly like this also pass; the approved baseline stays. `ignore` (\"Always ignore changes in these areas\"): later builds that change exactly these areas of this snapshot, and nothing else, pass without review, even if what changed there is a real bug, so use it only for content that changes on every run, such as a timestamp. Both apply to this build too.",
        annotations(title = "Review page", read_only_hint = false, destructive_hint = true, open_world_hint = false)
    )]
    async fn review_page(
        &self,
        Parameters(args): Parameters<ReviewPageArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "review builds"));
        need!(Self::may_review(&rc, &project, &args.action));
        let Some(build) = Self::find_build(&project, &args.build).await? else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let snapshot = need!(Self::find_snapshot(&build, &args.name, &args.platform));
        let build = refuse!(domain::reviews::page_action(
            snapshot,
            build,
            project.id,
            args.position,
            &args.action,
            user_id(&rc),
            args.agent.as_deref()
        ));
        Self::reviewed(&project, &build).await
    }

    #[tool(
        description = "List what the project's page reviews left in place: `variants` (also accepted versions, from `review_page` `variant`: builds that render a page exactly like one of these also pass) and `ignored` (ignored changes, from `review_page` `ignore`: later builds that change exactly these areas of that snapshot, and nothing else, pass without review). Each has an `id` for `remove_page_exception`.",
        annotations(title = "List page exceptions", read_only_hint = true, open_world_hint = false)
    )]
    async fn list_page_exceptions(
        &self,
        Parameters(args): Parameters<PageExceptionsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Read, "see the project's page exceptions"));
        let store = BlobStore::current().await.map_err(internal)?;
        Ok(structured(domain::page_exceptions::list(project.id, Some(&store)).await.map_err(internal)?))
    }

    #[tool(
        description = "Undo a page review: remove an also accepted version (`kind: variant`) or an ignored change (`kind: ignore`) by its `id` from `list_page_exceptions`. Later builds compare that page as if it had never been accepted or ignored; builds already compared keep their result. Needs the same permission as `review_page`.",
        annotations(
            title = "Remove page exception",
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn remove_page_exception(
        &self,
        Parameters(args): Parameters<RemovePageExceptionArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let Some(kind) = domain::page_exceptions::Kind::parse(&args.kind) else {
            return Ok(tool_error("kind is variant or ignore"));
        };
        need!(Self::need_role(&rc, &project, Role::Member, "review builds"));
        need!(Self::may_review(&rc, &project, kind.action()));
        if domain::page_exceptions::remove(project.id, kind, args.id).await.map_err(internal)?.is_none() {
            return Ok(tool_error(format!("no {} {} in this project", args.kind, args.id)));
        }
        Ok(structured(json!({ "removed": args.id, "kind": args.kind })))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PageExceptionsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemovePageExceptionArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// `variant` or `ignore`.
    pub kind: String,
    /// Its `id` from `list_page_exceptions`.
    pub id: i64,
}

impl VisualCi {
    /// A review's answer: the build as it is now, with how many older pending builds the review covered.
    async fn reviewed(project: &Project, build: &Build) -> Result<CallToolResult, ErrorData> {
        let superseded = Self::changed(build).await?;
        let mut out = Self::build_json(project, build, true).await?;
        if !superseded.is_empty() {
            out["superseded_builds"] = json!(superseded.len());
        }
        Ok(structured(out))
    }
}

impl VisualCi {
    /// [`Self::author`], with the name the agent gave itself (`agent`) in place of its client's: several agents sharing
    /// one token tell their comments apart this way.
    fn author_as(rc: &RequestContext<RoleServer>, agent: Option<&str>) -> comments::Author {
        let mut author = Self::author(rc);
        if let Some(name) = domain::reviews::agent_name(agent) {
            author.agent = Some(name);
        }
        author
    }
}
