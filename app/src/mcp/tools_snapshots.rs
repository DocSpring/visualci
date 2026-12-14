//! The MCP server's tools ([`super::VisualCi`]), part of them: Snapshots: one snapshot, its history, and a pull request's changeset.

use super::*;

#[tool_router(router = snapshots_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Look at one snapshot's comparison. Documents and images: for every page its operation (unchanged, changed, inserted, removed) and state, the diff's changed pixels and regions, the areas ignore rules masked (`masked`, left out of the diff; a page that differs only there is `masked`), and the text diff; lines that moved to another page; and the base, head and diff images of changed pages (the first three, or the pages you name). Each page's `embed_url` has week-long links to its images, for a pull request comment or a report. Text, JSON and HTML snapshots: the format, the changes by JSON path (`items[3].price: 10 → 12`) and a unified diff of the normalized text (sorted JSON keys, one HTML node per line, ignore rules applied); `images: head`, `base` or `all` adds that whole version. An unchanged snapshot's images come too (its first pages), so any build's version can be looked at. A long document's answer fits your context: its unchanged pages are counted in `unchanged_pages`, and pages past the rest are named in `pages_left_out`, for `pages` to get. Also the snapshot's open comment threads, each with the build it was drawn on. `against: \"previous\"` compares with the branch's previous build instead of the baseline, to check a fix against a comment left there.",
        annotations(title = "Get snapshot", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_snapshot(
        &self,
        Parameters(args): Parameters<SnapshotArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        if args.region.is_some() && args.crop.is_some() {
            return Ok(tool_error("pass `crop` or `region`, not both"));
        }
        if args.region.is_some_and(|r| r.width == 0 || r.height == 0) {
            return Ok(tool_error("a region needs a width and a height"));
        }
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let build = need!(guesses::build_in(&project, &args.build));
        let key = args.id.as_deref().unwrap_or(&args.name);
        if key.is_empty() {
            return Ok(tool_error("pass the snapshot's name (or its id from get_build)"));
        }
        let snapshot = need!(Self::find_snapshot(&build, key, &args.platform));
        let store = BlobStore::current().await.map_err(internal)?;
        // A view of a compared build: a file that no longer validates is in the build's warnings.
        let settings = BuildSettings::shown(&project, &build);
        let earlier = match args.against.as_deref().map(str::trim) {
            None | Some("" | "baseline") => None,
            Some(other) => {
                let number = match other {
                    "previous" => None,
                    n => match n.trim_start_matches('#').parse::<i32>() {
                        Ok(n) => Some(n),
                        Err(_) => return Ok(tool_error("against is baseline, previous, or an earlier build's number")),
                    },
                };
                match detail::earlier(&snapshot, &build, number).await.map_err(internal)? {
                    Some(found) => Some(found),
                    None => {
                        return Ok(tool_error(format!(
                            "{} has no {} on branch {} to compare with",
                            snapshot.name,
                            number.map_or("earlier build".to_string(), |n| format!("build #{n} before this one")),
                            build.branch
                        )));
                    }
                }
            }
        };
        let review_detail = match &earlier {
            Some((_, e)) => {
                detail::review_detail_against(&snapshot, &store, e, &settings, detail::DEFAULT_CONTEXT).await
            }
            None => detail::review_detail(&snapshot, &store, detail::DEFAULT_CONTEXT).await,
        }
        .map_err(internal)?;
        let compared_with = match &earlier {
            Some((b, _)) => json!({ "build": b.number, "note": "a view: review still compares with the baseline" }),
            None => json!("baseline"),
        };
        // Open threads on this snapshot of the branch, with the build each was drawn on.
        let open_threads = comments::list(project.id, &build.branch, Some((&snapshot.name, &snapshot.platform)), false)
            .await
            .map_err(internal)?;
        let org = Self::organization_of(&project).await?.slug;
        let url = format!("{}/{org}/{}/builds/{}/snapshots/{}", app_url(), project.slug, build.number, snapshot.pid);
        let hints = domain::flaky::hints_of(&build, Some(&snapshot)).await.map_err(internal)?;
        // Text, JSON and HTML: the unified diff and the JSON changes by path, with no images.
        if let Some(text) = &review_detail.text {
            let mut header = json!({
                "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind, "format": text.format,
                "state": snapshot.state, "review": snapshot.review, "error": snapshot.error, "build": build.number,
                "meta": snapshot.meta, "url": url, "note": text.note, "compared_with": compared_with,
                "open_comment_threads": open_threads,
                "base_lines": text.base_lines, "head_lines": text.head_lines,
                "json_changes": (text.format == "json").then(|| text.json_changes.iter().map(visualci_core::snapshot_text::PathChange::line).collect::<Vec<_>>()),
                "json_changes_truncated": text.json_changes_truncated,
                // The ignore rules applied to both sides, each with where it came from (file, test or project).
                "ignore_rules": settings.applied_rules(&snapshot),
            });
            domain::flaky::show(&hints, &snapshot, &mut header);
            let mut content = vec![Content::text(serde_json::to_string_pretty(&sorted(header)).map_err(internal)?)];
            let added = snapshot.state == "added";
            if !text.unified.is_empty() && !added {
                content.push(Content::text(text.unified.clone()));
            } else if added {
                let head = review_detail
                    .pages
                    .first()
                    .map(|p| p.text_diff.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"));
                content.push(Content::text(format!(
                    "New snapshot, no baseline. Its content:\n{}",
                    head.unwrap_or_default()
                )));
            }
            // Either version as it was, on request: `images: head`, `base` or `all` (any snapshot, unchanged too).
            let asked = args.images.as_deref();
            let side = |name: &str| asked == Some(name) || asked == Some("all");
            if side("head")
                && !added
                && let Some(head) = &text.head
            {
                content.push(Content::text(format!("This build's version:\n{head}")));
            }
            if side("base")
                && let Some(base) = &text.base
            {
                content.push(Content::text(format!("The baseline's version:\n{base}")));
            }
            return Ok(CallToolResult::success(content));
        }
        let (pages, moved) = (review_detail.pages, review_detail.moved);
        let (base_pages, head_pages) = page_counts(&pages);

        // Changed pages first; with none (an unchanged snapshot), the first pages, so any snapshot can be looked at.
        let wanted: Vec<i32> = match &args.pages {
            // Every image goes into one answer in memory: a few pages at a time.
            Some(p) => dedup_pages(p).into_iter().take(MAX_IMAGE_PAGES).collect(),
            None => {
                let changed: Vec<i32> = pages
                    .iter()
                    .filter(|p| p.state == "changed")
                    .take(DEFAULT_IMAGE_PAGES)
                    .map(|p| p.position)
                    .collect();
                if changed.is_empty() {
                    pages.iter().take(DEFAULT_IMAGE_PAGES).map(|p| p.position).collect()
                } else {
                    changed
                }
            }
        };
        let which = args.images.as_deref().unwrap_or("all");
        let embed = |sha: &Option<String>| sha.as_ref().and_then(|s| store.embed_url(s).ok());
        let summary: Vec<serde_json::Value> = pages
            .iter()
            .map(|p| {
                let mut page = json!({
                    "position": p.position,
                    "page": if snapshot.kind == "image" { None } else { p.head_index.or(p.base_index).map(|i| i + 1) },
                    "op": p.op, "state": p.state,
                    "changed_pixels": p.diff.as_ref().map(|d| d.changed_pixels),
                    "changed_fraction": p.diff.as_ref().map(|d| d.changed_fraction),
                    // A resized page or screenshot: the diff covers the larger canvas, both aligned top-left, and the
                    // extra rows or columns count as changed.
                    "size_changed": p.diff.as_ref().map(|d| d.size_changed),
                    "base_size": p.base_size,
                    "head_size": p.head_size,
                    "regions": p.diff.as_ref().map(|d| &d.regions),
                    // Areas an ignore rule's `region` or `rects` left out of the diff, and the differing pixels in them.
                    "masked": p.diff.as_ref().map(|d| &d.masked),
                    "masked_pixels": p.diff.as_ref().map(|d| d.masked_pixels),
                    // Blocks of the new image that match the baseline `dy` px higher (`dy` > 0: moved down) or lower:
                    // compared where they came from, so they aren't in `regions` or the counts; any pixel in one that
                    // still differs is.
                    "moved": p.diff.as_ref().map(|d| &d.moved),
                    // Solid areas that changed faintly, under the threshold at every pixel, counted as changed
                    "faint": p.diff.as_ref().map(|d| &d.faint),
                    "text_diff": p.text_diff.iter().map(|l| format!("{}{}", l.tag, l.text)).collect::<Vec<_>>(),
                    "images_included": wanted.contains(&p.position) && which != "none" && !p.expired,
                    "expired": p.expired,
                    // Week-long links to the page's images, for putting them in a pull request comment or a report.
                    "embed_url": (!p.expired).then(|| {
                        json!({ "base": embed(&p.base_image), "head": embed(&p.head_image), "diff": embed(&p.overlay_image) })
                    }),
                });
                // A page within tolerance: the `max_changed` it was within ("5 changed pixels of 10px"), and whether
                // that's the few pixels a screenshot gets when nothing sets a tolerance.
                if let Some(limit) = &p.max_changed {
                    page["max_changed"] = json!(limit);
                    if p.max_changed_default {
                        page["max_changed_default"] = json!(true);
                    }
                }
                // An ignored page: the ignored change it matched, whose `id` `remove_page_exception` takes.
                if let Some(by) = &p.ignored_by {
                    page["ignored_by"] = by.clone();
                }
                page
            })
            .collect();
        let mut header = json!({
            "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind, "state": snapshot.state,
            "review": snapshot.review, "error": snapshot.error, "build": build.number, "meta": snapshot.meta,
            "url": url,
            "compared_with": compared_with,
            "open_comment_threads": open_threads,
            // Each side's page count: `pages` lists aligned positions, more than either side has when a reflow added
            // and removed pages (sc-9184).
            "base_pages": base_pages,
            "head_pages": head_pages,
            "pages": summary,
            "moved_lines": moved.iter().map(|m| json!({ "text": m.text, "from_page": m.from_page + 1, "to_page": m.to_page + 1 })).collect::<Vec<_>>(),
            // The threshold and anti-aliasing setting its pages were compared with, each with where it came from
            // (snapshot, visualci.yml, project or default)
            "diff_options": settings.effective(&snapshot).to_json(),
        });
        domain::flaky::show(&hints, &snapshot, &mut header);
        // Drawn, but not quite as the PDF is written (sc-10019), or encrypted, with what changed (sc-10569).
        let (render, base) = (snapshot.render_id, snapshot.base_snapshot_id);
        domain::structure::show(render, base, &snapshot.state, &mut header).await.map_err(internal)?;

        // Pages with images left out: the changed ones past the first few by default, or past MAX_IMAGE_PAGES of a
        // `pages` list. Named, so a reviewer of a 40-page change fetches the rest instead of missing them.
        if which != "none" {
            let changed: Vec<i32> = pages.iter().filter(|p| p.state == "changed").map(|p| p.position).collect();
            let left_out = images_left_out(args.pages.as_deref(), &changed, &wanted);
            if !left_out.is_empty() {
                let next: Vec<i32> = left_out.iter().take(MAX_IMAGE_PAGES).copied().collect();
                header["images_left_out"] = json!(left_out);
                header["images_note"] = json!(format!(
                    "Images for {} page(s) here; {} more left out (images_left_out, by position). Call get_snapshot \
                     again with pages: {next:?} for the next ones, at most {MAX_IMAGE_PAGES} at a time.",
                    wanted.len(),
                    left_out.len()
                ));
            }
        }
        super::fit::snapshot_pages(&mut header, &wanted, MAX_IMAGE_PAGES);
        let mut content = vec![Content::text(serde_json::to_string_pretty(&sorted(header)).map_err(internal)?)];
        if which != "none" {
            let b64 = base64::engine::general_purpose::STANDARD;
            for p in pages.iter().filter(|p| wanted.contains(&p.position) && !p.expired) {
                // A screenshot or image is one picture: "page" is a PDF's word.
                let label = if snapshot.kind == "image" {
                    "image".to_string()
                } else {
                    p.head_index.or(p.base_index).map_or(String::new(), |i| format!("page {}", i + 1))
                };
                let sides: Vec<(&str, &Option<String>)> = match which {
                    "diff" => vec![("diff", &p.overlay_image)],
                    "head" => vec![("head", &p.head_image)],
                    "base" => vec![("base", &p.base_image)],
                    _ => vec![("base", &p.base_image), ("head", &p.head_image), ("diff", &p.overlay_image)],
                };
                let crop = match args.region {
                    Some(r) => Some(images::Crop::Exact(visualci_core::diff::Region {
                        x: r.x,
                        y: r.y,
                        width: r.width,
                        height: r.height,
                    })),
                    None => (args.crop.as_deref() == Some("changed"))
                        .then(|| p.diff.as_ref().map(|d| d.regions.clone()).filter(|r| !r.is_empty()))
                        .flatten()
                        .map(images::Crop::Changed),
                };
                for (kind, sha) in sides {
                    let Some(sha) = sha else { continue };
                    let bytes = store.get(sha).await.map_err(internal)?;
                    let prepared = images::prepare_off_thread(
                        bytes,
                        crop.clone(),
                        args.max_width.unwrap_or(images::DEFAULT_MAX_WIDTH).clamp(100, 4000),
                    )
                    .await
                    .map_err(internal)?;
                    if prepared.outside {
                        content.push(Content::text(format!("{label} ({}), {kind}: the region is outside it", p.op)));
                        continue;
                    }
                    if let Some((w, h)) = prepared.too_large {
                        content.push(Content::text(format!(
                            "{label} ({}), {kind}: {w}x{h} is too large to show here; download_build has it",
                            p.op
                        )));
                        continue;
                    }
                    let cropped = match (&crop, args.region) {
                        (_, Some(r)) => format!(", the region {}x{} at {},{}", r.width, r.height, r.x, r.y),
                        (Some(_), None) => ", cropped to the changes".to_string(),
                        (None, None) => String::new(),
                    };
                    // Say when it was scaled down, from what: fine detail may be lost, and a crop shows it whole.
                    let scaled = prepared.scaled_from.map_or_else(String::new, |(w, h)| {
                        let crop = if crop.is_some() { "" } else { "; region or crop: changed shows it at full size" };
                        format!(", scaled down from {w}x{h}{crop}")
                    });
                    content.push(Content::text(format!("{label} ({}), {kind}{cropped}{scaled}:", p.op)));
                    content.push(Content::image(b64.encode(prepared.bytes), prepared.media_type));
                }
            }
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Everything a pull request (or branch) changes, across all of its builds, against the baseline it forked from: each suite's added, changed and removed snapshots, with where review stands for each (approved, here or in an earlier build of the PR; pending; rejected; failed). A per-build diff can hide a change approved in an earlier build; this doesn't. Use it as the final self-check before asking for a merge: nothing should be pending or unexpected.",
        annotations(title = "Get PR changeset", read_only_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn get_pr_changeset(
        &self,
        Parameters(args): Parameters<ChangesetArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        use domain::changeset::{Target, changeset, json as changeset_json};
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let target = match (args.pr, args.branch) {
            (Some(n), _) => Target::Pr(n),
            (None, Some(b)) => Target::Branch(b),
            (None, None) => return Ok(tool_error("name the pull request (`pr`) or a `branch`")),
        };
        let suites = changeset(&project, &target).await.map_err(internal)?;
        if suites.is_empty() {
            return Ok(tool_error("no CI builds for that pull request or branch in this project"));
        }
        let mut out = changeset_json(&suites);
        // The pull request's title and description, as outside data (sc-12358)
        if let Target::Pr(n) = target
            && let Some(pr) = crate::forge::pr_text::of_pr(&project, n).await.map_err(internal)?
        {
            out["pull_request"] = pr;
        }
        Ok(structured(out))
    }

    #[tool(
        description = "One snapshot across recent builds, newest first: in each build its state (unchanged, changed, added, removed, failed) and review. Use it to find when a page started changing.",
        annotations(
            title = "Snapshot history",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn snapshot_history(
        &self,
        Parameters(args): Parameters<HistoryArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let limit = usize::try_from(args.limit.unwrap_or(20).clamp(1, 200)).unwrap_or(20);
        let recent: Vec<Build> =
            domain::builds::recent(project.id, args.branch.as_deref(), false, limit as u64).await.map_err(internal)?;
        let ids: Vec<i64> = recent.iter().map(|b| b.id).collect();
        let name = args.name.as_str();
        let mut found: Vec<Snapshot> = if ids.is_empty() {
            Vec::new()
        } else {
            laravel::db::query!("SELECT * FROM effective_snapshots WHERE build_id IN ({...ids}) AND name = {name}")
                .select_as()
                .await
                .map_err(internal)?
        };
        // With no platform given, the snapshot's only one: a snapshot taken on chromium-linux alone read as never there.
        let platform = match args.platform.as_str() {
            "" => {
                let platforms: std::collections::BTreeSet<&str> = found.iter().map(|s| s.platform.as_str()).collect();
                match platforms.into_iter().collect::<Vec<_>>()[..] {
                    [only] => only.to_string(),
                    ref many if !many.is_empty() && !many.contains(&"") => {
                        let many = many.join(", ");
                        return Ok(tool_error(format!(
                            "{name} is taken on several platforms ({many}): pass one as platform"
                        )));
                    }
                    _ => String::new(),
                }
            }
            given => given.to_string(),
        };
        found.retain(|s| s.platform == platform);
        let history: Vec<serde_json::Value> = recent
            .iter()
            .map(|b| {
                let s = found.iter().find(|s| s.build_id == b.id);
                json!({
                    "build": b.number, "branch": b.branch, "commit": b.commit_sha, "created_at": b.created_at.to_string(),
                    "state": s.map(|s| s.state.clone()), "review": s.and_then(|s| s.review.clone()),
                })
            })
            .collect();
        Ok(structured(json!({ "name": args.name, "platform": platform, "history": history })))
    }
}
