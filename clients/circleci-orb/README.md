# VisualCI CircleCI orb

`orb.yml` is the source of the `visualci/visualci` orb: `install`, `upload` and `finalize` commands, and a `finalize`
job for workflows where several jobs add to one build. Every container joins the workflow's build of a suite through
the nonce `$CIRCLE_WORKFLOW_ID-<name>`. A missing `VISUALCI_TOKEN` (fork builds) skips VisualCI, and a VisualCI outage
only reports unless `fail-on-error` is set.

CI checks it with `scripts/ci/check_orb.py` (each script rendered with every combination of its boolean parameters,
through `bash -n` and shellcheck).

## Publishing

Needs a CircleCI token for the DocSpring organization, and the `visualci` namespace (created once):

```sh
circleci namespace create visualci --org-id <DocSpring's CircleCI org id>
circleci orb create visualci/visualci
circleci orb validate clients/circleci-orb/orb.yml
circleci orb publish clients/circleci-orb/orb.yml visualci/visualci@1.0.0
```

Bump the orb's version for each change (semver), and keep the CLI version its parameters default to in step with the
docs' `VISUALCI_VERSION`.
