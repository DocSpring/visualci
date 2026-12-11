---
name: visualci-rspec-snapshot
description: "Sends rspec-snapshot files to VisualCI, so a changed snapshot waits for review instead of failing RSpec: updating snapshots in CI and uploading the .snap files. Use when a Ruby project uses rspec-snapshot (match_snapshot) with VisualCI. Not for RSpec screenshots or PDFs: see visualci-rspec-screenshots and visualci-pdfs."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/snapshots/rspec-snapshot.md
---

<!-- Generated from frontend/content/docs/snapshots/rspec-snapshot.md by frontend/scripts/skills.mjs. Edit the page. -->

# rspec-snapshot (Ruby)

rspec-snapshot writes one `.snap` file per snapshot to a `__snapshots__` directory next to each spec file. VisualCI reads each file as one snapshot.

## 1. Stop committing snapshot files

Already commit your snapshot files and review them in pull requests? You can keep doing that and skip steps 1 to 3: see [Keeping your committed snapshots](#keeping-your-committed-snapshots).

The baselines live on VisualCI, so the snapshot files don't belong in git. Add them to `.gitignore`:

```gitignore
__snapshots__/
```

Then remove the committed copies (`git rm -r --cached` on those paths). In a new project, the first build has nothing to compare against and becomes the baseline (on the default branch, or a pull request's first build when the default branch has none yet). In a project that already has builds, the snapshots show as added the first time, for your agent to approve once.

## 2. Write snapshots instead of failing

Run RSpec with `UPDATE_SNAPSHOTS=true`, locally and in CI:

```sh
UPDATE_SNAPSHOTS=true bundle exec rspec
```

rspec-snapshot writes a snapshot that doesn't exist yet, and `UPDATE_SNAPSHOTS` makes it overwrite existing ones instead of failing, so the run only fails on real test failures. VisualCI does the comparing.

The [Ruby helpers](https://visualci.com/docs/screenshots/rspec.md) are another way: `expect_json_to_match_snapshot`, `expect_html_to_match_snapshot` and `expect_text_to_match_snapshot` send values to VisualCI directly, with no snapshot files.

## 3. Upload after the tests

In the CI job, after the tests (see [Quick start](https://visualci.com/docs/quick-start.md) for creating the build):

```sh
visualci upload --from rspec spec
visualci build finalize
```

Snapshot names are the file's path without `__snapshots__/` and the extension. `--from auto` detects each file's framework, for repositories with several.

When a snapshot changed, CI still passes and the pull request's check waits. Your coding agent reads the change with `get_snapshot`, which shows text snapshots as a unified diff and JSON as changes by path (`items[3].price: 10 → 12`), then approves it or fixes the code. See [Coding agents](https://visualci.com/docs/agents.md).

## Keeping your committed snapshots

To add VisualCI without changing how your tests run or what you commit, keep the snapshot files in git, run the tests as now, and upload the committed files as they are:

```sh
bundle exec rspec
test -z "$(git status --porcelain spec)"   # fail if a test wrote a snapshot nobody committed
visualci upload --from rspec spec
visualci build finalize
```

rspec-snapshot writes a missing snapshot and passes, so without the `git status` line a pull request that forgot to commit one would upload it anyway.

A snapshot that doesn't match its committed file still fails the test, and you update it as you do today (`UPDATE_SNAPSHOTS=true bundle exec rspec`). VisualCI compares each pull request's committed files with the approved ones: a change waits for review on the pull request's check, your agent reviews it over MCP, and the approval carries over when the pull request merges. See [Keep your committed snapshots](https://visualci.com/docs/snapshots/committed.md) for when to choose this.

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
UPDATE_SNAPSHOTS=true bundle exec rspec && visualci check --from rspec spec
```

It creates a local build, waits for the result and prints what changed, with a link to the diff. Approving a local change makes it the baseline for your branch, so CI matches it when you push. Screenshots keep a separate set per environment (`ci`, `local-mac`, `local-linux`); text and PDFs share one.

With the snapshot folder listed in visualci.yml's `uploads` (step 3), one command runs the tests inside a build and sends the files when they end, a failing run too:

```sh
UPDATE_SNAPSHOTS=true visualci test --upload -- bundle exec rspec
```

Pushing straight to main, without pull requests? See [Repositories without pull requests](https://visualci.com/docs/agents.md#repositories-without-pull-requests).

This skill is the page https://visualci.com/docs/snapshots/rspec-snapshot.md. All of VisualCI's documentation: https://visualci.com/llms.txt
