# Set up VisualCI in this repository

You're a coding agent, and the person you work for wants visual and snapshot review with VisualCI
(https://visualci.com): their tests' screenshots, PDFs and snapshot files go to VisualCI, a change waits for review
instead of failing CI, and you review it over MCP. Work through these steps in order. Ask the person only where a step
says so. Docs for every step: https://visualci.com/llms.txt.

This sets up the hosted service. If the person wants no account, with the references (approved screenshots and PDFs)
committed to the repository, follow https://visualci.com/docs/local.md instead: Local VisualCI, in the CLI.

## 1. Connect the repository

On GitHub: ask the person to open https://app.visualci.com/github/install. It signs them in to VisualCI with GitHub
(that creates their account), installs the VisualCI GitHub App on the account or organization that owns this repository
(installing on an organization takes one of its owners), and lets them pick the repositories to test. Each one they pick
becomes a project, linked to its repository, so its pull requests get a `VisualCI` check. This is the only time you ask
for the App. Already installed it on that account? Ask them instead to sign in at https://app.visualci.com and pick this
repository under **Add repositories**. If the App covers only the repositories they chose on GitHub and this one isn't
listed, the page links to GitHub's settings for the App, where they add it: GitHub asks for their password there.

On gitlab.com: ask the person to sign in at https://app.visualci.com with GitLab, invite `@visualci` to the project
as a Developer (a Maintainer if VisualCI should add the webhook), then choose **Add a GitLab project** and paste the
project's address. They need the Maintainer role on it. https://visualci.com/docs/ci/gitlab.md has the details and the
webhook.

On another provider, or if the person would rather not connect the repository: they sign in at
https://app.visualci.com, and you create the project in step 3.

## 2. Connect to VisualCI

If you don't have VisualCI's tools (`whoami`, `get_build`), add its MCP server, `https://mcp.visualci.com/mcp`
(Streamable HTTP, OAuth). In Claude Code: `claude plugin marketplace add DocSpring/visualci` and
`claude plugin install visualci@visualci` (the MCP server and the skills). If you now have its `authenticate` tool,
call it and ask the person to approve the sign-in in their browser: the tools work in this session. Otherwise ask the
person to run `/reload-plugins`, then `/mcp`, pick visualci and sign in: the tools then work in this session, with no
restart. Other clients: add the URL as a custom MCP server. When a newly added server's tools
don't appear until a new session, ask the person to start one and paste the same prompt there, and stop here. That
session carries on from step 3.

That's the only sign-in you need. The CLI runs in CI, with the project token from step 3.

## 3. Get the project and its token

Call `whoami` with this repository (`repository`: `owner/name`, or its remote URL): its `repository` answer names the
project, or says how to add it. If there's none and the App can't reach the repository, create it (`create_project`,
named after the repository), and on GitHub link it to the repository (`update_project` with `repository_url`) so its
pull requests get a check.

Then create a project token for CI (`create_project_token`) and save it as the CI secret `VISUALCI_TOKEN` yourself. On
GitHub, pipe it into `gh secret set VISUALCI_TOKEN` without printing it, and tell the person it's done. Only for a CI
provider you can't reach, show the token to the person once and ask them to save it. Never commit it.

## 4. Find what to send

Look at the repository and list what it already produces:

- snapshot test files: Jest or Vitest `__snapshots__/*.snap`, insta `snapshots/*.snap`, syrupy `.ambr`,
  rspec-snapshot `.snap`;
- screenshots: Playwright, Cypress, Capybara or other browser tests that save images;
- PDFs a test suite generates.

Prefer what exists. If there's nothing, propose a handful of screenshots of the main screens, and ask the person before
adding tests.

## 5. Write visualci.yml

At the repository root:

```yaml
# yaml-language-server: $schema=https://visualci.com/visualci.schema.json
project: <org>/<project>
uploads:
  - path: <snapshot or screenshot folder>
    from: auto        # for test frameworks' snapshot files; leave out for images and PDFs
```

For browser screenshots, give their upload `prefix: screenshots` and add `threshold: {"screenshots/**": 0.1}` (snapshot
names leave out the uploaded folder, so the prefix is what the glob matches), and `ignore` rules for values that change
on every run. Check it with `check_config` (the file's text): it answers with the problem and its line, or what the file
sets.

## 6. Add it to CI

Follow https://visualci.com/ci.md. Snapshot tests must write their snapshots instead of failing (Jest `-u`,
`INSTA_UPDATE=always INSTA_FORCE_PASS=1`, syrupy `--snapshot-update`), and the snapshot files leave git: add them to
.gitignore and `git rm --cached` them.

## 7. First build

Run the tests, then push and let CI send the first build. The project's first build on the default branch has nothing
to compare against, so it becomes the baseline without a review. Every later build is compared with a baseline, and
its changes wait for review, on the default branch too: a changed image, and an image that's new since the baseline.
Once they're approved, they're the new baseline. A pull request's build also waits for review while the default branch
has no approved build yet.

Check that `get_project` shows `forge_app_installed: true`: then each push gets a `VisualCI` check (a commit status on
GitLab). If it's false, the App isn't on this repository yet, or VisualCI's bot isn't in the GitLab project: send the
person back to step 1.

## 8. Make the check block merges

A pending check only holds up a merge when the repository requires it. Skip this step when the repository's changes are
pushed straight to the default branch (requiring the check would refuse those pushes): its agents review each push's
build instead (step 9). On GitHub, once a pull request has run
VisualCI, ask the person (a repository admin) to require the `VisualCI` check on the default branch, or run the
`gh api` command at https://visualci.com/docs/agents/#make-the-check-block-merges with their go-ahead. On GitLab, ask
them to turn on **Pipelines must succeed** (Settings → Merge requests). Other providers, and GitLab without the bot:
set `ci_mode: wait` or `strict` in visualci.yml.

## 9. Tell the next agent

Add the VisualCI section from https://visualci.com/docs/agents/#add-a-visualci-section-to-agents-md to the
repository's root AGENTS.md (or CLAUDE.md, if that's what its agents read), as it is. It tells every agent working
there to review its own builds over MCP, approve what it meant and fix what it didn't, and never merge past a pending
VisualCI check.
