---
title: CI providers
description: Send VisualCI builds from any CI system. A guide for each provider, and the three steps they all share.
---

VisualCI runs after your tests in the CI you already use. Every provider does the same three things: create a build, upload what the tests wrote, and finalize the build. A change never fails the job: the pull request's VisualCI check waits for review instead.

- [GitHub Actions](/docs/ci/github-actions/), including Blacksmith and Depot runners, with VisualCI's action.
- [CircleCI](/docs/ci/circleci/), including parallel jobs that share one build.
- [Buildkite](/docs/ci/buildkite/)
- [GitLab CI](/docs/ci/gitlab/), with merge requests.
- [Codeberg and Forgejo](/docs/ci/codeberg/), with Forgejo Actions or Woodpecker.
- [Jenkins](/docs/ci/jenkins/), with multibranch pipelines.
- [Bitbucket Pipelines](/docs/ci/bitbucket/)
- [Semaphore](/docs/ci/semaphore/)
- [TeamCity](/docs/ci/teamcity/)
- [Travis CI](/docs/ci/travis/)
- [Other CI providers](/docs/ci/other/): Bitrise, Drone, Woodpecker, your own runner, or anything else, with environment variables.

Each guide needs a project token as the CI secret `VISUALCI_TOKEN`. The [quick start](/docs/quick-start/) creates the project and its token, or your coding agent can do the whole setup from one prompt: `Fetch https://visualci.com/install.md and follow it`.

The CLI reads the commit, branch and pull request from each provider's own variables, and takes environment variables everywhere else. [Other CI providers](/docs/ci/other/#ci-providers-the-cli-reads) lists the variables it reads.
