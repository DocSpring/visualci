---
title: Buildkite
description: Send VisualCI builds from Buildkite. The CLI reads the commit, branch and pull request from Buildkite's variables.
skill: visualci-buildkite
skill_description: Sets up VisualCI in Buildkite pipelines: the token as a secret, installing the CLI, creating the build, uploading snapshots and finalizing, including parallel jobs. Use when the user wants visual or snapshot review in Buildkite, or a project has .buildkite/ and VisualCI. Not for other CI providers, or for writing the tests themselves.
---

The CLI reads the commit from `BUILDKITE_COMMIT`, the branch from `BUILDKITE_BRANCH` and the pull request from `BUILDKITE_PULL_REQUEST`.

```yaml
steps:
  - label: ":test_tube: Tests"
    command: |
      curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/v{{cli_version}}/visualci-x86_64-unknown-linux-musl.tar.gz
      echo "{{cli_sha256}}  visualci.tar.gz" | sha256sum -c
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
