# VisualCI GitHub Action

`action.yml` is a composite action: it installs the pinned visualci CLI (`install-cli.sh`: straight from the GitHub
release, checked with `gh attestation verify` against DocSpring/visualci's release workflow), or uses the binary in
`cli`, creates the workflow run's build for a suite, uploads, and finalizes. Every job of a run that uses the same
`name` joins one build, so matrix and split jobs share it (`finalize: false` in each, then `finalize-only: true` in a
job that `needs` them). The CLI reads the commit, branch and pull request from the GitHub event. With no token (a
fork's pull request), it skips with a notice.

```yaml
- uses: DocSpring/visualci-action@v1
  with:
    token: ${{ secrets.VISUALCI_TOKEN }}
    upload: |
      screenshots --platform chromium-linux --threshold 0.1
      src --from jest
```

VisualCI's own CI uses it from this directory (`uses: ./clients/github-action`, the `visual` job).

## Publishing

The Marketplace lists an action from its own public repository, with `action.yml` at the root:
DocSpring/visualci-action, holding a copy of this directory, tagged `v1.0.0` and a moving `v1`. Publishing needs
DocSpring's verified publisher status on GitHub.
