---
title: Other CI providers
description: Use VisualCI from any CI system, Jenkins, Bitbucket Pipelines, Semaphore, TeamCity and the rest, with the CLI's environment variables.
---

The CLI runs anywhere it can reach `https://visualci.com`. It needs a project token and three facts about the run: the commit, the branch and, for pull requests, the number.

## Environment variables

| Variable | What it is |
| --- | --- |
| `VISUALCI_TOKEN` | A project token (`vci_...`). Required. |
| `VISUALCI_BUILD_ID` | The build that `upload` and `finalize` add to. Set it from `visualci build create`. |
| `VISUALCI_COMMIT` | The commit the files come from. Default: `CIRCLE_SHA1`, `GITHUB_SHA`, then `git rev-parse HEAD`. |
| `VISUALCI_BRANCH` | The branch. Default: `CIRCLE_BRANCH`, `GITHUB_HEAD_REF`, `GITHUB_REF_NAME`, then `git rev-parse --abbrev-ref HEAD`. |
| `VISUALCI_PR` | The pull request number. Default: the number at the end of `CIRCLE_PULL_REQUEST`. |
| `VISUALCI_API_URL` | The server, for self-hosting. Default: `https://visualci.com`. |

Most CI systems check out a commit without a branch, so `git rev-parse --abbrev-ref HEAD` prints `HEAD`. Set `VISUALCI_BRANCH` from your provider's branch variable:

| Provider | Branch | Commit |
| --- | --- | --- |
| Jenkins (multibranch) | `BRANCH_NAME` | `GIT_COMMIT` |
| Bitbucket Pipelines | `BITBUCKET_BRANCH` | `BITBUCKET_COMMIT` |
| Semaphore | `SEMAPHORE_GIT_BRANCH` | `SEMAPHORE_GIT_SHA` |
| TeamCity | `%teamcity.build.branch%` | `%build.vcs.number%` |
| Travis CI | `TRAVIS_BRANCH` | `TRAVIS_COMMIT` |

## The commit's history

`visualci build create` sends up to 100 ancestor commits from `git rev-list`. VisualCI compares the build with the approved build of the nearest one, and falls back to the default branch's latest approved build. A shallow clone has no ancestors to send, so every build compares with the default branch. Fetch enough history before creating the build.

## Parallel jobs

Parallel jobs can share one build:

- Each job runs `visualci build create --nonce <id> --shards <n>`. The same nonce returns the same build, so pick something all the jobs share, such as the workflow's id plus the job's name.
- Each job uploads its files and runs `visualci build finalize --shard <i>`, with shards numbered from 0.
- VisualCI compares the build once all `n` shards have finalized.

Add `--subset` when some jobs may not run. Snapshots that weren't sent are then carried forward instead of counted as removed.

## Several suites in one project

`visualci build create --name <suite>` keeps separate builds, and separate baselines, for suites that run in different jobs, such as `--name rspec` and `--name jest`.

## Waiting for the result

`visualci build finalize --wait` waits until VisualCI has compared the build and prints what changed. It exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out. Under the default `review` mode a build with changes still passes: the GitHub check holds the pull request instead. See [GitLab CI](/docs/ci/gitlab/#reviewing-without-a-github-check) for the other modes.
