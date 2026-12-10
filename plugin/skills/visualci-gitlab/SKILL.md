---
name: visualci-gitlab
description: "Sets up VisualCI for a GitLab project on gitlab.com. Covers inviting VisualCI's bot and linking the project, the webhook, and the commit status and merge request note it posts. Also covers .gitlab-ci.yml (the token as a masked variable, installing the CLI, creating the build, uploading snapshots and finalizing), making the status block merges, and the CI modes for setups without the bot. Use when the user wants visual or snapshot review on GitLab, or a project has .gitlab-ci.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/gitlab.md
---

<!-- Generated from frontend/content/docs/ci/gitlab.md by frontend/scripts/skills.mjs. Edit the page. -->

# GitLab CI

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

A project on gitlab.com links to VisualCI through VisualCI's bot, `@visualci`. Once it's linked:

- each commit VisualCI builds gets a `VisualCI` commit status, which waits while changes need review;
- each merge request gets a note listing what changed;
- approvals carry to the target branch when a merge request merges;
- a closed merge request or a deleted branch stops its builds waiting for review;
- people who signed in with GitLab get roles from their access to the project (see [Access](https://visualci.com/docs/reference/access.md)),
  checked every hour.

Self-managed GitLab instances can't be linked yet: they send builds from CI as below, and review with a
[CI mode](#without-the-bot).

## Link the project

1. Sign in to [VisualCI](https://app.visualci.com) with GitLab. You need the Maintainer or Owner role on the project.
2. In GitLab, invite `@visualci` to the project as a Developer (**Manage → Members**). As a Maintainer, it can also add
   the webhook for you.
3. In your VisualCI organization, choose **Add a GitLab project** and paste the project's address. If the bot isn't in
   yet, the project waits for it, and links once the bot has been invited.

## The webhook

The webhook tells VisualCI when a merge request merges or closes, and when a branch is deleted. Without it, VisualCI
still posts its status and note, and catches up with merges and deleted branches within the hour.

On the project's **Settings** tab, VisualCI shows the webhook's URL and secret token. If the bot is a Maintainer, choose
**Set it up for me**. Otherwise, in GitLab, open **Settings → Webhooks → Add new webhook** and fill in:

- **URL**: the webhook URL from VisualCI;
- **Secret token**: the secret token from VisualCI;
- **Trigger**: merge request events and push events.

The **Settings** tab shows when VisualCI last received a delivery.

## The pipeline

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
    - visualci build finalize
```

Pin the image the tests run in to a fixed release (`node:26-trixie`, what `node:lts` is today): the fonts and system libraries a browser draws screenshots with come with the OS, so when a floating tag moves to a new release, every screenshot changes against its baseline.

Add `VISUALCI_TOKEN` (a project token) as a masked CI/CD variable.

## Make the status block merges

The `VisualCI` status joins the commit's pipeline as an external job. In GitLab, turn on **Pipelines must succeed**
(**Settings → Merge requests → Merge checks**): a merge request then can't merge while its changes wait for review, or
after they were rejected.

## Without the bot

A project the bot isn't in, or on a self-managed GitLab, gets no status or note. Choose how the pipeline learns the
result with the project's CI mode (on its **Settings** tab, or `update_project` over MCP), and end the job with
`visualci build finalize --wait`:

- `wait`: `visualci build finalize --wait` waits until the changes are approved or rejected, then passes or fails.
- `strict`: the job fails on any change that hasn't been approved.
- `review` (the default): the job passes, and the changes wait on VisualCI for your agent to review.

`finalize --wait` exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out (after 900 seconds, or `--timeout`).

This skill is the page https://visualci.com/docs/ci/gitlab.md. All of VisualCI's documentation: https://visualci.com/llms.txt
