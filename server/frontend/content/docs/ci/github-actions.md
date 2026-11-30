---
title: GitHub Actions
description: Send VisualCI builds from GitHub Actions, including runners from Blacksmith and Depot, with the right commit and pull request.
---

Add `VISUALCI_TOKEN` (a project token) to the repository's Actions secrets. Then add these steps to the job that runs your tests:

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
      # On pull requests, report the branch's own commit, not GitHub's merge commit.
      VISUALCI_COMMIT: ${{ github.event.pull_request.head.sha || github.sha }}
      VISUALCI_PR: ${{ github.event.pull_request.number }}
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }}
          fetch-depth: 0 # VisualCI finds the baseline through the commit's ancestors
      - name: Install VisualCI
        run: |
          curl -fsSL https://visualci.com/install.sh | VISUALCI_INSTALL_DIR="$RUNNER_TEMP" sh
          echo "$RUNNER_TEMP" >> "$GITHUB_PATH"
      - name: Start a VisualCI build
        run: echo "VISUALCI_BUILD_ID=$(visualci build create)" >> "$GITHUB_ENV"
      - run: npm test -- -u # write snapshots instead of failing; see the snapshot guides
      - name: Send snapshots
        if: always()
        run: |
          visualci upload --from auto src tests
          visualci build finalize
```

## Commit, branch and pull request

The CLI reads `GITHUB_SHA`, then `GITHUB_HEAD_REF` (on pull requests) or `GITHUB_REF_NAME` for the branch. On a `pull_request` event, `GITHUB_SHA` is a merge commit GitHub made, and the check would land on that commit instead of the branch's. Setting `VISUALCI_COMMIT` to the head commit, as above, avoids that. `VISUALCI_PR` sets the pull request number.

`fetch-depth: 0` gives the CLI the commit's history, which it sends so VisualCI can find the nearest approved ancestor.

## Blacksmith, Depot and other runners

Blacksmith, Depot and other GitHub Actions runner providers run the same workflow with a different `runs-on`. Nothing else changes.

## Parallel jobs

Matrix or sharded jobs can share one build. Each job creates the build with the same nonce, and finalizes its own shard:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --nonce "$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT" --shards 4)
# ... tests and uploads ...
visualci build finalize --shard "$SHARD_INDEX" # 0 to 3
```

See [Other CI providers](/docs/ci/other/#parallel-jobs).
