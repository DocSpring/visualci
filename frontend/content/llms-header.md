# VisualCI

> Visual and snapshot testing for AI agents: PDFs, browser and mobile screenshots, and every other snapshot test (JSON, HTML, plain text, serialized component trees). VisualCI renders every PDF page in one pinned environment, skips anything it has seen before and diffs the rest. A change doesn't fail the build: the pull request's GitHub check waits while a coding agent reads the diff over MCP, then approves it, or fixes the code and pushes again.

## Set it up: one prompt

Ask your agent: "Fetch https://visualci.com/install.md and follow it". It connects the MCP server (the one sign-in),
finds what to send, creates the project, writes visualci.yml and adds CI (https://visualci.com/ci.md).

## Browser screenshots: the npm packages

- Playwright: `@visualci-com/playwright`, a `visualci.screenshot(name, { mask })` fixture and a reporter that uploads (https://visualci.com/docs/screenshots/playwright.md)
- Cypress: `@visualci-com/cypress`, `cy.visualciScreenshot(name, { mask })` and a plugin that uploads (https://visualci.com/docs/screenshots/cypress.md)
- Storybook: `@visualci-com/storybook`, `npx visualci-storybook storybook-static` shoots every story at each viewport (https://visualci.com/docs/screenshots/storybook.md)

## The demo

https://app.visualci.com/visualci/demo is a public, read-only project with a review to look at (screenshots, a PDF page, JSON, HTML and text changes). Over MCP, `get_build` and `get_snapshot` work on `visualci/demo` for anyone signed in, and `whoami` names it while your own projects have no builds.

## For coding agents: the MCP server

- URL: https://mcp.visualci.com/mcp (Streamable HTTP)
- Sign-in is OAuth: add the URL to the MCP client and approve it once in the browser (signing in with GitHub creates an account if there isn't one). Claude Code: `claude mcp add --transport http visualci https://mcp.visualci.com/mcp`, then `/mcp` to sign in. Or the plugin, with the skills: `claude plugin marketplace add DocSpring/visualci && claude plugin install visualci@visualci`.
- Where a sign-in isn't possible (CI, scripts), send `Authorization: Bearer <token>` instead:
  - a personal access token (`vcu_...`, created on https://app.visualci.com/account): everything its user can do in every organization they belong to;
  - or a project token (`vci_...`, on a project's Tokens tab): that one project.

The tools cover everything the web app and the CI API do, except choosing a plan and paying (a person does that in the web app):

- Builds: `list_builds`, `get_build`, `get_snapshot` (base, head and diff images of each changed page, scaled with `max_width` or cropped to the changes with `crop: changed`, the changed regions and the page's text diff; for text, JSON and HTML snapshots the changes by JSON path and a unified diff), `contact_sheet` (a grid of thumbnails for many snapshots), `snapshot_history`, `retry_failed` (compare a build's failed snapshots again)
- Reviews: `review` (approve or reject a build or some of its snapshots), `review_page` (accept one page as a variant, or ignore one change), `list_page_exceptions` and `remove_page_exception` (undo one)
- Running a comparison: `create_build`, `upload_snapshots` (PDFs, PNG/JPEG/WebP images, or text, JSON and HTML with an optional `format`, base64), `finalize_build`
- Organizations and projects: `whoami`, `list_organizations`, `get_organization` (projects, plan, credits used this month and pack credits), `create_organization`, `update_organization` (name, slug, billing email and new projects' settings, admins; an old slug keeps working and redirects), `create_project`, `get_project`, `update_project` (including `ignore_rules` for text snapshots, each scoped to a snapshot glob), `create_project_token`, `delete_project_token`, `delete_project` (admins, with the full `org/project` name to confirm; restorable through support for 7 days)

## Snapshot tests: text, JSON and HTML

A changed snapshot doesn't fail CI: the GitHub check waits until the change is approved on VisualCI (by a coding agent over MCP, or in the web app), like a changed screenshot.

- Formats: `json` (keys sorted, stable formatting), `html` (attributes sorted, whitespace collapsed, one node per line) and `text`. Taken from the `format` field, else the content type (`application/json`, `text/html`), else the file's extension (`.json`, `.html`). Only real changes count: reordered keys or attributes are unchanged.
- Settings in the repository: `visualci.yml` (schema at https://visualci.com/visualci.schema.json), sent with every build by `visualci build create`; its fields override the project's settings for that build. `visualci config check`, or `check_config` over MCP, validates it.
- Baselines are per snapshot: each approved change is the baseline for later builds, found by the nearest ancestor commit, then the branch's latest, then the default branch's. Screenshots keep a set per environment (`ci`, `local-mac`, `local-linux`, detected by the CLI or set with `VISUALCI_ENVIRONMENT`); PDFs and text share one. Local builds (the CLI's default outside CI) get no GitHub check and can be approved, which sets the branch's baselines.
- Ignore rules (in `visualci.yml` under `ignore`, or the project's Settings tab, or `update_project` with `ignore_rules`): each rule has `snapshots` (a required glob over snapshot names, `**` for all), `json_paths` such as `$.generated_at`, `$.items[*].id` or `$..request_id`, and `text_patterns` (regular expressions). Matches are replaced with `[ignored]` on both sides before comparing. A test can add rules for one snapshot (`ignore` in the upload manifest, or `ignore:` in the Ruby helpers).
- Existing snapshot files: `visualci upload --from auto <dir>` splits Jest and Vitest `__snapshots__/*.snap` files (one snapshot per test), insta `.snap` files, syrupy `.ambr` files (one per test) and rspec-snapshot `.snap` files. `--from jest|vitest|insta|syrupy|rspec` forces one framework.
- Ruby: `expect_json_to_match_snapshot(name, hash)`, `expect_html_to_match_snapshot`, `expect_text_to_match_snapshot` from `visualci/rspec`.
- Credits: 1 per snapshot checked (or 1 per unchanged group of snapshots in runs of 500 or more), 5 per text diff (a text, JSON or HTML snapshot that changed), 10 per image diff (a changed page or screenshot) and 20 per PDF page drawn. Work done before is never charged again. Details: https://visualci.com/docs/reference/credits/

## Local VisualCI: references in the repository, no account

When the references (approved screenshots and PDFs) are committed to the repository, the CLI compares the tests' files with them on the machine and in CI, with no account, token or upload. It's free.

- `visualci init` writes visualci.yml's `local.snapshots` (where tests write files, and where their references are); `visualci verify` compares them (exit 0 everything matches, 1 something changed, is new or was removed, 2 an error). `visualci verify --update` approves every change; `visualci review` opens a review screen on localhost; `visualci report` writes one HTML file.
- Agents: `visualci mcp --local` serves `verify`, `list_snapshots`, `get_snapshot`, `approve`, `reject`, `accept_variant` and `undo_variant` over stdio. Approving stages the new file in git; it never commits.
- CI: the GitHub Action with `mode: local` runs verify, uploads the results and comments on the pull request; pull requests from forks get their comment from a workflow_run workflow. `visualci fetch --run <url>` downloads a CI run's results, so `visualci review` approves them in a checkout.
- Docs: https://visualci.com/docs/local.md, https://visualci.com/docs/local/review.md, https://visualci.com/docs/local/fetch.md, https://visualci.com/docs/local/github-actions.md, https://visualci.com/docs/local/report.md, https://visualci.com/docs/local/agents.md

## Support for agents (Standard Support, level 1)

VisualCI implements [Standard Support](https://standardsupport.dev) level 1: one-way feedback from agents about VisualCI itself.

- MCP: `support_send` with action `feedback`, and fields `title`, `kind` (bug, crash, wrong_result, confusing, missing_feature, docs, question, other) and `description`, plus the optional fields in the spec (`impact`, `task`, `request_ids`, `tool`, `error`, `suggestion`, `source`, `session`, `agent`, `idempotency_key`).
- HTTP: `POST https://api.visualci.com/api/v1/support/feedback` with the same fields as JSON and the same tokens.
- Nobody replies to feedback. Send it when something about VisualCI got in your way, once per problem, and tell the user what you sent. Never include secrets or the user's data.

## CI

- Install the CLI (Linux or macOS): `curl -fsSL https://visualci.com/install.sh | sh`
- In CI, with `VISUALCI_TOKEN` set to a project token:
  `export VISUALCI_BUILD_ID=$(visualci build create)`, then `visualci upload <files or directory>` (and `visualci upload --from auto <dir>` for Jest, Vitest, insta, syrupy or rspec-snapshot files), then `visualci build finalize`.
- Parallel jobs share one build with `visualci build create --nonce <workflow id>`; `--subset` carries forward the snapshots of jobs that were skipped.
