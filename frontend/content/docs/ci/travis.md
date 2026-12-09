---
title: Travis CI
description: Send VisualCI builds from Travis CI. The CLI reads the commit, branch and pull request from Travis's variables.
skill: visualci-travis
skill_description: Sets up VisualCI in Travis CI (.travis.yml): the token as a repository variable, installing the CLI, creating the build, uploading snapshots and finalizing. Use when the user wants visual or snapshot review in Travis CI, or a project has .travis.yml and VisualCI. Not for other CI providers, or for writing the tests themselves.
---

Add `VISUALCI_TOKEN` (a project token) as a repository environment variable, hidden from the build log. The CLI reads the commit from `TRAVIS_PULL_REQUEST_SHA` or `TRAVIS_COMMIT`, the branch from `TRAVIS_PULL_REQUEST_BRANCH` or `TRAVIS_BRANCH`, and the pull request from `TRAVIS_PULL_REQUEST`.

```yaml
language: node_js
dist: noble # a fixed Ubuntu release (24.04)
node_js: lts/*
git:
  depth: false
install:
  - npm ci
  - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/v{{cli_version}}/visualci-x86_64-unknown-linux-musl.tar.gz
  - echo "{{cli_sha256}}  visualci.tar.gz" | sha256sum -c
  - mkdir -p "$HOME/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$HOME/bin" visualci-x86_64-unknown-linux-musl/visualci
script:
  - export PATH="$HOME/bin:$PATH"
  - export VISUALCI_BUILD_ID=$(visualci build create)
  - npm test -- -u # write snapshots instead of failing; see the snapshot guides
  - visualci upload --from auto src tests
  - visualci build finalize
```

Pin the OS the tests run in to a fixed release (`dist: noble`): the fonts and system libraries a browser draws screenshots with come with the OS, so when Travis's default `dist` moves to a new release, every screenshot changes against its baseline.

`git: depth: false` gives VisualCI the commit's history, so a branch compares with the build it started from.

See [Other CI providers](/docs/ci/other/) for the environment variables and how shards work.
