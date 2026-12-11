---
title: Keep your committed snapshots
description: Add VisualCI's review to a suite that commits its snapshot files, without changing how your tests run or what you commit.
---

The snapshot guides move the baselines to VisualCI: you stop committing snapshot files, and a changed snapshot waits for review instead of failing the tests. If your suite already commits thousands of snapshot files and your team reviews them as diffs in pull requests, you can add VisualCI without that change. Keep committing the files, run your tests exactly as now, and upload the committed files from CI as they are.

## What you get

VisualCI compares each pull request's committed snapshot files with the ones approved before. With the VisualCI GitHub App on the repository ([Quick start](/docs/quick-start/), step 1), you get:

- **A check on the pull request** that waits until the changed snapshots are reviewed. Require it, and a snapshot change can't merge unreviewed.
- **Review by your coding agent over MCP:** `get_snapshot` shows a text snapshot as a unified diff and JSON as changes by path (`items[3].price: 10 → 12`), so an agent reviews snapshot by snapshot instead of scrolling a large diff. See [Coding agents](/docs/agents/).
- **A record of who approved what**, and when.
- **Main stays in step:** approvals carry over when the pull request merges (squash merges too), so the next build on the default branch, with the same committed files, shows no changes. VisualCI hears about the merge from the GitHub App; without it, the default branch's build after a squash or rebase merge shows the change again, for approval there.

Your tests still pass or fail exactly as now: a snapshot that doesn't match its committed file fails the test, and you update the file the way you do today (`cargo insta review`, `jest -u`, `pytest --snapshot-update`).

## Set it up

In the CI job, after your test step, upload the snapshot directories from the checkout. Don't update them first: the point is to send what the pull request commits. Vitest without `CI` set, and rspec-snapshot always, write a missing snapshot and pass, so check that the tests left the checkout clean (`test -z "$(git status --porcelain)"`) before uploading.

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
cargo test || status=$?         # or your test command, unchanged
visualci upload --from auto .   # the committed .snap and .ambr files
visualci build finalize
exit ${status:-0}
```

`--from insta`, `--from jest`, `--from vitest`, `--from syrupy` or `--from rspec` instead of `auto` reads every `.snap` and `.ambr` file under the paths as that framework's, so list only that framework's directories (another framework's file stops the upload). In a large repository, list only the directories that hold snapshots. insta's pending `.snap.new` files are skipped when scanning directories.

With the GitHub Action, as a step after your test step, run even when the tests fail, in a job with `permissions:
id-token: write` ([GitHub Actions](/docs/ci/github-actions/)):

```yaml
- uses: DocSpring/visualci-action@v1
  if: ${{ !cancelled() }}
  with:
    upload: --from auto .
```

The first build on the default branch has nothing to compare against and becomes the baseline, every committed snapshot at once. In a project that already has builds, they show as added the first time, for your agent to approve once.

## Which to choose

Keep your committed snapshots when:

- you have a large existing suite and don't want to move its baselines;
- your team reviews snapshot changes in GitHub and wants that to go on working;
- you want to try VisualCI without changing anything your developers do.

Move the baselines to VisualCI (each snapshot guide's steps) when:

- you'd rather not have snapshot churn in git: no snapshot files in diffs, merges or conflicts;
- you want local runs that don't fail on a snapshot change: `visualci check` compares from your laptop and an approval there becomes your branch's baseline;
- an agent makes most of your changes and reviews them over MCP anyway.

You can switch later. Moving from committed files to VisualCI's baselines is steps 1 and 2 of your framework's guide: stop committing the files, and run the tests in update mode in CI and locally. The approved baselines carry over.
