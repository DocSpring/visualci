---
title: Members and access
description: Who can see and change an organization in VisualCI. Access follows each person's permission on the linked GitHub repositories, and invitations cover everyone else.
---

Everyone in an organization has one of three roles:

| Role | Can |
| --- | --- |
| Admin | Everything a member can, plus the organization's name and slug, project settings, new and deleted projects, project tokens, billing and members. |
| Member | Send builds, review and approve changes, and comment. |
| Read | See builds and snapshots. Changes nothing. |

A project token (`vci_...`, for CI) acts as a member of its one project: it sends builds, reviews and comments, but
can't change settings, make tokens or see the organization's members.

## Access follows GitHub

Link a project to its repository on the project's **Settings** tab. The VisualCI GitHub App must be installed on the repository, and you must be its admin or maintainer on GitHub. A repository belongs to one organization (several of its projects may link it). If another organization has it linked, VisualCI says which, and as a maintainer you can move the link to yours with **Move it here** (`move_link` over MCP); that organization's admins get an email. VisualCI follows the repository by GitHub's own ID, so renaming or transferring it, or renaming the GitHub account it belongs to, keeps the link and its checks and pull request comments, and a new repository that takes the old name doesn't get it. The project's repository address follows the new name: at once when GitHub tells VisualCI, within the hour otherwise. Whoever linked it must stay a maintainer: VisualCI checks every hour and unlinks it, with a notice on the project, when they aren't. From then on, anyone who can reach that repository on GitHub gets the matching role when they sign in to VisualCI with GitHub:

| On GitHub | In VisualCI |
| --- | --- |
| Admin or maintain | Admin |
| Write | Member |
| Triage or read | Read |

A person's role is the highest that any linked repository gives them. Members of the GitHub organization get whatever its base permission gives them. Organization owners are admins of every repository, so they become admins.

When someone loses access on GitHub, they lose it here too. GitHub tells VisualCI when collaborators, teams or organization members change, and VisualCI rechecks everyone every hour as well.

Access that comes from GitHub shows as **GitHub** in the organization's member list. To change it, change the person's permission on the repository.

## Invitations

To add someone GitHub doesn't cover (a designer, a contractor, or anyone in an organization with no linked repository), an admin invites them by email address or GitHub login in the organization's **Members** section, choosing their role. They get an email, and the invitation waits in VisualCI until they accept or decline it (signed in with that verified email address or GitHub account): nobody joins an organization without saying so.

An organization can send 50 invitations a day, and one address can get 3 a day. An agent can do the same with the MCP tool `invite_member`. `get_organization` lists the members, each with their role and where their access came from. Members' email addresses are shown to admins only; everyone else sees names and logins.

## Several GitHub accounts

You can link more than one GitHub account to your VisualCI account on the **Account** page. Each one's repositories count. Signing in with a new GitHub account whose verified email address you already use signs you in to your existing account.

## Renaming an organization

An admin changes the organization's name or slug on its **Settings** page, or with `update_organization` over MCP or `PATCH /api/v1/organizations/{org}` with an admin's personal access token (see the [API reference](/docs/reference/api/)). The old slug keeps working for good: its pages and gallery URLs redirect to the new ones, and the CLI, API and MCP accept project names with either, so CI configuration, tokens and links that name the old slug don't break. No other organization can take the old slug.

## Deleting a project

An admin deletes a project at the bottom of its **Settings** tab, typing its name to confirm. It disappears at once: its pages and API answers are gone, its project tokens stop working, CI uploads to it are refused, and the VisualCI check on each open pull request's latest commit completes as neutral ("Project deleted"), even one that was failing, so those pull requests can merge. Its pull request comments are edited to say it was deleted. If branch protection requires the VisualCI check, remove it there, or new pull requests will wait for a check that never comes. Its name and repository are free straight away, so picking the repository again makes a fresh project. Its builds, snapshots and images are deleted for good 7 days later; until then, VisualCI support can restore it. Credits it used this month still count.

An agent can delete a project with the MCP tool `delete_project`, using an admin's own token (a project token can't), with the project's full name (`org/project`) as `confirm`.
