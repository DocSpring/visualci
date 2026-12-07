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
scripts/release/orb.sh 0.2.42   # the released CLI it installs: writes target/orb/orb.yml
circleci orb validate target/orb/orb.yml
circleci orb publish target/orb/orb.yml visualci/visualci@1.0.0
```

Publish `target/orb/orb.yml`, never `orb.yml` itself. `scripts/release/orb.sh` checks each platform's archive of that
CLI release with `gh attestation verify` (built by DocSpring/visualci's release workflow), then writes its SHA-256 and
the version into the copy. The orb's `install` downloads the archive straight from the release and refuses one that
doesn't match. `orb.yml` keeps those values empty, so an unpublished copy installs nothing. A user who pins another
`version` passes that release's `sha256` for their platform.

Bump the orb's version for each change (semver), and keep the CLI version its parameters default to in step with the
docs' `VISUALCI_VERSION`.
