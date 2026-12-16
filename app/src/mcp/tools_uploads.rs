//! The MCP server's tools ([`super::VisualCi`]), part of them: Running a comparison (create, upload, finalize) and sending support messages.

use super::*;

#[tool_router(router = uploads_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Start a build, as CI does: then `upload_snapshots` and `finalize_build`. VisualCI compares it with the approved baseline from the branch's ancestors, else the pull request's base branch (`base_branch`), else the default branch.",
        annotations(title = "Create build", read_only_hint = false, destructive_hint = false, open_world_hint = false)
    )]
    async fn create_build(
        &self,
        Parameters(args): Parameters<CreateBuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "send builds"));
        let params = domain::builds::CreateParams {
            commit: args.commit,
            branch: args.branch,
            pr_number: args.pr_number,
            base_branch: args.base_branch,
            parent_commits: args.parent_commits,
            mode: args.mode.unwrap_or_else(|| "ci".into()),
            name: args.name.unwrap_or_else(|| "default".into()),
            shard_total: args.shard_total.unwrap_or(1),
            subset: args.subset,
            nonce: args.nonce,
            config: args.config,
            environment: args.environment,
            ..Default::default()
        };
        domain::processing::expire_abandoned(Some(project.id)).await.map_err(internal)?;
        let build = match outcome(domain::builds::create(&project, &params, user_id(&rc)).await)? {
            Ok(b) => b,
            Err(refused) => return Ok(refused),
        };
        Ok(structured(Self::build_json(&project, &build, true).await?))
    }

    #[tool(
        description = "Add files to a build that's still receiving: PDFs, PNG/JPEG/WebP images, or text snapshots (plain text, JSON, HTML, serialized component trees; `format` or the file name's extension decides), base64. Files VisualCI has seen before aren't stored again. Up to 64 MB per call; call it as often as needed.",
        annotations(
            title = "Upload snapshots",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn upload_snapshots(
        &self,
        Parameters(args): Parameters<UploadArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "send builds"));
        let build = need!(guesses::build_in(&project, &args.build));
        if args.files.is_empty() || args.files.len() > 1000 {
            return Ok(tool_error("send 1 to 1000 files per call"));
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        let mut decoded = Vec::with_capacity(args.files.len());
        let mut total = 0usize;
        for f in &args.files {
            let bytes = match b64.decode(f.content_base64.trim()) {
                Ok(b) => b,
                Err(e) => return Ok(tool_error(format!("{}: content_base64 isn't base64: {e}", f.name))),
            };
            total += bytes.len();
            if total > MAX_UPLOAD_BYTES {
                return Ok(tool_error("more than 64 MB of files in one call: split them over several calls"));
            }
            let (kind, fingerprint, content_type) = classify(f.filename.as_deref(), &bytes);
            decoded.push((bytes, kind, fingerprint, content_type));
        }
        let params: Vec<snaps::SnapshotParams> = args
            .files
            .iter()
            .zip(&decoded)
            .map(|(f, (bytes, kind, fingerprint, content_type))| snaps::SnapshotParams {
                name: crate::domain::snapshot_names::normalize(&f.name).into_owned(),
                platform: f.platform.clone(),
                kind: (*kind).to_string(),
                fingerprint: fingerprint.clone(),
                sha256: visualci_core::sha256_hex(bytes),
                size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                content_type: (*content_type).to_string(),
                threshold: f.threshold,
                ignore_anti_aliasing: None,
                engine: f.engine.clone(),
                format: f.format.clone(),
                meta: f.meta.clone().unwrap_or(serde_json::Value::Null),
                ignore: f.ignore.clone(),
                error: None,
                unstable: false,
            })
            .collect();
        if build.state != "receiving" {
            return Ok(tool_error(format!("build {} is {}, not receiving snapshots", build.number, build.state)));
        }
        // Every file is checked before any is written.
        for p in &params {
            if let Err(e) = p.validate() {
                return Ok(tool_error(e));
            }
        }
        let settings = match BuildSettings::new(&project, &build) {
            Ok(s) => s,
            Err(e) => return Ok(tool_error(e.to_string())),
        };
        let version = renderer_version();
        let store = BlobStore::current().await.map_err(internal)?;
        let mut out = Vec::new();
        let registered = refuse!(snaps::register_all(&build, &settings, &version, &params, None));
        for (r, (bytes, _, _, content_type)) in registered.into_iter().zip(decoded) {
            if r.needs_upload {
                domain::blobs::put(&store, bytes, content_type).await.map_err(internal)?;
            }
            out.push(json!({ "name": r.name, "platform": r.platform, "stored": r.needs_upload }));
        }
        Ok(structured(json!({ "build": build.number, "snapshots": out })))
    }

    #[tool(
        description = "Finish a build (or one shard of it): VisualCI renders and compares what was uploaded. Then poll `get_build` until its state is completed. A build that was sent no snapshots fails, unless allow_empty is true or empty_reason says why it has none (\"inputs unchanged\").",
        annotations(
            title = "Finalize build",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn finalize_build(
        &self,
        Parameters(args): Parameters<FinalizeArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "send builds"));
        let build = need!(guesses::build_in(&project, &args.build));
        let was_receiving = build.state == "receiving";
        let build = match args.empty_reason.as_deref() {
            Some(reason) => match outcome(domain::builds::allow_empty_because(build, reason).await)? {
                Ok(b) => b,
                Err(refused) => return Ok(refused),
            },
            None => build,
        };
        let allow_empty = args.allow_empty.unwrap_or(false) || args.empty_reason.is_some();
        let build = match outcome(domain::builds::finalize_shard(build, args.shard, allow_empty).await)? {
            Ok(b) => b,
            Err(refused) => return Ok(refused),
        };
        let build = if was_receiving {
            domain::processing::stop_if_out_of_credits_without_reloading(build).await.map_err(internal)?
        } else {
            build
        };
        if was_receiving && build.state == "processing" {
            // The unfinished build an empty rerun or a skipped build finalizes is processed first (`reruns::adopt`).
            if let Some(adopted) = Box::pin(domain::reruns::adopt(&build)).await.map_err(internal)? {
                if domain::reruns::ready(build.id, adopted).await.map_err(internal)? {
                    crate::jobs::process_build::ProcessBuild { build_id: adopted }
                        .dispatch()
                        .await
                        .map_err(internal)?;
                }
                domain::reruns::started(build.id).await.map_err(internal)?;
            }
            crate::jobs::process_build::ProcessBuild { build_id: build.id }.dispatch().await.map_err(internal)?;
        } else if was_receiving && build.state == "failed" {
            crate::events::BuildChanged { build_id: build.id }.dispatch().await.map_err(internal)?;
        }
        // The build as finalizing left it (`processing`): agents poll get_build, whether or not the job has run yet.
        let mut answer = Self::build_json(&project, &build, true).await?;
        if !crate::auth::setup::ci_build_seen(project.organization_id).await.map_err(internal)? {
            answer["next"] = not_from_ci();
        }
        Ok(structured(answer))
    }

    #[tool(
        description = "Send something to the VisualCI team. Only about VisualCI itself. Never include secrets, credentials or the user's data. feedback: something got in your way and the work still got done (title, kind, description). Nobody replies. Send it without asking, once per problem, then tell the user what you sent. If a call fails, carry on and don't retry.",
        annotations(
            title = "Send to the VisualCI team",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn support_send(
        &self,
        Parameters(args): Parameters<SupportSendArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        use domain::feedback::{self, FeedbackError};
        let SendAction::Feedback = args.action;
        let Some(principal) = principal_of(&rc) else { return Ok(tool_error("missing token")) };
        let (user_id, project_id, account) = match &principal {
            Principal::User { user, .. } => (Some(user.id), None, format!("user:{}", user.id)),
            Principal::Project { project_id, .. } => (None, Some(*project_id), format!("project:{project_id}")),
        };
        let client = rc
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|p| p.headers.get(axum::http::header::USER_AGENT))
            .and_then(|v| v.to_str().ok())
            .map(|s| s.chars().take(200).collect());
        let sender = feedback::Sender { user_id, project_id, account, channel: "mcp", client };
        let report = feedback::Report {
            title: args.title,
            kind: choice(args.kind.as_ref()),
            description: args.description,
            impact: choice(args.impact.as_ref()),
            task: args.task,
            request_ids: args.request_ids,
            tool: args.tool,
            error: args.error,
            suggestion: args.suggestion,
            category: None,
            source: choice(args.source.as_ref()),
            session: args.session,
            agent: args.agent,
            idempotency_key: args.idempotency_key,
        };
        match feedback::record(sender, report).await {
            Ok((row, duplicate)) => Ok(structured(feedback::result(&row, duplicate))),
            Err(FeedbackError::Server(e)) => Err(internal(e)),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }
}

/// The next step after a build sent by hand while the organization has none from CI (`add_to_ci`): an agent that
/// sent a first build over MCP otherwise stops there, and nothing compares the next change with it.
fn not_from_ci() -> serde_json::Value {
    let config = laravel::config();
    let site = Some(config.section::<crate::config::HostUrls>().site())
        .filter(|s| !s.is_empty())
        .map_or_else(app_url, str::to_string);
    json!({
        "step": "add_to_ci",
        "how": format!(
            "This build was sent by hand, and no build has come from CI yet, so nothing compares the next change with \
             it. Add VisualCI to the repository's CI: get_skill has the setup for each CI, such as \
             visualci-github-actions, visualci-gitlab or visualci-circleci. The quick start shows the steps: \
             {site}/docs/quick-start/#3-add-visualci-to-ci"
        ),
    })
}
