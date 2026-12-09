# VisualCI CircleCI orb

`orb.yml` is the source of the `docspring/visualci` orb ([its registry page](https://circleci.com/developer/orbs/orb/docspring/visualci)): `install`, `upload` and `finalize` commands, and a `finalize`
job for workflows where several jobs add to one build. Every container joins the workflow's build of a suite through
the nonce `$CIRCLE_WORKFLOW_ID-<name>`. A missing `VISUALCI_TOKEN` (fork builds) skips VisualCI, and a VisualCI outage
only reports unless `fail-on-error` is set.

CI checks it with `scripts/ci/check_orb.py` (each script rendered with every combination of its boolean parameters,
through `bash -n` and shellcheck).

## Publishing

Each CLI release publishes the orb's next version by itself: the `orb` job in `.github/workflows/release.yml` runs
the steps below with the `CIRCLECI_ORB_TOKEN` repository secret. `scripts/release/orb_bump.py` picks the bump from the
orb's interface (its commands, jobs, executors and their parameters): a patch when that's unchanged (a fix inside a
command's steps), a minor when it only grew (a new command or job, a new parameter with a default). Publish by hand
only for a major version: a change that would break someone's config (anything removed or renamed, a type or default
changed, a new parameter without a default, a job moved to another machine), which the job refuses.

By hand, it needs a CircleCI token of a DocSpring organization admin (1Password `circleci-orb-publish-token`, agents
vault). The orb is in DocSpring's namespace, `docspring` (CircleCI allows one per organization):

```sh
scripts/release/orb.sh 0.2.43   # the released CLI it installs: writes target/orb/orb.yml
circleci orb validate target/orb/orb.yml
circleci orb publish target/orb/orb.yml docspring/visualci@<next version>
```

Publish `target/orb/orb.yml`, never `orb.yml` itself. `scripts/release/orb.sh` checks each platform's archive of that
CLI release with `gh attestation verify` (built by DocSpring/visualci's release workflow), then writes its SHA-256 and
the version into the copy. The orb's `install` downloads the archive straight from the release and refuses one that
doesn't match. `orb.yml` keeps those values empty, so an unpublished copy installs nothing. A user who pins another
`version` passes that release's `sha256` for their platform.

Bump the orb's version for each change (semver): a breaking change by hand, everything else by the release job.
