---
name: visualci-bitbucket
description: "Sets up VisualCI in Bitbucket Pipelines (bitbucket-pipelines.yml): the token as a secured variable, installing the CLI, creating the build, uploading snapshots and finalizing, including parallel steps. Use when the user wants visual or snapshot review in Bitbucket Pipelines, or a project has bitbucket-pipelines.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/bitbucket.md
---

<!-- Generated from frontend/content/docs/ci/bitbucket.md by frontend/scripts/skills.mjs. Edit the page. -->

# Bitbucket Pipelines

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Add `VISUALCI_TOKEN` (a project token) as a secured repository variable. The CLI reads the commit from `BITBUCKET_COMMIT`, the branch from `BITBUCKET_BRANCH` and the pull request from `BITBUCKET_PR_ID`.

```yaml
pipelines:
  default:
    - step:
        name: Test
        image: node:24-bookworm
        script:
          - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
          - echo "<sha256>  visualci.tar.gz" | sha256sum -c
          - mkdir -p /usr/local/bin && tar xzf visualci.tar.gz --strip-components=1 -C /usr/local/bin visualci-x86_64-unknown-linux-musl/visualci
          - export VISUALCI_BUILD_ID=$(visualci build create)
          - npm test -- -u # write snapshots instead of failing; see the snapshot guides
          - visualci upload --from auto src tests
          - visualci build finalize
```

Pin the image the tests run in to a fixed release (`node:24-bookworm`, what `node:24` is today): the fonts and system libraries a browser draws screenshots with come with the OS, so when a floating tag moves to a new release, every screenshot changes against its baseline.

Bitbucket clones 50 commits deep by default. That's enough history for VisualCI to find the base build; set `clone: depth: full` if branches live longer.

## Parallel steps

Parallel steps share one build through a nonce and finalize their own shard:

```yaml
- parallel:
    - step:
        script:
          - export VISUALCI_BUILD_ID=$(visualci build create --nonce "$BITBUCKET_BUILD_NUMBER" --shards 2)
          - npm run test:unit -- -u && visualci upload --from auto src
          - visualci build finalize --shard 0
    - step:
        script:
          - export VISUALCI_BUILD_ID=$(visualci build create --nonce "$BITBUCKET_BUILD_NUMBER" --shards 2)
          - npm run test:e2e && visualci upload screenshots
          - visualci build finalize --shard 1
```

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/bitbucket.md. All of VisualCI's documentation: https://visualci.com/llms.txt
