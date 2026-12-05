---
name: visualci-buildkite
description: "Sets up VisualCI in Buildkite pipelines: the token as a secret, installing the CLI, creating the build, uploading snapshots and finalizing, including parallel jobs. Use when the user wants visual or snapshot review in Buildkite, or a project has .buildkite/ and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/buildkite.md
---

<!-- Generated from frontend/content/docs/ci/buildkite.md by frontend/scripts/skills.mjs. Edit the page. -->

# Buildkite

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

The CLI reads the commit from `BUILDKITE_COMMIT`, the branch from `BUILDKITE_BRANCH` and the pull request from `BUILDKITE_PULL_REQUEST`.

```yaml
steps:
  - label: ":test_tube: Tests"
    command: |
      curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
      echo "<sha256>  visualci.tar.gz" | sha256sum -c
      mkdir -p "$$HOME/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$$HOME/bin" visualci-x86_64-unknown-linux-musl/visualci
      export PATH="$$HOME/bin:$$PATH"
      export VISUALCI_BUILD_ID=$$(visualci build create)
      npm test -- -u
      visualci upload --from auto src tests
      visualci build finalize
```

`$$` keeps Buildkite from filling in the variables when the pipeline is uploaded, so the job's shell reads them when it runs.

Store `VISUALCI_TOKEN` (a project token) in your secrets manager or agent environment hook.

The commit's history helps VisualCI find the nearest approved ancestor. Buildkite's default checkout is a full clone; if you've made it shallow, deepen it before `visualci build create`.

## Parallel jobs

For a step with `parallelism`, use the same nonce in every job and finalize each job's shard (in a script the step runs; in pipeline YAML, write `$$` for `$`):

```sh
export VISUALCI_BUILD_ID=$(visualci build create --nonce "$BUILDKITE_BUILD_ID-$BUILDKITE_STEP_ID" --shards "$BUILDKITE_PARALLEL_JOB_COUNT")
# ... tests and uploads ...
visualci build finalize --shard "$BUILDKITE_PARALLEL_JOB"
```

This skill is the page https://visualci.com/docs/ci/buildkite.md. All of VisualCI's documentation: https://visualci.com/llms.txt
