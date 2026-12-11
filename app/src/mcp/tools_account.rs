//! The MCP server's tools ([`super::VisualCi`]), part of them: Getting skills, organizations, projects and their tokens.

use super::*;

#[tool_router(router = account_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "VisualCI's agent skills: setting VisualCI up in each CI provider and test tool, reviewing builds, local runs and visualci.yml. Without `name`, lists them; with it, returns that skill's SKILL.md.",
        annotations(title = "Get a skill", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_skill(&self, Parameters(args): Parameters<SkillArgs>) -> Result<CallToolResult, ErrorData> {
        let Some(name) = args.name else {
            let list: Vec<_> = crate::skills::all()
                .into_iter()
                .map(|s| json!({ "name": s.name, "description": s.description }))
                .collect();
            return Ok(structured(json!({ "skills": list })));
        };
        match crate::skills::get(&name) {
            Some(skill) => Ok(CallToolResult::success(vec![Content::text(skill.text)])),
            None => Ok(tool_error(format!("no skill {name}; call get_skill without a name to list them"))),
        }
    }

    #[tool(
        description = "The organizations this token can reach, with each one's projects, the caller's role, and its plan and credits used this month: `usage.summary` says which projects draw on the plan's credits and which on the open source pool.",
        annotations(
            title = "List organizations",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_organizations(
        &self,
        Parameters(_): Parameters<NoArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (orgs, only, user) = match principal_of(&rc) {
            Some(Principal::User { user, .. }) => (Self::organizations_of(user.id).await?, None, Some(user.id)),
            // A project token sees its own project, not the rest of the organization.
            Some(Principal::Project { project_id, .. }) => {
                let p = Project::find_or_fail(project_id).await.map_err(internal)?;
                (vec![Self::organization_of(&p).await?], Some(p.id), None)
            }
            None => return Ok(tool_error("missing token")),
        };
        let mut list = Vec::new();
        for org in orgs {
            let projects: Vec<String> = Self::projects_of(org.id)
                .await?
                .into_iter()
                .filter(|p| only.is_none_or(|id| id == p.id))
                .map(|p| p.slug)
                .collect();
            let role = match user {
                Some(id) => Self::role_of(org.id, id).await?.map(|r| r.as_str().to_string()),
                None => Some("project".to_string()),
            };
            let usage = domain::credits::usage(&org).await.map_err(internal)?;
            list.push(
                json!({ "slug": org.slug, "name": org.name, "role": role, "usage": usage, "projects": projects }),
            );
        }
        Ok(structured(json!({ "organizations": list })))
    }

    #[tool(
        description = "An organization: its members (role admin, member or read, and where each one's access came from: `github` when it follows their permission on the linked repositories, `invite`, `staff` or `created`), its projects (with each one's latest build), its plan, the credits used this month (`usage.summary` says which projects draw on which quota) with what each thing costs and its last 50 builds' usage. Choosing a plan and paying are left to a person in the web app.",
        annotations(
            title = "Get organization",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_organization(
        &self,
        Parameters(args): Parameters<OrgArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(Self::org(&rc, &args.org));
        let Some(principal) = principal_of(&rc) else { return Ok(tool_error("missing token")) };
        Ok(structured(Self::organization_json(&org, &role, &principal).await?))
    }

    #[tool(
        description = "Change an organization's name, slug, billing email or the settings new projects start with (admins, with a personal access token or an MCP client signed in as one; project tokens can't). Fields left out stay as they are. A new slug renames the organization: the old slug keeps working, and links to its pages and galleries redirect. The `project_*` settings apply to projects created from now on; existing ones keep their own (`update_project`). Returns the organization as get_organization does.",
        annotations(
            title = "Update organization",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn update_organization(
        &self,
        Parameters(args): Parameters<UpdateOrgArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(principal @ Principal::User { .. }) = principal_of(&rc) else {
            return Ok(tool_error("changing an organization needs a personal access token, not a project token"));
        };
        let by = principal.user().map(|u| u.name.clone()).unwrap_or_default();
        let (org, role) = need!(Self::org(&rc, &args.org));
        if let Err(e) = crate::auth::orgs::need_admin(Role::parse(&role).unwrap_or(Role::Read)) {
            return Ok(tool_error(refusal(e)?));
        }
        let org = match crate::auth::orgs::change(org.id, args.change(&by)).await {
            Ok(org) => org,
            Err(e) => return Ok(tool_error(refusal(e)?)),
        };
        Ok(structured(Self::organization_json(&org, &role, &principal).await?))
    }

    #[tool(
        description = "Invite someone to an organization by email address or GitHub login (admins, with a personal access token). They're emailed, and join with `role` (admin, member or read) once they accept it in the web app, whether or not they already have an account. People with access to a linked repository on GitHub don't need an invitation: their access follows their permission there.",
        annotations(
            title = "Invite member",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn invite_member(
        &self,
        Parameters(args): Parameters<InviteArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(Self::org(&rc, &args.org));
        let Some(Principal::User { user, .. }) = principal_of(&rc) else {
            return Ok(tool_error("invitations need a personal access token"));
        };
        if role != "admin" {
            return Ok(tool_error(format!("only an organization's admins can invite people; you're {role}")));
        }
        let role = crate::auth::Role::from(args.role).as_str();
        let invitation = match crate::auth::invitations::invite_to(org.id, &user, &args.invitee, role).await {
            Ok(v) => v,
            Err(e) => return Ok(tool_error(refusal(e)?)),
        };
        Ok(structured(json!({
            "invitation": invitation,
            "members": crate::auth::invitations::members_json(org.id, true).await.map_err(internal)?,
        })))
    }

    #[tool(
        description = "Create an organization with you as its admin (personal access tokens only), on the Free plan.",
        annotations(
            title = "Create organization",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_organization(
        &self,
        Parameters(args): Parameters<CreateOrgArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(Principal::User { user, .. }) = principal_of(&rc) else {
            return Ok(tool_error("creating an organization needs a personal access token"));
        };
        let slug = match crate::auth::orgs::create_org(&user, &args.slug, &args.name).await {
            Ok(slug) => slug,
            // Today's words for a slug that's taken.
            Err(e) if e.status().as_u16() == 409 => return Ok(tool_error(format!("the slug {} is taken", args.slug))),
            Err(e) => return Ok(tool_error(refusal(e)?)),
        };
        let org = Organization::by_slug(&slug)
            .await
            .map_err(internal)?
            .ok_or_else(|| internal("the new organization wasn't saved"))?;
        let plan = crate::billing::plan_by_id(&org.plan);
        Ok(structured(json!({ "slug": org.slug, "name": org.name, "plan": plan.name })))
    }

    #[tool(
        description = "Create a project in an organization (owners and admins). Then `create_project_token` for CI, and `update_project` to link its GitHub repository.",
        annotations(
            title = "Create project",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_project(
        &self,
        Parameters(args): Parameters<CreateProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(Self::org(&rc, &args.org));
        if role != "admin" {
            return Ok(tool_error("only an organization's admins can create projects (with a personal access token)"));
        }
        match domain::projects::create(org.id, &args.slug, &args.name).await.map_err(internal)? {
            Ok(p) => Ok(structured(json!({
                "project": format!("{}/{}", org.slug, p.slug), "settings": domain::projects::Settings::from(&p),
            }))),
            Err(domain::projects::Refused::InvalidSlug(m)) => Ok(tool_error(m)),
            // Today's MCP answered a taken slug with Loco's EntityAlreadyExists, as its text.
            Err(domain::projects::Refused::Taken) => Ok(tool_error("Entity already exists")),
        }
    }

    #[tool(
        description = "A project's settings (renderer, dpi, threshold, CI mode, default branch, linked repository, webhook, review reminders and their Slack webhook, shown by its last four characters), its tokens (names and prefixes; a token itself is shown only when it's created), and for a public project the Markdown for its README badges.",
        annotations(title = "Get project", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_project(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        let org = Self::organization_of(&project).await?.slug;
        // A public project's tokens are its members' business.
        let member = Self::role_in(&rc, &project).await?.is_some();
        let tokens: Vec<serde_json::Value> = if member {
            crate::models::ProjectToken::query()
                .filter(crate::models::ProjectToken::project_id.eq(project.id))
                .order_by(crate::models::ProjectToken::id.asc())
                .get()
                .await
                .map_err(internal)?
                .into_iter()
                .map(|t| {
                    json!({
                        "id": t.id, "name": t.name, "prefix": t.token_prefix,
                        "last_used_at": t.last_used_at.map(|d| d.to_string()), "created_at": t.created_at.to_string(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut answer = json!({
            "project": format!("{org}/{}", project.slug),
            "url": format!("{}/{org}/{}", app_url(), project.slug),
            "settings": domain::projects::Settings::shown_to(&project, member).await.map_err(internal)?,
            // The repository its CI builds come from, when the project isn't linked yet: link it with
            // `update_project` (`repository_url`).
            "repository_seen_in_ci": domain::projects::repository_seen_in_ci(&project).await.map_err(internal)?,
            // What's public: the gallery's manifest and each published screenshot's URL (visualci.yml's `gallery`).
            "gallery": domain::gallery::public_list(&app_url(), &org, &project).await.map_err(internal)?,
            "tokens": tokens,
            // A public project's README badges, as Markdown to paste: `null` while it's private.
            "badges": project.public.then(|| domain::badges::markdown(&app_url(), &org, &project.slug)),
        });
        super::fit::gallery(&mut answer);
        Ok(structured(answer))
    }

    #[tool(
        description = "Change a project's settings. Fields left out stay as they are. These are defaults: a build's visualci.yml overrides them field by field. `ignore_rules` replaces the project's rules for what changes on every run, as a list of `{snapshots, json_paths, text_patterns}`: `snapshots` is a required glob over snapshot names (`api/invoices/**`, `**` for all), `json_paths` like `$.generated_at`, `$.items[*].id` and `text_patterns` regular expressions. For screenshots and pages, `region` (`{\"bottom\": 150}`: bands along the image's edges, in pixels) and `rects` (`[{\"x\": 0, \"y\": 0, \"width\": 300, \"height\": 40}]`) are left out of the image diff. `pdf_text_patterns`, like `text_patterns`, masks matching text in PDFs.",
        annotations(
            title = "Update project",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn update_project(
        &self,
        Parameters(args): Parameters<UpdateProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut project = need!(Self::project(&rc, args.project.as_deref()));
        // A project token sits in CI, often where a pull request's jobs can read it: with it, anyone could send the
        // project's build events to their own server. The webhook is a person's to set, as an admin.
        if (args.change.webhook_url.is_some() || args.change.webhook_secret.is_some())
            && !matches!(principal_of(&rc), Some(Principal::User { .. }))
        {
            return Ok(tool_error(
                "setting a project's webhook needs a person (an admin of its organization, with a personal access \
                 token), not a project token",
            ));
        }
        // The same for its Slack channel: a token could send the reminders, with their links, elsewhere
        if args.change.slack_webhook_url.is_some() && !matches!(principal_of(&rc), Some(Principal::User { .. })) {
            return Ok(tool_error(
                "setting a project's Slack webhook needs a person (an admin of its organization, with a personal \
                 access token), not a project token",
            ));
        }
        if let Err(e) = Self::need_role(&rc, &project, Role::Admin, "change a project's settings").await? {
            return Ok(tool_error(e));
        }
        let mut change = args.change;
        if let Some(url) = change.repository_url.take()
            && !crate::forge::open_source_refresh::same_link(&project, &url).await.map_err(internal)?
        {
            let Some(Principal::User { user, .. }) = principal_of(&rc) else {
                return Ok(tool_error(
                    "linking a repository needs a person (signed in with the repository's forge, as an admin or \
                     maintainer of it), not a project token",
                ));
            };
            // The forge must agree: the person maintains the repository there, and VisualCI can reach it.
            project = match crate::forge::link::link_repository(
                project,
                &user,
                &url,
                change.forge_token.as_deref(),
                change.move_link,
            )
            .await
            {
                Ok(linked) => linked,
                Err(e) if e.status().is_client_error() => return Ok(tool_error(e.to_string())),
                Err(e) => return Err(internal(e)),
            };
        }
        match domain::projects::change_settings(project, user_id(&rc), change).await.map_err(internal)? {
            Ok(p) => Ok(structured(json!({ "settings": domain::projects::Settings::of(&p).await.map_err(internal)? }))),
            Err(m) => Ok(tool_error(m)),
        }
    }

    #[tool(
        description = "Create a project token (`vci_...`) for CI or the CLI. The token is in this answer only: store it where it's needed (e.g. as VISUALCI_TOKEN).",
        annotations(
            title = "Create project token",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_project_token(
        &self,
        Parameters(args): Parameters<CreateTokenArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        if let Err(e) = Self::need_role(&rc, &project, Role::Admin, "create project tokens").await? {
            return Ok(tool_error(e));
        }
        let Some(Principal::User { user, .. }) = principal_of(&rc) else {
            return Ok(tool_error("creating a project token needs a personal access token"));
        };
        let name = args.name.trim();
        if name.is_empty() {
            return Ok(tool_error("give the token a name"));
        }
        let (token, id) = match crate::auth::tokens::make_project_token(&user, project.id, name).await {
            Ok(made) => made,
            Err(e) => return Ok(tool_error(refusal(e)?)),
        };
        Ok(structured(json!({ "id": id, "name": name, "token": token })))
    }

    #[tool(
        description = "Delete a project token. Anything still using it (a CI variable) stops working.",
        annotations(
            title = "Delete project token",
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_project_token(
        &self,
        Parameters(args): Parameters<DeleteTokenArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(Self::project(&rc, args.project.as_deref()));
        if let Err(e) = Self::need_role(&rc, &project, Role::Admin, "delete project tokens").await? {
            return Ok(tool_error(e));
        }
        if !crate::auth::tokens::remove_project_token(project.id, args.token_id).await.map_err(internal)? {
            return Ok(tool_error(format!("no token {} in this project", args.token_id)));
        }
        Ok(structured(json!({ "deleted": args.token_id })))
    }

    #[tool(
        description = "Delete a project, only when the person you work for asked you to (organization admins with their own token, never a project token). `confirm` repeats its full name, `org/project`. It's hidden at once: its pages and answers are gone, its project tokens stop working, CI uploads to it are refused, and each open pull request's check completes as neutral. Its name and repository are free straight away. Everything in it is purged after 7 days; until then, VisualCI support can restore it.",
        annotations(
            title = "Delete project",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn delete_project(
        &self,
        Parameters(args): Parameters<DeleteProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(Principal::User { user, .. }) = principal_of(&rc) else {
            return Ok(tool_error(
                "a project token can't delete a project: an admin of the organization deletes it with their own \
                 token, or in the project's Settings tab",
            ));
        };
        let project = need!(Self::project(&rc, Some(&args.project)));
        if let Err(e) = Self::need_role(&rc, &project, Role::Admin, "delete a project").await? {
            return Ok(tool_error(e));
        }
        let name = format!("{}/{}", Self::organization_of(&project).await?.slug, project.slug);
        if args.confirm.trim() != name {
            return Ok(tool_error(format!("to delete it, `confirm` must be the project's full name: {name}")));
        }
        domain::project_deletion::delete(&project, &user).await.map_err(internal)?;
        Ok(structured(json!({
            "deleted": name,
            "hidden": true,
            "purge_after_days": domain::project_deletion::PURGE_AFTER_DAYS,
            "message": format!(
                "{name} is deleted and hidden everywhere now. Its builds, snapshots and images are purged after {} \
                 days; until then, contact VisualCI support to restore it.",
                domain::project_deletion::PURGE_AFTER_DAYS
            ),
        })))
    }
}
