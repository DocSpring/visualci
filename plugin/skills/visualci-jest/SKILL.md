---
name: visualci-jest
description: "Sends Jest snapshot files to VisualCI, so a changed snapshot waits for review instead of failing the build: running Jest with -u in CI and uploading the .snap files, one snapshot per test. Use when a project uses Jest snapshots (toMatchSnapshot, __snapshots__/*.snap) with VisualCI. Not for Vitest or screenshots."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/snapshots/jest.md
---

<!-- Generated from frontend/content/docs/snapshots/jest.md by frontend/scripts/skills.mjs. Edit the page. -->

# Jest

Jest writes snapshots to `__snapshots__/*.snap` next to each test file. VisualCI reads those files and splits them into one snapshot per test, so a changed snapshot is reviewed on VisualCI instead of failing the build.

## 1. Stop committing snapshot files

Already commit your snapshot files and review them in pull requests? You can keep doing that and skip steps 1 to 3: see [Keeping your committed snapshots](#keeping-your-committed-snapshots).

The baselines live on VisualCI, so the snapshot files don't belong in git. Add them to `.gitignore`:

```gitignore
__snapshots__/
```

Then remove the committed copies (`git rm -r --cached` on those paths). In a new project, the first build has nothing to compare against and becomes the baseline (on the default branch, or a pull request's first build when the default branch has none yet). In a project that already has builds, the snapshots show as added the first time, for your agent to approve once.

## 2. Write snapshots instead of failing

Run Jest with `-u` (`--updateSnapshot`), locally and in CI:

```sh
npx jest -u
```

With no snapshot files in the checkout, Jest would treat every snapshot as new. In CI, Jest's `--ci` mode fails a test with a new snapshot instead of writing it; `-u` makes Jest write every snapshot, so the run only fails on real test failures. VisualCI does the comparing.

## 3. Upload after the tests

In the CI job, after the tests (see [Quick start](https://visualci.com/docs/quick-start.md) for creating the build):

```sh
visualci upload --from jest src
visualci build finalize
```

Snapshot names are the file's path without `__snapshots__/` and the extension, then the test's name. `--from auto` detects each file's framework, for repositories with several.

When a snapshot changed, CI still passes and the pull request's check waits. Your coding agent reads the change with `get_snapshot`, which shows text snapshots as a unified diff and JSON as changes by path (`items[3].price: 10 → 12`), then approves it or fixes the code. See [Coding agents](https://visualci.com/docs/agents.md).

## Keeping your committed snapshots

To add VisualCI without changing how your tests run or what you commit, keep the snapshot files in git, run the tests as now, and upload the committed files as they are:

```sh
npx jest --ci                   # your current test command
visualci upload --from jest src
visualci build finalize
```

A snapshot that doesn't match its committed file still fails the test, and you update it as you do today (`jest -u`). VisualCI compares each pull request's committed files with the approved ones: a change waits for review on the pull request's check, your agent reviews it over MCP, and the approval carries over when the pull request merges. See [Keep your committed snapshots](https://visualci.com/docs/snapshots/committed.md) for when to choose this.

## Ignore volatile values

Timestamps, generated IDs and other values that change on every run would show up as changes. Ignore them in [`visualci.yml`](https://visualci.com/docs/reference/config.md) at the root of your repository. Each rule names the snapshots it applies to with a glob:

```yaml
ignore:
  - snapshots: "src/api/**"
    json_paths: ["$.generated_at", "$.items[*].id"]
  - snapshots: "**"
    text_patterns: ['\d{4}-\d{2}-\d{2}T[\d:.]+Z']
```

- `json_paths` for JSON snapshots: `$.generated_at`, `$.items[*].id`, `$..request_id`;
- `text_patterns`, regular expressions for every text format.

Matching values are replaced with `[ignored]` on both sides before comparing, so a new rule takes effect without approving the baseline again. Projects without the file use the rules on the project's **Settings** tab.

## Before you push

`visualci check` runs the same comparison from your laptop:

```sh
npx jest -u && visualci check --from jest src
```

It creates a local build, waits for the result and prints what changed, with a link to the diff. Approving a local change makes it the baseline for your branch, so CI matches it when you push. Screenshots keep a separate set per environment (`ci`, `local-mac`, `local-linux`); text and PDFs share one.

With the snapshot folder listed in visualci.yml's `uploads` (step 3), one command runs the tests inside a build and sends the files when they end, a failing run too:

```sh
visualci test --upload -- npx jest -u
```

Pushing straight to main, without pull requests? See [Repositories without pull requests](https://visualci.com/docs/agents.md#repositories-without-pull-requests).

This skill is the page https://visualci.com/docs/snapshots/jest.md. All of VisualCI's documentation: https://visualci.com/llms.txt
