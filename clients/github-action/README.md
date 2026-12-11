# VisualCI GitHub Action

`action.yml` is a composite action: it installs the pinned visualci CLI (`install-cli.sh`: straight from the GitHub
release, checked with `gh attestation verify` against DocSpring/visualci's release workflow), or uses the binary in
`cli`, creates the workflow run's build for a suite, uploads, and finalizes. Every job of a run that uses the same
`name` joins one build, so matrix and split jobs share it (`finalize: false` in each, then `finalize-only: true` in a
job that `needs` them). The CLI reads the commit, branch and pull request from the GitHub event, and fetches the
history a shallow checkout lacks. With no token, a job with `permissions: id-token: write` signs in with the run's
GitHub OIDC ID token (`visualci build create --token-file`), and VisualCI gives it a token for the run's build alone.
Without either, a fork's pull request on a public repository whose project is open source is sent anyway (VisualCI checks the run with
GitHub, the run uploads a small proof artifact, and VisualCI gives it a token for that build alone, which waits for a
person's review); anywhere else it skips with a notice.

```yaml
permissions:
  id-token: write # VisualCI checks the run with GitHub: no token needed
  contents: read
# ...
- uses: DocSpring/visualci-action@v1
  with:
    upload: |
      screenshots --platform chromium-linux --threshold 0.1
      src --from jest
```

VisualCI's own CI uses it from this directory (`uses: ./clients/github-action`, the `visual` job).

## Publishing

The Marketplace lists it from its own public repository, with `action.yml` at the root:
[DocSpring/visualci-action](https://github.com/DocSpring/visualci-action)
([its listing](https://github.com/marketplace/actions/visualci-visual-review)). Each CLI release copies `action.yml` and
`install-cli.sh` there (release.yml's `action-repo` job), tags the next v1.x.y and moves `v1`; that repository's
README and LICENSE are its own. Change the action here, never there.
