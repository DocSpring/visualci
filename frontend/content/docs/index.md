---
title: VisualCI docs
description: Visual and snapshot testing for AI agents. Set up CI, connect your coding agent, and send PDFs, screenshots and snapshot tests.
---

VisualCI checks the files your tests produce: PDFs, browser and mobile screenshots, and JSON, HTML and text snapshots. It renders every PDF page in one pinned environment, skips anything it has seen before, and diffs the rest.

A change doesn't fail the build. The pull request's GitHub check waits while your coding agent reads the diff over MCP and checks it against the code. Then the agent approves the change, or fixes the code and pushes again.

## Start here

- [Quick start](/docs/quick-start/): install the GitHub App and pick your repositories, then the CLI, and run your first build.
- [Coding agents](/docs/agents/): connect an agent to the MCP server and let it review builds.
- [CI providers](/docs/ci/): GitHub Actions, CircleCI, Buildkite, GitLab and the rest.
- [Local VisualCI](/docs/local/): compare and review on your own machine and in your own CI, with no account. The references are committed to your repository.

## What you can send

- **Snapshot tests** that your test framework already writes: [Jest](/docs/snapshots/jest/), [Vitest](/docs/snapshots/vitest/), [insta](/docs/snapshots/insta/), [syrupy](/docs/snapshots/syrupy/), [rspec-snapshot](/docs/snapshots/rspec-snapshot/) and [Laravel Rust](/docs/snapshots/laravel-rust/) (screenshots too).
- **[Screenshots](/docs/screenshots/)** from browsers and mobile apps.
- **[PDFs](/docs/pdfs/)**, rendered page by page on VisualCI's servers.

## For agents

Every page here is also Markdown: add `.md` to its URL without the trailing slash, or request it with `Accept: text/markdown`. [llms.txt](https://visualci.com/llms.txt) lists every page, and [llms-full.txt](https://visualci.com/llms-full.txt) has all of them on one page.
