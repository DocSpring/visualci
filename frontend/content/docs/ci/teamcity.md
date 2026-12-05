---
title: TeamCity
description: Send VisualCI builds from TeamCity, passing the commit, branch and pull request from TeamCity's parameters.
skill: visualci-teamcity
skill_description: Sets up VisualCI in TeamCity: the token as a password parameter, the commit, branch and pull request from TeamCity's parameters, installing the CLI, creating the build, uploading snapshots and finalizing. Use when the user wants visual or snapshot review in TeamCity, or a project has a .teamcity/ directory and VisualCI. Not for other CI providers, or for writing the tests themselves.
---

The CLI doesn't read TeamCity's parameters by itself: pass them as environment variables. Add a password parameter `env.VISUALCI_TOKEN` with a project token, and these to the build configuration:

| Parameter | Value |
| --- | --- |
| `env.VISUALCI_COMMIT` | `%build.vcs.number%` |
| `env.VISUALCI_BRANCH` | `%teamcity.build.branch%` |
| `env.VISUALCI_PR` | `%teamcity.pullRequest.number%` (with the Pull Requests build feature) |

Then a command-line step:

```sh
curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/v{{cli_version}}/visualci-x86_64-unknown-linux-musl.tar.gz
echo "{{cli_sha256}}  visualci.tar.gz" | sha256sum -c
mkdir -p "$PWD/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$PWD/bin" visualci-x86_64-unknown-linux-musl/visualci
export PATH="$PWD/bin:$PATH"
export VISUALCI_BUILD_ID=$(visualci build create)
npm test -- -u   # write snapshots instead of failing; see the snapshot guides
visualci upload --from auto src tests
visualci build finalize
```

Without the Pull Requests build feature, set `env.VISUALCI_PR` to `false`.

See [Other CI providers](/docs/ci/other/) for the environment variables and how shards work.
