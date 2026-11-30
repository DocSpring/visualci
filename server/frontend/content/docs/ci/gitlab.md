---
title: GitLab CI
description: Send VisualCI builds from GitLab CI, passing the commit and branch from GitLab's variables.
---

The CLI doesn't read GitLab's variables yet, so pass them in. GitLab checks out a commit without a branch, so without `VISUALCI_BRANCH` the build would record its branch as `HEAD`.

```yaml
visual:
  image: node:lts
  variables:
    VISUALCI_COMMIT: $CI_COMMIT_SHA
    VISUALCI_BRANCH: $CI_COMMIT_REF_NAME
    GIT_DEPTH: 0 # VisualCI finds the baseline through the commit's ancestors
  script:
    - curl -fsSL https://visualci.com/install.sh | VISUALCI_INSTALL_DIR=/usr/local/bin sh
    - export VISUALCI_BUILD_ID=$(visualci build create)
    - npm test -- -u
    - visualci upload --from auto src tests
    - visualci build finalize --wait
```

Add `VISUALCI_TOKEN` (a project token) as a masked CI/CD variable.

## Reviewing without a GitHub check

VisualCI posts its check to GitHub pull requests only. For a GitLab repository, choose how the pipeline learns the result with the project's CI mode (on its **Settings** tab, or `update_project` over MCP):

- `wait`: `visualci build finalize --wait` waits until the changes are approved or rejected, then passes or fails.
- `strict`: the job fails on any change that hasn't been approved.
- `review` (the default): the job passes, and the changes wait on VisualCI for your agent to review.

`finalize --wait` exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out (after 900 seconds, or `--timeout`).
