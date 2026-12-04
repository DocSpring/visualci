---
name: visualci-travis
description: "Sets up VisualCI in Travis CI (.travis.yml): the token as a repository variable, installing the CLI, creating the build, uploading snapshots and finalizing. Use when the user wants visual or snapshot review in Travis CI, or a project has .travis.yml and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/travis.md
---

<!-- Generated from frontend/content/docs/ci/travis.md by frontend/scripts/skills.mjs. Edit the page. -->

# Travis CI

Replace x.y.z below with the newest release of the VisualCI CLI: https://github.com/DocSpring/visualci/releases/latest

Add `VISUALCI_TOKEN` (a project token) as a repository environment variable, hidden from the build log. The CLI reads the commit from `TRAVIS_PULL_REQUEST_SHA` or `TRAVIS_COMMIT`, the branch from `TRAVIS_PULL_REQUEST_BRANCH` or `TRAVIS_BRANCH`, and the pull request from `TRAVIS_PULL_REQUEST`.

```yaml
language: node_js
node_js: lts/*
git:
  depth: false
install:
  - npm ci
  - curl -fsSL https://visualci.com/install.sh | VISUALCI_VERSION=x.y.z VISUALCI_INSTALL_DIR="$HOME/bin" sh
script:
  - export PATH="$HOME/bin:$PATH"
  - export VISUALCI_BUILD_ID=$(visualci build create)
  - npm test -- -u # write snapshots instead of failing; see the snapshot guides
  - visualci upload --from auto src tests
  - visualci build finalize
```

`git: depth: false` gives VisualCI the commit's history, so a branch compares with the build it started from.

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/travis.md. All of VisualCI's documentation: https://visualci.com/llms.txt
