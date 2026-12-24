//! The MCP server's tools ([`super::VisualCi`]), part of them: Builds: listing, reading, downloading and contact sheets.

use super::*;

/// How many of a change group's names `get_build` lists: enough to tell what it is, never the whole suite.
const CHANGE_GROUP_NAMES: usize = 5;

#[tool_router(router = builds_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Download a build's images as one tar.zst, for a close look at a big build or for checks of your own: a URL (it lasts an hour) and a summary, never the images themselves. Filter by `state` (changed by default, added, removed, unchanged, all), `sides` (base, head, diff, regions: the head cropped to the changes) and a `glob` on snapshot names. The archive has `<name>[@platform][/page-N]/{base,head,diff,regions}.png` and `manifest.json` (each snapshot's state, pages, changed fraction, regions and files). It's built in the background: while `state` is `pending` or `building` the answer shows `progress` (files written of the total); call again with the same arguments. Free.",
        annotations(
            title = "Download a build's images",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn download_build(
        &self,
        Parameters(args): Parameters<DownloadArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let build = need!(guesses::build_in(&project, &args.build));
        let filter = domain::downloads::Filter { state: args.state, sides: args.sides, glob: args.glob };
        let (mut download, new) = match domain::downloads::request(&build, &filter).await.map_err(internal)? {
            Ok(d) => d,
            Err(domain::downloads::Refused::Invalid(m) | domain::downloads::Refused::Busy(m)) => {
                return Ok(tool_error(m));
            }
        };
        if new {
            crate::jobs::build_download::BuildDownload { download_id: download.id }
                .dispatch()
                .await
                .map_err(internal)?;
        }
        // The job runs on a worker; wait a little for a small archive, never past the request's limit.
        let (wait, clamped) = download_wait(args.wait);
        let deadline = std::time::Instant::now() + wait;
        loop {
            download = crate::models::Download::find_or_fail(download.id).await.map_err(internal)?;
            if !domain::downloads::building(&download) || std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let store = BlobStore::current().await.map_err(internal)?;
        let mut answer = domain::downloads::to_json(&download, &store);
        if domain::downloads::building(&download) {
            answer["message"] = json!(format!(
                "The archive is still being built ({}). Call download_build again with the same arguments.",
                domain::downloads::progress_words(&download)
            ));
        }
        if download.state == "failed" {
            answer["message"] = json!(format!(
                "Building the archive failed: {}. The same arguments return this failure for {} minutes; after that \
                 they start a new archive.",
                download.error.as_deref().unwrap_or("no reason recorded"),
                domain::downloads::FAILED_MINUTES
            ));
        }
        if let Some(note) = clamped {
            answer["note"] = json!(note);
        }
        Ok(structured(answer))
    }

    #[tool(
        description = "List a project's builds, newest first, one short line each: number, branch, commit, PR, state, result (where it stands: approved, needs_review, unchanged, baseline, rejected, failed, receiving, processing…), conclusion (what the comparison found: unchanged, changes or failed, which stays changes once approved), review state, whether it waits for your review (an older pending build a newer one on its branch replaced doesn't: its result is `covered` and `covered_by` names the newer build, whose approval settles it), its changes in a few words (`2 changed, 1 added`) and as numbers (`stats`), `blocked` when it's out of credits, `error_code` when it failed as a whole (`timed_out: true` when nothing arrived for the project's receive timeout, so its CI job most likely stopped before finalizing), and URL. get_build has the details (its snapshots, environment, reviews, groups, CI mode and warnings). waiting_for_review: only builds whose changes wait for a review. state: only builds that are receiving, processing, completed, failed (as a whole, not counting timed out) or timed_out.",
        annotations(title = "List builds", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn list_builds(
        &self,
        Parameters(args): Parameters<ListBuildsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let organization = Self::organization_of(&project).await?;
        let limit = usize::try_from(args.limit.unwrap_or(20).clamp(1, 100)).unwrap_or(20);
        let user = user_id(&rc);
        let waiting = args.waiting_for_review == Some(true);
        // Waiting builds include local ones that wait only for their own person: read a few more than asked for.
        let scan = if waiting { 1000 } else { limit as u64 };
        let mut list = Vec::new();
        let state = args.state.map(ListState::as_str);
        let builds = domain::builds::recent_in_state(project.id, args.branch.as_deref(), waiting, state, scan)
            .await
            .map_err(internal)?;
        // An older build still pending that a newer one on its branch replaced waits for nobody: that build waits in its
        // place, and approving it settles this one.
        let replaced = domain::waiting::replaced_by(&builds).await.map_err(internal)?;
        for b in builds {
            let covered = replaced.get(&b.id).copied();
            let waits = domain::builds::waits_for(&b, user) && covered.is_none();
            if waiting && !waits {
                continue;
            }
            let mut line = Self::build_line(&organization, &project, &b, waits).await?;
            if let Some(n) = covered {
                line["result"] = json!("covered");
                line["covered_by"] = json!(n);
            }
            list.push(line);
            if list.len() >= limit {
                break;
            }
        }
        Ok(structured(json!({ "builds": list })))
    }

    #[tool(
        description = "Compare a completed build's failed snapshots again: for a failure that may pass (a render that timed out or crashed, \"VisualCI's server failed …\"), without a new CI run. The failed snapshots go back to pending and the whole build is processed again (diffs are reused, and credits charge only what's new); poll get_build until it's completed. Only the branch's newest build of its suite, once a minute. A snapshot that failed for a real reason (a file never uploaded, a PDF that can't be drawn) fails again: fix the test instead.",
        annotations(
            title = "Retry failed snapshots",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn retry_failed(
        &self,
        Parameters(args): Parameters<RetryArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        need!(Self::need_role(&rc, &project, Role::Member, "retry builds"));
        need!(Self::may_review(&rc, &project, "retry"));
        let build = need!(guesses::build_in(&project, &args.build));
        let build = refuse!(domain::retries::retry_failed(&build, &project));
        Ok(structured(Self::build_json(&project, &build, true).await?))
    }

    #[tool(
        description = "A build's status and the snapshots that need attention (changed, added, removed, failed), largest change first (`order: name` sorts by name), 30 at a time (`offset` and `limit`; long lists are also grouped in `groups`; fewer come when that many wouldn't fit your context: `listed_note`). Each says how many pages changed. Unchanged snapshots are only counted unless `include_unchanged` is set. `stats.pending`: changes waiting for a review. `legend` explains each flag (`flaky`, `matches` and the rest): read it before approving. A build that failed as a whole has `error` and `error_code`.",
        annotations(title = "Get build", read_only_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn get_build(
        &self,
        Parameters(args): Parameters<BuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let build = need!(guesses::build_in(&project, &args.build));
        let store = BlobStore::current().await.map_err(internal)?;
        let org = Self::organization_of(&project).await?.slug;
        let project_url = format!("{}/{org}/{}", app_url(), project.slug);
        let build_url = format!("{project_url}/builds/{}", build.number);
        let states = args.states.as_deref().map(comma_list);
        let fields = args.fields.as_deref().map(comma_list);
        let waits = snaps::awaits_review(&build);
        let mut listed: Vec<Snapshot> = snaps::of_build(build.id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|s| match &states {
                Some(states) => states.contains(&s.state),
                None => args.include_unchanged || snaps::is_change(s) || s.state == "failed",
            })
            .filter(|s| args.review.is_none_or(|r| r.lists(waits, s)))
            .collect();
        let sizes = detail::change_sizes(build.id).await.map_err(internal)?;
        detail::sort_for_review(&mut listed, &sizes, args.order);
        let elsewhere = domain::baselines::approved_elsewhere(build.id).await.map_err(internal)?;
        let matching = domain::matching::of_build(build.id).await.map_err(internal)?;
        let not_carried = domain::not_carried::of_build(&build).await.map_err(internal)?;
        let on_main = domain::on_main::of_build(&build).await.map_err(internal)?;
        let derived = domain::derived::of_build(&build).await.map_err(internal)?;
        let inherited = domain::inherited::of_build(&build, &project).await.map_err(internal)?;
        let change_groups = domain::change_groups::of_build(build.id).await.map_err(internal)?;
        let snapshot_url = |e: &domain::baselines::ApprovedElsewhere| {
            format!("{project_url}/builds/{}/snapshots/{}", e.build, e.snapshot_id)
        };
        // Long lists: a page of them (details only for those), with every listed snapshot grouped by state and the
        // start of its name ("added: screenshots/landing/ ×110").
        let total = listed.len();
        let offset = args.offset.unwrap_or(0) as usize;
        let limit = args.limit.unwrap_or(30).clamp(1, 200) as usize;
        let paged = total > limit || offset > 0;
        let mut groups: std::collections::BTreeMap<(String, String), usize> = std::collections::BTreeMap::new();
        for s in &listed {
            let prefix = s.name.rfind('/').map_or_else(String::new, |i| s.name[..=i].to_string());
            *groups.entry((s.state.clone(), prefix)).or_default() += 1;
        }
        let hints = domain::flaky::hints(&build).await.map_err(internal)?;
        let render_ids: Vec<i64> = listed.iter().skip(offset).take(limit).filter_map(|s| s.render_id).collect();
        let render_warnings = domain::renders::warnings(&render_ids).await.map_err(internal)?;
        let mut items = Vec::new();
        // The threshold and anti-aliasing settings the listed images and documents (by default, the changes) were
        // compared with, and how many of each kind used each
        let settings = BuildSettings::shown(&project, &build);
        let mut options: Vec<(serde_json::Value, usize)> = Vec::new();
        for s in listed.iter().skip(offset).take(limit).filter(|s| s.kind != "text") {
            let mut o = settings.effective(s).to_json();
            o["kind"] = json!(s.kind);
            match options.iter_mut().find(|(seen, _)| *seen == o) {
                Some((_, n)) => *n += 1,
                None => options.push((o, 1)),
            }
        }
        for s in listed.into_iter().skip(offset).take(limit) {
            let attention = snaps::is_change(&s) || s.state == "failed";
            let review_detail = if attention {
                Some(detail::review_detail(&s, &store, detail::DEFAULT_CONTEXT).await.map_err(internal)?)
            } else {
                None
            };
            let pages = review_detail.as_ref().map(|d| &d.pages);
            let mut item = json!({
                "id": s.pid, "url": format!("{build_url}/snapshots/{}", s.pid),
                "name": s.name, "platform": s.platform, "kind": s.kind, "state": s.state, "review": s.review,
                "environment": s.environment, "matched_environment": s.matched_environment,
                "error": s.error,
                // How big the change is: the largest share of a page (or of the lines) that changed, and how many
                // pixels (or lines). The list puts the biggest first.
                "change": sizes.get(&s.id),
                // The same new version was already approved in another build (another branch, or earlier on this one): a hint.
                "approved_elsewhere": elsewhere.get(&s.id).map(|e| {
                    let mut v = json!(e);
                    v["url"] = json!(snapshot_url(e));
                    v
                }),
                // The head's page count (the base's for a removed snapshot), and the base's: the comparison's
                // positions outnumber both when a reflow added and removed pages (sc-9184).
                "pages": pages.map(|p| crate::domain::pages::shown_count(page_counts(p))),
                "base_pages": pages.map(|p| page_counts(p).0),
                "changed_pages": pages.map(|p| p.iter().filter(|p| p.state == "changed").count()),
                "moved_lines": review_detail.as_ref().map_or(0, |d| d.moved.len()),
            });
            if let Some(warning) = s.render_id.and_then(|id| render_warnings.get(&id)) {
                // Drawn, but not quite as the PDF is written (form fields with a fallback appearance, sc-10019).
                item["warning"] = json!(warning);
            }
            if inherited.as_ref().is_some_and(|i| i.snapshot_ids.contains(&s.id)) {
                // Not this pull request's change: the base build on the default branch has it too, unreviewed.
                item["on_main_unreviewed"] = json!(true);
            }
            if let Some(m) = matching.get(&s.id) {
                // Every changed region is exactly a change a merged pull request approved: `review` with
                // `only: "matching"` approves these. On a pull request's build they're approved as that pull request's
                // (`domain::matched`); elsewhere a hint.
                item["matches"] = json!(m);
            }
            if let Some(o) = on_main.get(&s.id) {
                // A pull request build's change its base branch's newest approved build already has: a rebase drops it
                item["already_on_main"] = json!({ "branch": o.branch, "build": o.build });
            }
            if let Some(n) = not_carried.get(&s.id) {
                // A merge queue build's change its pull request approved in another version: why it waits
                item["not_carried"] = json!(n);
            }
            if let Some(composed) = domain::composition::of_snapshot(&s) {
                // A merge queue build's change settled as the sum of its pull requests' approved changes
                item["composed"] = composed;
            }
            if let Some(d) = derived.get(&s.id) {
                // A picture of other snapshots (visualci.yml `derived`): settled with them, waiting on them, or
                // changed outside where it shows them
                item["derived"] = json!(d);
            }
            if let Some(group) = change_groups.of_snapshot.get(&s.id) {
                // The same change as other snapshots of the build: `change_groups` lists it, `review` takes it
                item["change_group"] = json!(group);
            }
            domain::flaky::show(&hints, &s, &mut item);
            if let Some(format) = snaps::text_format(&s) {
                item["format"] = json!(format.as_str());
                if let Some(text) = review_detail.as_ref().and_then(|d| d.text.as_ref()) {
                    let lines = pages.and_then(|p| p.first()).map(|p| &p.text_diff);
                    item["lines_added"] = json!(lines.map_or(0, |l| l.iter().filter(|l| l.tag == "+").count()));
                    item["lines_removed"] = json!(lines.map_or(0, |l| l.iter().filter(|l| l.tag == "-").count()));
                    if text.format == "json" {
                        item["json_changes"] = json!(text.json_changes.len());
                    }
                }
            }
            lean(&mut item, fields.as_deref());
            items.push(item);
        }
        // A field asked for that no listed snapshot has: most likely misspelt
        let unknown: Vec<&String> = (fields.iter().flatten())
            .filter(|f| !items.is_empty() && !items.iter().any(|i| i.get(f.as_str()).is_some()))
            .collect();
        let mut out = Self::build_json(&project, &build, Self::role_in(&rc, &project).await?.is_some()).await?;
        if let Some(base) = build.base_build_id {
            out["base_build"] = json!(Build::find(base).await.map_err(internal)?.map(|b| b.number));
        }
        // Its pull request's title and description, as outside data (sc-12358)
        if let Some(pr) = crate::forge::pr_text::of_build(&project, &build).await.map_err(internal)? {
            out["pull_request"] = pr;
        }
        // The visualci.yml the build was sent (null without one), and the CI mode it ran under.
        out["config"] = json!(build.config);
        // What changed, computed from the comparison ("invoice: page 1 changed (2 regions); 3 added").
        out["summary"] = json!(domain::summary::summary_line(&build).await.map_err(internal)?);
        // How many of its changes the base branch already has (each listed one says `already_on_main`)
        if let Some(line) = domain::on_main::line(&build, &on_main).await.map_err(internal)? {
            out["already_on_main"] = json!(line);
        }
        out["warnings"] = json!(domain::build_settings::warnings_of(&project, &build));
        // Snapshots that failed in VisualCI, not in the test: an outage's may pass when compared again. Named only
        // when retry_failed would run on this build now (sc-12161)
        if let Ok(retryable) = domain::retries::eligible(&build, &project).await.map_err(internal)? {
            out["retry"] = json!(format!(
                "{retryable} {} failed in VisualCI, not in the test. If the error may pass (a render that timed out or \
                 crashed), retry_failed compares them again without a new CI run. A real failure (a \
                 PDF that can't be drawn) fails again: fix the test instead.",
                if retryable == 1 { "snapshot" } else { "snapshots" }
            ));
        }
        // The CLI found its checkout shallow: the history it sent stops at the clone's edge.
        let id = build.id;
        let shallow: Option<bool> = laravel::db::query!("SELECT history_shallow FROM builds WHERE id = {id}")
            .scalar()
            .await
            .map_err(internal)?;
        if shallow == Some(true) {
            out["shallow_history"] = json!(true);
        }
        // Screenshots whose capture wobbled before it settled: sent steady, not a change (sc-12728)
        let settled_late = domain::unstable::settled_late(build.id).await.map_err(internal)?;
        if settled_late > 0 {
            out["settled_late"] = json!(settled_late);
        }
        out["ci_mode"] = json!(settings.ci_mode());
        out["diff_options"] = json!(
            options
                .into_iter()
                .map(|(mut o, n)| {
                    o["snapshots"] = json!(n);
                    o
                })
                .collect::<Vec<_>>()
        );
        let groups = json!(
            groups
                .into_iter()
                .map(|((state, prefix), count)| json!({ "state": state, "prefix": prefix, "count": count }))
                .collect::<Vec<_>>()
        );
        out["snapshots"] = json!([]);
        if let Some(i) = &inherited {
            // "3 changes are already on main and unreviewed (build #77)": they're main's, not this pull request's.
            out["inherited"] = i.json();
        }
        // Open comment threads on this build's branch: each blocks approving its snapshot until it's resolved.
        let threads = comments::list(project.id, &build.branch, None, false).await.map_err(internal)?;
        if !threads.is_empty() {
            out["open_comment_threads"] = json!(threads);
        }
        if !change_groups.groups.is_empty() {
            out["change_groups"] = json!(
                change_groups
                    .groups
                    .iter()
                    .map(|g| json!({
                        "id": g.id, "count": g.snapshot_ids.len(), "unreviewed": g.unreviewed,
                        "snapshots": g.names.iter().take(CHANGE_GROUP_NAMES).collect::<Vec<_>>(),
                    }))
                    .collect::<Vec<_>>()
            );
        }
        super::legend::add(&mut out, &items, fields.is_none());
        // A page that wouldn't fit an agent's context (fit) stops early, and says where the next one starts
        // (with room for the paging fields, which say where it stopped)
        out["groups"] = groups;
        let shown = super::fit::fitting(&items, super::fit::room(&out).saturating_sub(400)).min(items.len());
        let fits = shown == items.len();
        items.truncate(shown);
        if !paged && fits {
            out.as_object_mut().map(|o| o.remove("groups"));
        } else {
            let end = offset + shown;
            out["listed"] = json!(format!("{} to {} of {total}", (offset + 1).min(total), end.min(total)));
            out["next_offset"] = json!((end < total).then_some(end));
            if !fits {
                out["listed_note"] = json!(format!(
                    "So this answer fits your context, it lists {shown} of the {} asked for: call get_build again with \
                     offset: {end} for the next ones.",
                    limit.min(total.saturating_sub(offset))
                ));
            }
        }
        out["snapshots"] = json!(items);
        if !unknown.is_empty() {
            out["unknown_fields"] = json!(unknown);
        }
        Ok(structured(out))
    }

    #[tool(
        description = "Many snapshots of a build at a glance: one image with a grid of thumbnails (each snapshot's first page, the new version, or the old one for a removed snapshot), and the list of what's in it in the same order, left to right and top to bottom, with each one's name, state and link. For checking a build with many added or changed snapshots in a few calls; page through with offset. Text snapshots have no thumbnail: look at them with get_snapshot.",
        annotations(title = "Contact sheet", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn contact_sheet(
        &self,
        Parameters(args): Parameters<ContactSheetArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let build = need!(guesses::build_in(&project, &args.build));
        let states = comma_list(args.states.as_deref().unwrap_or("changed,added"));
        let links = args.images.as_deref() == Some("links");
        let names = args.names.as_ref().filter(|n| !n.is_empty());
        let waits = snaps::awaits_review(&build);
        let mut all: Vec<Snapshot> = snaps::of_build(build.id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|s| s.kind != "text" && !snaps::is_config_item(s))
            .filter(|s| names.map_or(states.contains(&s.state), |n| n.contains(&s.name)))
            .filter(|s| args.review.is_none_or(|r| r.lists(waits, s)))
            .collect();
        let sizes = detail::change_sizes(build.id).await.map_err(internal)?;
        detail::sort_for_review(&mut all, &sizes, args.order);
        let offset = args.offset.unwrap_or(0) as usize;
        let limit = args.limit.unwrap_or(24).clamp(1, 48) as usize;
        let page: Vec<&Snapshot> = all.iter().skip(offset).take(limit).collect();
        let store = BlobStore::current().await.map_err(internal)?;
        let org = Self::organization_of(&project).await?.slug;
        let build_url = format!("{}/{org}/{}/builds/{}", app_url(), project.slug, build.number);
        let pages = domain::pages::of_many(None, &page).await.map_err(internal)?;
        let columns = args.columns.unwrap_or(4).clamp(1, 8);
        let firsts: Vec<_> =
            page.iter().map(|s| pages.get(&s.id).and_then(|p| p.iter().min_by_key(|p| p.position))).collect();
        let shown = |p: &domain::pages::Page| p.head_image.clone().or_else(|| p.base_image.clone());
        let sources: Vec<Option<String>> = firsts.iter().map(|p| p.and_then(shown)).collect();
        let bytes = if links { image_sizes(&firsts).await.map_err(internal)? } else { Default::default() };
        let mut list = Vec::with_capacity(page.len());
        for (i, (s, first)) in page.iter().zip(&firsts).enumerate() {
            let mut entry = json!({
                "n": offset + i + 1, "name": s.name, "platform": s.platform, "state": s.state, "review": s.review,
                "change": sizes.get(&s.id),
                "url": format!("{build_url}/snapshots/{}", s.pid),
            });
            if links && let Some(p) = first {
                let link = |sha: &Option<String>| {
                    sha.as_ref()
                        .and_then(|sha| Some(json!({ "url": store.embed_url(sha).ok()?, "bytes": bytes.get(sha) })))
                };
                entry["images"] = json!({ "head": link(&p.head_image), "base": link(&p.base_image) });
            }
            list.push(entry);
        }
        let header = json!({
            "build": build.number,
            "total": all.len(),
            "showing": format!("{} to {} of {}", if page.is_empty() { 0 } else { offset + 1 }, offset + page.len(), all.len()),
            "columns": columns,
            "next_offset": (offset + page.len() < all.len()).then_some(offset + page.len()),
            "snapshots": list,
            "not_found": names.map(|n| n.iter().filter(|w| !all.iter().any(|s| &s.name == *w)).collect::<Vec<_>>()),
        });
        let mut content = vec![Content::text(serde_json::to_string_pretty(&sorted(header)).map_err(internal)?)];
        if !links && !sources.is_empty() {
            // One file at a time, made into its small thumbnail straight away: never all the files, or their decodes,
            // at once (sc-10076).
            let store = &store;
            let fetch = |sha: String| async move { store.get(&sha).await.ok() };
            let (bytes, media_type) = images::sheet_of(sources, fetch, columns, 1200).await.map_err(internal)?;
            content.push(Content::image(base64::engine::general_purpose::STANDARD.encode(bytes), media_type));
        }
        Ok(CallToolResult::success(content))
    }
}

/// A comma-separated list's items, trimmed, without empty ones.
fn comma_list(s: &str) -> Vec<String> {
    s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// A listed snapshot with only the `fields` asked for, or, by default, without those that are null, false, 0 or an empty string: the
/// list stays short enough to read in one answer (sc-8891).
fn lean(item: &mut serde_json::Value, fields: Option<&[String]>) {
    let Some(map) = item.as_object_mut() else { return };
    match fields {
        Some(fields) => map.retain(|k, _| fields.iter().any(|f| f == k)),
        None => map.retain(|_, v| !(v.is_null() || *v == json!(false) || *v == json!(0) || *v == json!(""))),
    }
}

/// The sizes in bytes of the first pages' images, by hash, in one query.
async fn image_sizes(
    firsts: &[Option<&domain::pages::Page>],
) -> laravel::Result<std::collections::HashMap<String, i64>> {
    use crate::models::Blob;
    let shas: Vec<String> =
        firsts.iter().flatten().flat_map(|p| [p.head_image.clone(), p.base_image.clone()]).flatten().collect();
    if shas.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let blobs = Blob::query().filter(Blob::sha256.is_in(shas)).get().await?;
    Ok(blobs.into_iter().map(|b| (b.sha256, b.size)).collect())
}
