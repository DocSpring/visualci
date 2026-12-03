# Set up VisualCI in this repository

You're a coding agent, and the person you work for wants visual and snapshot review with VisualCI
(https://visualci.com): their tests' screenshots, PDFs and snapshot files go to VisualCI, a change waits for review
instead of failing CI, and you review it over MCP. Work through these steps in order. Ask the person only where a step
says so. Docs for every step: https://visualci.com/llms.txt.

## 1. Connect to VisualCI

- **MCP:** if you don't have VisualCI's tools (`whoami`, `get_build`), add the server `https://mcp.visualci.com/mcp`
  (Streamable HTTP, OAuth). In Claude Code: `claude plugin marketplace add DocSpring/visualci` and
  `claude plugin install visualci@visualci` (the MCP server and the skills), then ask the person to run `/mcp` and sign
  in. Other clients: add the URL as a custom MCP server.
- **CLI:** `curl -fsSL https://visualci.com/install.sh | sh`, then `visualci login`: it prints a link and a code for the
  person to approve in their browser, and keeps a token on this machine.

## 2. Find what to send

Look at the repository and list what it already produces:

- snapshot test files: Jest or Vitest `__snapshots__/*.snap`, insta `snapshots/*.snap`, syrupy `.ambr`,
  rspec-snapshot `.snap`;
- screenshots: Playwright, Cypress, Capybara or other browser tests that save images;
- PDFs a test suite generates.
- a Laravel Rust app: its tests can take screenshots and snapshots with the snapshot-testing-laravel crate
  (https://visualci.com/docs/snapshots/laravel-rust.md).

Prefer what exists. If there's nothing, propose a handful of screenshots of the main screens, and ask the person before
adding tests.

## 3. Create the project

Call `whoami`. If the repository is on GitHub and has no project yet, ask the person to install the VisualCI GitHub App
on it: from their organization's page in the app (the setup steps' **Install on GitHub**), or at
https://app.visualci.com/github/install. Installing it makes a project for each repository they maintain, linked to it
for pull request checks. If the setup steps already offer an installation ("Already installed on …"), they choose
**Set it up**. Check with `get_organization` that the project exists. Not on GitHub, or the person would rather not:
create a project named after the repository (`create_project`).

Then create a project token for CI (`create_project_token`). Show the token to the person once and ask them to save it
as the CI secret `VISUALCI_TOKEN`. Never commit it.

## 4. Write visualci.yml

At the repository root:

```yaml
# yaml-language-server: $schema=https://visualci.com/visualci.schema.json
project: <org>/<project>
uploads:
  - path: <snapshot or screenshot folder>
    from: auto        # for test frameworks' snapshot files; leave out for images and PDFs
```

Add `threshold: {"screenshots/**": 0.1}` for browser screenshots, and `ignore` rules for values that change on every
run. Run `visualci config check`.

## 5. Add it to CI

Follow https://visualci.com/ci.md. Snapshot tests must write their snapshots instead of failing (Jest `-u`,
`INSTA_UPDATE=always INSTA_FORCE_PASS=1`, syrupy `--snapshot-update`), and the snapshot files leave git: add them to
.gitignore and `git rm --cached` them.

## 6. First build

Run the tests, then `visualci check <paths>` locally, or push and let CI send the first build. The first build becomes
the baseline.

Then ask the person to install the VisualCI GitHub App on the repository
(https://github.com/apps/visualci-com/installations/new; installing it on an organization's repositories takes an owner
of that organization). Don't skip this: without it VisualCI can't post a check at all, on pull requests or on commits
pushed straight to the default branch, so nothing shows that a build is waiting for review. Once it's installed,
`get_project` shows `forge_app_installed: true`, and the next push gets a `VisualCI` check.

## 7. Make the check block merges

A pending check only holds up a merge when the repository requires it. Skip this step when the repository's changes are
pushed straight to the default branch (requiring the check would refuse those pushes): its agents review each push's
build instead (step 8). On GitHub, once a pull request has run
VisualCI, ask the person (a repository admin) to require the `VisualCI` check on the default branch, or run the
`gh api` command at https://visualci.com/docs/agents/#make-the-check-block-merges with their go-ahead. Other
providers: set `ci_mode: wait` or `strict` in visualci.yml.

## 8. Tell the next agent

Add the VisualCI section from https://visualci.com/docs/agents/#add-a-visualci-section-to-agents-md to the
repository's root AGENTS.md (or CLAUDE.md, if that's what its agents read), as it is. It tells every agent working
there to review its own builds over MCP, approve what it meant and fix what it didn't, and never merge past a pending
VisualCI check.

If you added the MCP server during this session, tell the person its tools load in the next session they start.
