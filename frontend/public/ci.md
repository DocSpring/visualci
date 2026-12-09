# Add VisualCI to CI

For a coding agent adding VisualCI to a repository's CI. The project and its token exist already (see
https://visualci.com/install.md for the whole setup). The token is the CI secret `VISUALCI_TOKEN`.

Every provider runs the same three steps around the tests:

```sh
curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/v{{cli_version}}/visualci-x86_64-unknown-linux-musl.tar.gz
echo "{{cli_sha256}}  visualci.tar.gz" | sha256sum -c
mkdir -p "$HOME/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$HOME/bin" visualci-x86_64-unknown-linux-musl/visualci
export VISUALCI_BUILD_ID=$(visualci build create)
# run the tests (writing snapshots instead of failing), then:
visualci upload          # sends visualci.yml's uploads
visualci build finalize
```

- **GitHub Actions:** https://visualci.com/docs/ci/github-actions.md. Check out with `fetch-depth: 0`. Skip the steps
  when `VISUALCI_TOKEN` is empty (pull requests from forks).
- **CircleCI:** https://visualci.com/docs/ci/circleci.md
- **GitLab CI:** https://visualci.com/docs/ci/gitlab.md
- **Buildkite, Jenkins, Bitbucket, Semaphore, TeamCity, Travis:** `https://visualci.com/docs/ci/<name>.md` (`buildkite`,
  `jenkins`, `bitbucket`, `semaphore`, `teamcity`, `travis`)
- **Anything else:** https://visualci.com/docs/ci/other.md

Parallel jobs share one build: `visualci build create --nonce <the workflow's id> --shards <n>`, and each job runs
`visualci build finalize --shard <i>`. A change never fails CI; the pull request's VisualCI check waits for review.

To stop pull requests merging before the review, require the `VisualCI` check:
https://visualci.com/docs/agents/#make-the-check-block-merges.
