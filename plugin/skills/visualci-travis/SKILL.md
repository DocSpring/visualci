---
name: visualci-travis
description: "Sets up VisualCI in Travis CI (.travis.yml): the token as a repository variable, installing the CLI, creating the build, uploading snapshots and finalizing. Use when the user wants visual or snapshot review in Travis CI, or a project has .travis.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/travis.md
---

<!-- Generated from frontend/content/docs/ci/travis.md by frontend/scripts/skills.mjs. Edit the page. -->

# Travis CI

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Add `VISUALCI_TOKEN` (a project token) as a repository environment variable, hidden from the build log. The CLI reads the commit from `TRAVIS_PULL_REQUEST_SHA` or `TRAVIS_COMMIT`, the branch from `TRAVIS_PULL_REQUEST_BRANCH` or `TRAVIS_BRANCH`, and the pull request from `TRAVIS_PULL_REQUEST`.

```yaml
language: node_js
dist: noble # a fixed Ubuntu release (24.04)
node_js: lts/*
git:
  depth: false
install:
  - npm ci
  - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
  - echo "<sha256>  visualci.tar.gz" | sha256sum -c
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

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/travis.md. All of VisualCI's documentation: https://visualci.com/llms.txt
