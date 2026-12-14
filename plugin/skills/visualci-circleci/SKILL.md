---
name: visualci-circleci
description: "Sets up VisualCI in CircleCI (.circleci/config.yml): the token in a context or project variable, installing the CLI, creating the build, uploading snapshots and finalizing, including parallelism. Use when the user wants visual or snapshot review in CircleCI, or a project has .circleci/config.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/circleci.md
---

<!-- Generated from frontend/content/docs/ci/circleci.md by frontend/scripts/skills.mjs. Edit the page. -->

# CircleCI

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Add `VISUALCI_TOKEN` (a project token) to the project's environment variables or a context. The CLI reads the commit from `CIRCLE_SHA1`, the branch from `CIRCLE_BRANCH` and the pull request from `CIRCLE_PULL_REQUEST`.

```yaml
jobs:
  test:
    docker:
      - image: cimg/node:24.23.0
    steps:
      - checkout
      - run:
          name: Install VisualCI
          command: |
            curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
            echo "<sha256>  visualci.tar.gz" | sha256sum -c
            mkdir -p "$HOME/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$HOME/bin" visualci-x86_64-unknown-linux-musl/visualci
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

Pin the image the tests run in to a fixed release (`cimg/node:24.23.0`, not `cimg/node:lts`): the fonts and system libraries a browser draws screenshots with come with the OS, so when a floating tag moves to a new release, every screenshot changes against its baseline. Moving to a newer one later is a deliberate change: approve its screenshots once.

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

When a pipeline skips every job that sends a build's snapshots (a cached job whose inputs didn't change, or a docs-only push), the job that finalizes it still runs, and a build that was sent nothing fails. Finalize that build with `--allow-empty` instead: its snapshots keep the nearest ancestor's results, its check passes, and the check and the build's page read "No snapshots this run: baseline from #N". Only do this for jobs the pipeline really skipped: a job that ran and sent nothing should still fail.

A skipper that leaves out whole jobs (a planner that compares hashes, say) can run the orb's `finalize` job with
`skip-reason` in their place, like "inputs unchanged since 1a2b3c4": the build is a subset that sends nothing, and the
check and the build's page show the reason. Run it only when the skipper decided to skip.

The baseline only holds approved snapshots, so a skipped build can't pass on it while the branch still has a change nobody approved. When the branch's last build of the suite (same `--name`, environment and branch, at this commit or one in its history, the default branch included) is still being compared, waiting for review, rejected or failed, a build created with `--subset` and finalized with `--allow-empty` (or `--empty-reason`) shows that build's result instead, with a warning naming it: it waits for that review and turns green when the earlier build is approved, stays rejected while it's rejected, and fails while it failed. When the skipped build's visualci.yml compares differently from that build's (a pull request that changed only the file), it doesn't show that build's result: it compares every snapshot of that build that wasn't approved under the new file, unchanged ones too, so a stricter file brings back a change the old one tolerated, and the build page lists what the new file's threshold or masks hide. A failed last build is still followed. If that build was superseded by a later review (a pull request's build on top of it), the skipped build goes by that review: an approval lets it pass, a rejection keeps it rejected, and a review still waiting keeps it waiting. If the branch's last build was sent its snapshots but never finalized (a job before the finalizing one failed), the skipped build finalizes it (once nothing has arrived for it for 5 minutes, or after it timed out) and stands on its review; until then it waits. A build that skipped some of the suite's jobs and ran others does the same per snapshot: a snapshot it wasn't sent that the branch's last build changed, added or removed without an approval is carried from that build, compared with the baseline and reviewed in this build, and a rejected one keeps its rejection. While the branch's last build is still being compared, such a build waits for it (up to 30 minutes; after that it waits for a review instead of passing). Only a build in the commit's history counts (the ancestors the CLI sends with it): after a rebase or a force-push, the branch's builds from before it aren't followed or carried, since their versions may be the old branch's. If the newest of them still has a change nobody approved, the skipped build waits for a review instead, with a warning naming that build: approve it, or run the suite again. A shallow clone, which the CLI reports, still follows the branch's last build wherever its commit is.

## Rerunning failed jobs

"Rerun workflow from failed" starts a new workflow with a new `$CIRCLE_WORKFLOW_ID`, and only the failed jobs run in it. A suite whose jobs passed the first time gets a new build that is sent nothing. That build doesn't fail: VisualCI sees that an earlier build of the same suite (the same `--name`) already compared this commit on this branch, and gives the new build that build's result. Its check shows the earlier build's result, and a review of the earlier build reaches it too. The new build has a warning naming the earlier build. If the earlier build is still being compared, the new one waits for it. If the first run's finalizing job never ran (a job before it failed), its build was never finalized: the new build finalizes it and follows it, once nothing has arrived for it for 5 minutes, even after it timed out (the project's `receive_timeout_minutes`, 60 by default). You don't need to change anything for reruns, and you don't need `--allow-empty` for them.

A suite with no earlier build of the commit still fails when it's sent nothing.

A rerun can also join the first run's build: give `--nonce` a value that stays the same across reruns, such as `$CIRCLE_PIPELINE_ID-rspec`. If that build already timed out, the rerun's `build create` reopens it. The rerun's snapshots then arrive, and its finalize compares the build. If a job of the first run closed the build after an error, only a rerun of that job reopens it.

Snapshot names must be unique across the build's jobs and containers. Sending the same file under a name again is fine. Two containers sending different content under one name is refused with a 409 that names the snapshot: give each test's snapshot a name of its own. A rerun of the same job and container may send other content: its snapshot replaces the one the first attempt sent (CLI 0.2.102 and later).

## Orb

The [`docspring/visualci` orb](https://circleci.com/developer/orbs/orb/docspring/visualci) installs a pinned CLI release (each platform's archive checked against its SHA-256), sends snapshots and finalizes. Every container of a workflow joins the same build of a suite:

```yaml
version: 2.1
orbs:
  visualci: docspring/visualci@1.0.0
jobs:
  test:
    docker:
      - image: cimg/node:24.23.0
    steps:
      - checkout
      - run: npm test -- -u # write snapshots instead of failing; see the snapshot guides
      - visualci/upload:
          from: auto
          paths: src tests
      - visualci/finalize
workflows:
  main:
    jobs:
      - test
```

When several jobs or containers (`parallelism`) add to one suite's build, upload from each (with `build-name` for the suite, and `subset: true` if some can be skipped) and finish it in the orb's `visualci/finalize` job, which `requires` them:

```yaml
workflows:
  main:
    jobs:
      - rspec
      - visualci/finalize:
          names: pdf
          subset: true # when some jobs can be skipped, as in their uploads
          requires: [rspec]
```

A missing `VISUALCI_TOKEN` (a fork's build) skips VisualCI with a message, and a VisualCI outage only reports unless `fail-on-error: true`.

This skill is the page https://visualci.com/docs/ci/circleci.md. All of VisualCI's documentation: https://visualci.com/llms.txt
