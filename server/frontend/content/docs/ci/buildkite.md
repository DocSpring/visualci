---
title: Buildkite
description: Send VisualCI builds from Buildkite, passing the commit, branch and pull request from Buildkite's variables.
---

The CLI doesn't read Buildkite's variables yet, so pass them in. Buildkite checks out a commit without a branch, so without `VISUALCI_BRANCH` the build would record its branch as `HEAD`.

```yaml
steps:
  - label: ":test_tube: Tests"
    command: |
      export VISUALCI_COMMIT="$$BUILDKITE_COMMIT"
      export VISUALCI_BRANCH="$$BUILDKITE_BRANCH"
      export VISUALCI_PR="$$BUILDKITE_PULL_REQUEST" # "false" outside pull requests, which is ignored
      curl -fsSL https://visualci.com/install.sh | VISUALCI_INSTALL_DIR="$$HOME/bin" sh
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
