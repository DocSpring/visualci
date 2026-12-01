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

Prefer what exists. If there's nothing, propose a handful of screenshots of the main screens, and ask the person before
adding tests.

## 3. Create the project

Call `whoami`. Use the person's organization, or ask which one. Create a project named after the repository
(`create_project`) unless one exists, and a project token for CI (`create_project_token`). Show the token to the person
once and ask them to save it as the CI secret `VISUALCI_TOKEN`. Never commit it.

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
the baseline. Ask the person to install the VisualCI GitHub App on the repository
(https://github.com/apps/visualci-com/installations/new) for a check on each pull request.

## 7. Tell the next agent

Add to the repository's AGENTS.md (or CLAUDE.md): "VisualCI checks screenshots and snapshots on every push. A change
never fails CI: the VisualCI check waits. After a push, read the build over the VisualCI MCP server (`get_build`, then
`get_snapshot`), approve intended changes with `review`, and fix the code when a change wasn't meant."
