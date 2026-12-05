---
name: visualci-semaphore
description: "Sets up VisualCI in Semaphore (.semaphore/semaphore.yml): the token as a secret, installing the CLI, creating the build, uploading snapshots and finalizing, including parallelism. Use when the user wants visual or snapshot review in Semaphore, or a project has .semaphore/ and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/semaphore.md
---

<!-- Generated from frontend/content/docs/ci/semaphore.md by frontend/scripts/skills.mjs. Edit the page. -->

# Semaphore

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Create a secret named `visualci` with the environment variable `VISUALCI_TOKEN` (a project token). The CLI reads the commit from `SEMAPHORE_GIT_PR_SHA` or `SEMAPHORE_GIT_SHA`, the branch from `SEMAPHORE_GIT_PR_BRANCH` or `SEMAPHORE_GIT_BRANCH`, and the pull request from `SEMAPHORE_GIT_PR_NUMBER`.

```yaml
version: v1.0
name: Tests
agent:
  machine:
    type: e1-standard-2
    os_image: ubuntu2204
blocks:
  - name: Test
    task:
      secrets:
        - name: visualci
      jobs:
        - name: Test
          commands:
            - checkout
            - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
            - echo "<sha256>  visualci.tar.gz" | sha256sum -c
            - mkdir -p "$HOME/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$HOME/bin" visualci-x86_64-unknown-linux-musl/visualci
            - export PATH="$HOME/bin:$PATH"
            - export VISUALCI_BUILD_ID=$(visualci build create)
            - npm test -- -u # write snapshots instead of failing; see the snapshot guides
            - visualci upload --from auto src tests
            - visualci build finalize
```

## Parallelism

With `parallelism: <n>`, every job creates the build with the workflow's id and finalizes its own shard. Semaphore numbers jobs from 1, VisualCI from 0:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --nonce "$SEMAPHORE_WORKFLOW_ID" --shards "$SEMAPHORE_JOB_COUNT")
# ... tests and uploads ...
visualci build finalize --shard "$((SEMAPHORE_JOB_INDEX - 1))"
```

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/semaphore.md. All of VisualCI's documentation: https://visualci.com/llms.txt
