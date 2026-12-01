---
name: visualci-github-actions
description: "Sets up VisualCI in GitHub Actions, including Blacksmith and Depot runners: the token as a secret, installing the CLI, creating the build, uploading snapshots and finalizing, including matrix and parallel jobs. Use when the user wants visual or snapshot review in GitHub Actions, or a project has .github/workflows and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/github-actions.md
---

<!-- Generated from server/frontend/content/docs/ci/github-actions.md by server/frontend/scripts/skills.mjs. Edit the page. -->

# GitHub Actions

Add `VISUALCI_TOKEN` (a project token) to the repository's Actions secrets. Then add these steps to the job that runs your tests:

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }}
          fetch-depth: 0 # VisualCI finds the baseline through the commit's ancestors
      - name: Install VisualCI
        run: |
          curl -fsSL https://visualci.com/install.sh | VISUALCI_VERSION=0.2.1 VISUALCI_INSTALL_DIR="$RUNNER_TEMP" sh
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

A VisualCI action for the GitHub Marketplace is coming. It will turn these steps into one `uses:` with the paths to send. Until it's published, use the steps above.

## Commit, branch and pull request

On a `pull_request` event, `GITHUB_SHA` is a merge commit GitHub made. The CLI reads the branch's own commit and the pull request number from the event payload (`GITHUB_EVENT_PATH`) instead, so the check lands on the branch's commit. On other events it reads `GITHUB_SHA`. The branch comes from `GITHUB_HEAD_REF` on pull requests and `GITHUB_REF_NAME` otherwise.

The checkout step above checks out that same commit, so the history the CLI sends starts from it.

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

See [Other CI providers](https://visualci.com/docs/ci/other.md#parallel-jobs).

## Forks and missing secrets

Pull requests from forks don't get the repository's secrets, so `VISUALCI_TOKEN` is empty there. Decide at the job level, not in a step: a step's `if` can't read the `env` that same step sets, so `if: env.VISUALCI_TOKEN != ''` on a step that sets it never sees the token. Either set `env` on the job and test it in each VisualCI step, or skip the steps for forks:

```yaml
jobs:
  test:
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
    steps:
      - name: Start a VisualCI build
        if: env.VISUALCI_TOKEN != ''
        run: echo "VISUALCI_BUILD_ID=$(visualci build create)" >> "$GITHUB_ENV"
      # ...
      - name: Send snapshots
        if: always() && env.VISUALCI_TOKEN != ''
        run: |
          visualci upload --from auto src tests
          visualci build finalize
```

When the tests are skipped on purpose but the commit should still get a check, finalize with `--allow-empty`.

This skill is the page https://visualci.com/docs/ci/github-actions.md. All of VisualCI's documentation: https://visualci.com/llms.txt
