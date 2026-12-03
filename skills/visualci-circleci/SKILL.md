---
name: visualci-circleci
description: "Sets up VisualCI in CircleCI (.circleci/config.yml): the token in a context or project variable, installing the CLI, creating the build, uploading snapshots and finalizing, including parallelism. Use when the user wants visual or snapshot review in CircleCI, or a project has .circleci/config.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/circleci.md
---

<!-- Generated from server/frontend/content/docs/ci/circleci.md by server/frontend/scripts/skills.mjs. Edit the page. -->

# CircleCI

Add `VISUALCI_TOKEN` (a project token) to the project's environment variables or a context. The CLI reads the commit from `CIRCLE_SHA1`, the branch from `CIRCLE_BRANCH` and the pull request from `CIRCLE_PULL_REQUEST`.

```yaml
jobs:
  test:
    docker:
      - image: cimg/node:lts
    steps:
      - checkout
      - run:
          name: Install VisualCI
          command: curl -fsSL https://visualci.com/install.sh | VISUALCI_VERSION=0.2.20 VISUALCI_INSTALL_DIR="$HOME/bin" sh
      - run:
          name: Start a VisualCI build
          command: echo "export VISUALCI_BUILD_ID=$($HOME/bin/visualci build create)" >> "$BASH_ENV"
      - run: npm test -- -u # write snapshots instead of failing; see the snapshot guides
      - run:
          name: Send snapshots
          when: always
          command: |
            $HOME/bin/visualci upload --from auto src tests
            $HOME/bin/visualci build finalize
```

`$HOME/bin` must exist and be on the `PATH` in your image; adjust `VISUALCI_INSTALL_DIR` if not.

## Parallel jobs

With `parallelism`, every container creates the build with the same nonce and gets the same build back. Each finalizes its own shard, numbered from 0:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --nonce "$CIRCLE_WORKFLOW_ID-$CIRCLE_JOB" --shards "$CIRCLE_NODE_TOTAL")
# ... tests and uploads ...
visualci build finalize --shard "$CIRCLE_NODE_INDEX"
```

The build is compared once every shard has finalized. The [Ruby helpers](https://visualci.com/docs/screenshots/rspec.md) upload and finalize their shard at exit, and read `CIRCLE_NODE_INDEX` themselves.

If some containers can be skipped (for example, tests split by changed files), add `--subset` when creating the build, so snapshots that weren't sent aren't counted as removed.

When a pipeline skips every job that sends a build's snapshots (a cached job whose inputs didn't change, or a docs-only push), the job that finalizes it still runs, and a build that was sent nothing fails. Finalize that build with `--allow-empty` instead: its snapshots are carried forward from the nearest ancestor, its check passes, and the check and the build's page read "No snapshots this run: baseline from #N". Only do this for jobs the pipeline really skipped: a job that ran and sent nothing should still fail.

Snapshot names must be unique across the build's jobs and containers. Sending the same file under a name again is fine (a job that's run again does it), but two containers sending different content under one name is refused with a 409 that names the snapshot: give each test's snapshot a name of its own.

## Orb

A VisualCI orb (`visualci/visualci`) is coming. It will turn the steps above into `visualci/upload` and `visualci/finalize`. Until it's published, use the steps above.

This skill is the page https://visualci.com/docs/ci/circleci.md. All of VisualCI's documentation: https://visualci.com/llms.txt
