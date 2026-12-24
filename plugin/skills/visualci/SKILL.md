---
name: visualci
description: "Sets up VisualCI, visual regression and snapshot review for PDFs, screenshots, images, JSON, HTML and text: installs the GitHub App (the person picks which repositories become projects) and the CLI, creates a CI token where the CI needs one (GitHub Actions needs none), sends the first build, and picks the visualci-* skill for the user's CI provider and test tools. Use when the user mentions VisualCI, wants visual regression testing, screenshot or PDF comparison, or snapshot changes that wait for review instead of failing CI. Not for a specific CI provider or test tool once VisualCI is set up: use that skill."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/quick-start.md
---

<!-- Generated from frontend/content/docs/quick-start.md by frontend/scripts/skills.mjs. Edit the page. -->

# Quick start

To see what a review looks like first, open the [demo build](https://app.visualci.com/visualci/demo): no sign-in needed.

## 1. Install the GitHub App

1. Open [app.visualci.com/github/install](https://app.visualci.com/github/install). It signs you in with GitHub (that creates your account), then installs the App on your account or on a GitHub organization. Already installed it? Sign in at [app.visualci.com](https://app.visualci.com) instead: the setup steps offer that installation, and **Set it up** uses it.
2. Back in VisualCI, pick the repositories to test. Search and page through everything the App can reach, even an organization with hundreds of repositories. Each one you pick becomes a project, linked to the repository, so its pull requests get a VisualCI check.

Which VisualCI organization you get depends on where you install the App. On your own account, it's your personal organization. On a GitHub organization, it's a VisualCI organization named after it, and your teammates join it when they sign in, with access that follows their permission on the repositories. See [Roles and permissions](https://visualci.com/docs/reference/access.md), which also covers narrowing who approves a project.

You can pick repositories you maintain or administer on GitHub; the others say why not. **Add repositories** on the organization's page picks more later. In GitHub Actions you can skip the pick: a repository's first run with VisualCI's action makes its project ([First run](https://visualci.com/docs/ci/github-actions.md#first-run)).

Not on GitHub? Create a project by hand from the organization's page, or let a coding agent do it over MCP with `create_project` and `create_project_token`. See [Coding agents](https://visualci.com/docs/agents.md).

## 2. Connect your coding agent

Add VisualCI's MCP server, `https://mcp.visualci.com/mcp`, to your coding agent and sign in. The **Connect your coding agent** step shows the command for Claude Code, Codex, Cursor, VS Code and others. In Claude Code:

```sh
claude plugin marketplace add DocSpring/visualci
claude plugin install visualci@visualci
```

Then run `/mcp` and sign in. A newly added server's tools load in the next session you start. See [Coding agents](https://visualci.com/docs/agents.md).

## 3. Add VisualCI to CI

Your agent does this. The **Add VisualCI to CI** step gives you a prompt to paste into it, filled in for your project. The agent reads this guide and the skill for your CI provider (`get_skill`), finds the screenshots, PDFs and snapshot files your tests produce, adds `visualci.yml` and a VisualCI step after your tests, and opens a pull request. GitHub Actions needs no secret; on other CI, the agent saves a token as `VISUALCI_TOKEN`. The step ticks when the first build from CI arrives.

### Doing it yourself

Choose **I'll set it up myself** in that step, or follow these steps. On GitHub Actions, add VisualCI's action after
your tests instead, as [GitHub Actions](https://visualci.com/docs/ci/github-actions.md) shows: it installs the CLI and runs these commands
for you, and needs no token.

`visualci.yml` is optional: every setting has a default, and the action's `upload` input says what to send. A coding
agent adds one to keep the project's settings in the repository. If you add one yourself, remove the action's `upload`
input, because it overrides the file's `uploads` ([visualci.yml](https://visualci.com/docs/reference/config.md)).

Elsewhere, install the CLI on Linux (x86_64 or arm64) or macOS:

```sh
curl -fsSL https://visualci.com/install.sh | sh
```

It downloads the latest [GitHub release](https://github.com/DocSpring/visualci/releases) for Linux (x86_64 and arm64), macOS or Windows (in Git Bash), checks its SHA-256, and installs it to `/usr/local/bin`, or to `$VISUALCI_INSTALL_DIR`. [Read the script](https://visualci.com/install.sh) before you run it. It's a one-time setup on your own machine, so an agent asks you before running it. In CI, download a pinned release and check it against its pinned SHA-256, as each [CI provider's guide](https://visualci.com/docs/ci/github-actions.md) shows, so a new release never changes a build by surprise and nothing runs that wasn't reviewed. Anywhere else with Rust, build it from source:

```sh
cargo install --git https://github.com/DocSpring/visualci visualci-cli
```

Create a project token on the project's **Tokens** tab and set `VISUALCI_TOKEN` to it in your CI provider's secrets. Project tokens start with `vci_`. Then, in the CI job:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
# run your tests, then:
visualci upload spec/artifacts               # PDFs, screenshots, .json, .html and .txt files
visualci upload --from auto src tests        # snapshot files from Jest, Vitest, insta, syrupy or rspec-snapshot
visualci build finalize
```

Browser tests can skip the upload step: [`@visualci-com/playwright`](https://visualci.com/docs/screenshots/playwright.md), [`@visualci-com/cypress`](https://visualci.com/docs/screenshots/cypress.md) and [`@visualci-com/storybook`](https://visualci.com/docs/screenshots/storybook.md) take steady screenshots and upload them when the run ends.

Snapshot names come from file paths. `visualci build create` reads the commit, branch and pull request from your CI provider's environment, or from git. See [Other CI providers](https://visualci.com/docs/ci/other.md) for the variables.

## 4. Review the changes

A new project's first build has nothing to compare against, so it's approved as it was sent and becomes the
baseline. Its check passes as "First build: 3 new snapshots, nothing to compare". Usually that's the build on the pull
request that adds VisualCI, because the default branch has no build yet. Once that pull request merges, the default
branch's build has the same snapshots, and its check reads "3 snapshots unchanged".

After that, each build is compared with the approved build of its nearest ancestor commit, or the default branch's
latest approved build, and nothing becomes a baseline without a review. A pull request from a fork always waits for a
person.

When something changed, the CI job still passes and the GitHub check stays pending. Your agent reads the changes with `get_build` and `get_snapshot`, then approves them with `review`, or fixes the code and pushes again. Approved snapshots become the baseline for later builds on that branch, and reach the default branch when the pull request merges (squash merges too). Other branches never compare with them before then.

When several snapshots changed in exactly the same way, such as a shared header, the build page shows them as one row with their count. One approval covers them all.

Two things make that loop hold: [require the VisualCI check](https://visualci.com/docs/agents.md#make-the-check-block-merges), so a pull request can't merge before its review, and [add a VisualCI section to AGENTS.md](https://visualci.com/docs/agents.md#add-a-visualci-section-to-agents-md), so every agent working in the repository reviews its own builds.

## Next

- [Set up your CI provider](https://visualci.com/docs/ci/github-actions.md)
- [Send your snapshot tests](https://visualci.com/docs/snapshots/jest.md)
- [Keep settings in visualci.yml](https://visualci.com/docs/reference/config.md)
- [Install the agent skills](https://visualci.com/docs/skills.md)

## VisualCI's other skills

Load the one for the user's CI provider and test tools:

- `visualci-bitbucket`: Send VisualCI builds from Bitbucket Pipelines. The CLI reads the commit, branch and pull request from Bitbucket's variables.
- `visualci-buildkite`: Send VisualCI builds from Buildkite. The CLI reads the commit, branch and pull request from Buildkite's variables.
- `visualci-circleci`: Send VisualCI builds from CircleCI, including parallel jobs that share one build.
- `visualci-config`: Keep VisualCI's settings in your repository. Ignore rules scoped to snapshot globs, thresholds, PDF rendering, the CI mode and what to upload, sent with every build.
- `visualci-cypress`: Send Cypress screenshots to VisualCI with @visualci-com/cypress, a command for steady screenshots and a plugin that uploads them.
- `visualci-deterministic`: Make screenshots and rendered images the same on every run, so VisualCI shows only real changes, with recipes for Playwright, Cypress, Storybook, Vitest browser mode, jest-image-snapshot, pytest-mpl and pytest-playwright.
- `visualci-gallery`: Publish approved screenshots at stable public URLs, with a JSON manifest, and show them on your own site as a screenshots page, with libraries for JS, Astro, Ruby, Python and Rust.
- `visualci-github-actions`: Send VisualCI builds from GitHub Actions, including runners from Blacksmith and Depot, with the right commit and pull request.
- `visualci-gitlab`: Send VisualCI builds from GitLab CI, and get a VisualCI status and note on each merge request by inviting VisualCI's bot to the project.
- `visualci-insta`: Send insta snapshot files to VisualCI, so a changed snapshot waits for review instead of failing cargo test.
- `visualci-jenkins`: Send VisualCI builds from a Jenkins pipeline. The CLI reads the commit, branch and pull request from the Git plugin and multibranch pipelines.
- `visualci-jest`: Send Jest snapshot files to VisualCI, so a changed snapshot waits for review instead of failing the build.
- `visualci-laravel-rust`: Screenshot and snapshot tests for Laravel Rust apps with snapshot-testing-laravel, reviewed on VisualCI instead of committed as files.
- `visualci-local`: Compare your tests' screenshots and PDFs with references your repository commits, on your machine and in CI, with no account and no hosted service.
- `visualci-local-agents`: Give a coding agent Local VisualCI's tools over MCP - compare, look at the changed pages and approve.
- `visualci-local-fetch`: Download what visualci verify found in CI, look at each change on your own machine, and approve it into your references without running the tests again.
- `visualci-local-github-actions`: Compare screenshots and PDFs with the references your repository commits in GitHub Actions, and comment on each pull request with what changed, including pull requests from forks.
- `visualci-local-review`: Look at what visualci verify found in your browser, on your own machine, and approve each change into your references with one click.
- `visualci-local-runs`: Run your tests on a laptop against VisualCI's baselines, fail each test once with every snapshot it changed, and approve local changes so CI matches them.
- `visualci-mobile`: Send iOS, Android, React Native and Flutter screenshots to VisualCI, from XCUITest, swift-snapshot-testing, Espresso, Paparazzi, Maestro, Detox and Flutter golden tests.
- `visualci-pdfs`: How VisualCI renders, fingerprints and compares PDFs, page by page, in one pinned environment.
- `visualci-playwright`: Send Playwright screenshots to VisualCI with @visualci-com/playwright, a fixture for steady screenshots and a reporter that uploads them.
- `visualci-review`: Connect a coding agent to VisualCI's MCP server, so it can read each change, check it against the code, and approve it or fix it.
- `visualci-rspec-screenshots`: Compare screenshots from RSpec feature and system specs, and PDFs, JSON, HTML and text, with the visualci gem's matchers.
- `visualci-rspec-snapshot`: Send rspec-snapshot files to VisualCI, so a changed snapshot waits for review instead of failing RSpec.
- `visualci-semaphore`: Send VisualCI builds from Semaphore. The CLI reads the commit, branch and pull request from Semaphore's variables.
- `visualci-storybook`: Screenshot every Storybook story at each viewport with @visualci-com/storybook and review the changes on VisualCI.
- `visualci-syrupy`: Send syrupy snapshot files to VisualCI, so a changed snapshot waits for review instead of failing pytest.
- `visualci-teamcity`: Send VisualCI builds from TeamCity, passing the commit, branch and pull request from TeamCity's parameters.
- `visualci-travis`: Send VisualCI builds from Travis CI. The CLI reads the commit, branch and pull request from Travis's variables.
- `visualci-vitest`: Send Vitest snapshot files to VisualCI, so a changed snapshot waits for review instead of failing the build.

This skill is the page https://visualci.com/docs/quick-start.md. All of VisualCI's documentation: https://visualci.com/llms.txt
