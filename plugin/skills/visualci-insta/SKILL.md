---
name: visualci-insta
description: "Sends insta (Rust) snapshot files to VisualCI, so a changed snapshot waits for review instead of failing cargo test: accepting snapshots in CI and uploading the .snap files. Use when a Rust project uses insta (assert_snapshot!, snapshots/*.snap) with VisualCI. Not for other languages."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/snapshots/insta.md
---

<!-- Generated from frontend/content/docs/snapshots/insta.md by frontend/scripts/skills.mjs. Edit the page. -->

# insta (Rust)

insta writes `.snap` files, by default to a `snapshots/` directory next to each test file. VisualCI reads them (without insta's header) as one snapshot per file.

## 1. Stop committing snapshot files

Already commit your snapshot files and review them in pull requests? You can keep doing that and skip steps 1 to 3: see [Keeping your committed snapshots](#keeping-your-committed-snapshots).

The baselines live on VisualCI, so the snapshot files don't belong in git. Add them to `.gitignore`:

```gitignore
**/snapshots/*.snap
**/snapshots/*.snap.new
```

Then remove the committed copies (`git rm -r --cached` on those paths). In a new project, the first build has nothing to compare against and becomes the baseline (on the default branch, or a pull request's first build when the default branch has none yet). In a project that already has builds, the snapshots show as added the first time, for your agent to approve once.

## 2. Write snapshots instead of failing

Have insta write every snapshot and let the assertions pass, locally and in CI:

```sh
INSTA_UPDATE=always INSTA_FORCE_PASS=1 cargo test
```

By default insta doesn't write snapshots in CI and fails on any mismatch. `INSTA_UPDATE=always` overwrites the `.snap` files in place, and `INSTA_FORCE_PASS=1` keeps a snapshot assertion from failing the test. VisualCI does the comparing.

## 3. Upload after the tests

In the CI job, after the tests (see [Quick start](https://visualci.com/docs/quick-start.md) for creating the build):

```sh
visualci upload --from insta .
visualci build finalize
```

Snapshot names are the file's path without the extension. `--from auto` detects each file's framework, for repositories with several.

When a snapshot changed, CI still passes and the pull request's check waits. Your coding agent reads the change with `get_snapshot`, which shows text snapshots as a unified diff and JSON as changes by path (`items[3].price: 10 → 12`), then approves it or fixes the code. See [Coding agents](https://visualci.com/docs/agents.md).

## Keeping your committed snapshots

To add VisualCI without changing how your tests run or what you commit, keep the snapshot files in git, run the tests as now, and upload the committed files as they are:

```sh
cargo test
visualci upload --from insta .
visualci build finalize
```

A snapshot that doesn't match its committed file still fails the test, and you update it as you do today (`cargo insta review`). VisualCI compares each pull request's committed files with the approved ones: a change waits for review on the pull request's check, your agent reviews it over MCP, and the approval carries over when the pull request merges. See [Keep your committed snapshots](https://visualci.com/docs/snapshots/committed.md) for when to choose this.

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
INSTA_UPDATE=always INSTA_FORCE_PASS=1 cargo test && visualci check --from insta .
```

It creates a local build, waits for the result and prints what changed, with a link to the diff. Approving a local change makes it the baseline for your branch, so CI matches it when you push. Screenshots keep a separate set per environment (`ci`, `local-mac`, `local-linux`); text and PDFs share one.

With the snapshot folder listed in visualci.yml's `uploads` (step 3), one command runs the tests inside a build and sends the files when they end, a failing run too:

```sh
INSTA_UPDATE=always INSTA_FORCE_PASS=1 visualci test --upload -- cargo test
```

Pushing straight to main, without pull requests? See [Repositories without pull requests](https://visualci.com/docs/agents.md#repositories-without-pull-requests).

This skill is the page https://visualci.com/docs/snapshots/insta.md. All of VisualCI's documentation: https://visualci.com/llms.txt
