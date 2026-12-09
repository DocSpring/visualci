---
title: Other CI providers
description: Use VisualCI from any CI system. The CLI reads Jenkins, Bitbucket Pipelines, Semaphore and Travis CI's variables, and takes environment variables everywhere else.
---

The CLI runs anywhere it can reach `https://api.visualci.com`. It needs a project token and three facts about the run: the commit, the branch and, for pull requests, the number.

## Environment variables

| Variable | What it is |
| --- | --- |
| `VISUALCI_TOKEN` | A project token (`vci_...`). Required. |
| `VISUALCI_BUILD_ID` | The build that `upload` and `finalize` add to. Set it from `visualci build create`. |
| `VISUALCI_COMMIT` | The commit the files come from. Default: your CI provider's variable (below), then `git rev-parse HEAD`. |
| `VISUALCI_BRANCH` | The branch. Default: your CI provider's variable, then `git rev-parse --abbrev-ref HEAD`. |
| `VISUALCI_PR` | The pull request number. Default: your CI provider's variable. Set it to `false` for no pull request. |
| `VISUALCI_BASE_BRANCH` | The branch the pull request merges into: the build compares with what that branch approved. Default: your CI provider's variable; sent only with a pull request. Without one, the project's default branch. |
| `VISUALCI_ENVIRONMENT` | Where the build runs: `ci`, `local-mac`, `local-linux` or your own name. Screenshots keep a baseline set per environment. Default: `ci` when a CI provider or `CI=true` is detected, else from the OS. |
| `VISUALCI_API_URL` | The server, for self-hosting. Default: `https://api.visualci.com`. |

## CI providers the CLI reads

The CLI works out which provider it's running on and reads that provider's variables. On a pull request it reports the branch's own commit and name, where the provider gives them, rather than a merge commit and the target branch.

| Provider | Commit | Branch | Pull request |
| --- | --- | --- | --- |
| [CircleCI](/docs/ci/circleci/) | `CIRCLE_SHA1` | `CIRCLE_BRANCH` | `CIRCLE_PULL_REQUEST` |
| [GitHub Actions](/docs/ci/github-actions/) | the event's head commit, or `GITHUB_SHA` | `GITHUB_HEAD_REF`, or `GITHUB_REF_NAME` | the event's number |
| [Buildkite](/docs/ci/buildkite/) | `BUILDKITE_COMMIT` | `BUILDKITE_BRANCH` | `BUILDKITE_PULL_REQUEST` |
| [GitLab CI](/docs/ci/gitlab/) | `CI_MERGE_REQUEST_SOURCE_BRANCH_SHA`, or `CI_COMMIT_SHA` | `CI_MERGE_REQUEST_SOURCE_BRANCH_NAME`, or `CI_COMMIT_REF_NAME` | `CI_MERGE_REQUEST_IID` |
| [Jenkins](/docs/ci/jenkins/) | `GIT_COMMIT` | `CHANGE_BRANCH`, `BRANCH_NAME`, or `GIT_BRANCH` | `CHANGE_ID` |
| [Bitbucket Pipelines](/docs/ci/bitbucket/) | `BITBUCKET_COMMIT` | `BITBUCKET_BRANCH` | `BITBUCKET_PR_ID` |
| [Semaphore](/docs/ci/semaphore/) | `SEMAPHORE_GIT_PR_SHA`, or `SEMAPHORE_GIT_SHA` | `SEMAPHORE_GIT_PR_BRANCH`, or `SEMAPHORE_GIT_BRANCH` | `SEMAPHORE_GIT_PR_NUMBER` |
| [Travis CI](/docs/ci/travis/) | `TRAVIS_PULL_REQUEST_SHA`, or `TRAVIS_COMMIT` | `TRAVIS_PULL_REQUEST_BRANCH`, or `TRAVIS_BRANCH` | `TRAVIS_PULL_REQUEST` |

On Jenkins, `GIT_COMMIT` and `GIT_BRANCH` come from the Git plugin, and `CHANGE_*` and `BRANCH_NAME` from multibranch pipelines.

## Other providers

Elsewhere, set the variables yourself. Most CI systems check out a commit without a branch, so `git rev-parse --abbrev-ref HEAD` prints `HEAD` and the build would record that as its branch. [TeamCity](/docs/ci/teamcity/) shows how.

## The commit's history

`visualci build create` sends up to 100 ancestor commits from `git rev-list`. VisualCI compares the build with the approved build of the nearest one, and falls back to the default branch's latest approved build. A shallow clone has no ancestors to send, so every build compares with the default branch. Fetch enough history before creating the build.

## Parallel jobs

Parallel jobs can share one build:

- Each job runs `visualci build create --nonce <id> --shards <n>`. The same nonce returns the same build, so pick something all the jobs share, such as the workflow's id plus the job's name.
- Each job uploads its files and runs `visualci build finalize --shard <i>`, with shards numbered from 0.
- VisualCI compares the build once all `n` shards have finalized.

Add `--subset` when some jobs may not run. Snapshots that weren't sent then keep their last result instead of counting as removed. A snapshot the branch's last build of the suite changed, added or removed without an approval is carried from that build, for review in this one, rather than from the baseline (a rejected one stays rejected); while that build is still being compared, the subset build waits for it, up to 30 minutes, and after that waits for a review instead of passing. A build that skipped every job, finalized with `--allow-empty`, shows the result of the branch's last build of the suite when that build is still being compared, waiting for review, rejected or failed (or superseded by a review that wasn't an approval), and turns green when it's approved. When the skipped build's visualci.yml compares differently from that build's (a pull request that changed only the file), it doesn't show that build's result: it compares every snapshot of that build that wasn't approved under the new file, unchanged ones too, so a stricter file brings back a change the old one tolerated, and the build page lists what the new file's threshold or masks hide. A failed last build is still followed. A last build that was sent snapshots but never finalized is finalized by the later build once nothing has arrived for it for 5 minutes, and the later build stands on its review. Only a build in the commit's history counts (the ancestors the CLI sends with it): after a rebase or a force-push, the branch's builds from before it aren't followed or carried, since their versions may be the old branch's. If the newest of them still has a change nobody approved, the skipped build waits for a review instead, with a warning naming that build: approve it, or run the suite again. A shallow clone, which the CLI reports, still follows the branch's last build wherever its commit is.

A rerun of only the failed jobs, under a new nonce, can leave a suite whose jobs passed with a new build that is sent nothing. When an earlier build of the same suite already compared the commit on the same branch, the empty build gets that build's result (and follows its review) rather than failing. Its warning names the earlier build. An earlier build that was sent snapshots but never finalized (its finalizing job didn't run) is finalized by the empty build and followed, once nothing has arrived for it for 5 minutes, even after it timed out (the project's `receive_timeout_minutes`, 60 by default).

## Several suites in one project

Use one VisualCI project per repository, and give each test suite a build name: `visualci build create --name pdf`, `--name browser`, `--name jest`. Each name keeps its own builds and baselines, and gets its own GitHub check, named `VisualCI: pdf` and so on (`VisualCI` for builds without a name). Branch protection can require each check by name.

## Waiting for the result

`visualci build finalize --wait` waits until VisualCI has compared the build and prints what changed. It exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out. Under the default `review` mode a build with changes still passes: the GitHub check holds the pull request instead. See [GitLab CI](/docs/ci/gitlab/#reviewing-without-a-github-check) for the other modes.
