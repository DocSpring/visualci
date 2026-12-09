---
name: visualci-gitlab
description: "Sets up VisualCI in GitLab CI (.gitlab-ci.yml): the token as a masked variable, installing the CLI, creating the build, uploading snapshots and finalizing, and the CI modes for reviewing without a GitHub check. Use when the user wants visual or snapshot review in GitLab CI, or a project has .gitlab-ci.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/gitlab.md
---

<!-- Generated from frontend/content/docs/ci/gitlab.md by frontend/scripts/skills.mjs. Edit the page. -->

# GitLab CI

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

The CLI reads the commit from `CI_COMMIT_SHA`, the branch from `CI_COMMIT_REF_NAME` and the merge request from `CI_MERGE_REQUEST_IID`. In a merged results pipeline it reports the source branch's commit and name (`CI_MERGE_REQUEST_SOURCE_BRANCH_SHA` and `CI_MERGE_REQUEST_SOURCE_BRANCH_NAME`), not the merge commit.

```yaml
visual:
  image: node:26-trixie
  variables:
    GIT_DEPTH: 0 # VisualCI finds the baseline through the commit's ancestors
  script:
    - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
    - echo "<sha256>  visualci.tar.gz" | sha256sum -c
    - mkdir -p /usr/local/bin && tar xzf visualci.tar.gz --strip-components=1 -C /usr/local/bin visualci-x86_64-unknown-linux-musl/visualci
    - export VISUALCI_BUILD_ID=$(visualci build create)
    - npm test -- -u
    - visualci upload --from auto src tests
    - visualci build finalize --wait
```

Pin the image the tests run in to a fixed release (`node:26-trixie`, what `node:lts` is today): the fonts and system libraries a browser draws screenshots with come with the OS, so when a floating tag moves to a new release, every screenshot changes against its baseline.

Add `VISUALCI_TOKEN` (a project token) as a masked CI/CD variable.

## Reviewing without a GitHub check

VisualCI posts its check to GitHub pull requests only. For a GitLab repository, choose how the pipeline learns the result with the project's CI mode (on its **Settings** tab, or `update_project` over MCP):

- `wait`: `visualci build finalize --wait` waits until the changes are approved or rejected, then passes or fails.
- `strict`: the job fails on any change that hasn't been approved.
- `review` (the default): the job passes, and the changes wait on VisualCI for your agent to review.

`finalize --wait` exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out (after 900 seconds, or `--timeout`).

This skill is the page https://visualci.com/docs/ci/gitlab.md. All of VisualCI's documentation: https://visualci.com/llms.txt
