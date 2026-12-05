---
name: visualci-teamcity
description: "Sets up VisualCI in TeamCity: the token as a password parameter, the commit, branch and pull request from TeamCity's parameters, installing the CLI, creating the build, uploading snapshots and finalizing. Use when the user wants visual or snapshot review in TeamCity, or a project has a .teamcity/ directory and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/teamcity.md
---

<!-- Generated from frontend/content/docs/ci/teamcity.md by frontend/scripts/skills.mjs. Edit the page. -->

# TeamCity

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

The CLI doesn't read TeamCity's parameters by itself: pass them as environment variables. Add a password parameter `env.VISUALCI_TOKEN` with a project token, and these to the build configuration:

| Parameter | Value |
| --- | --- |
| `env.VISUALCI_COMMIT` | `%build.vcs.number%` |
| `env.VISUALCI_BRANCH` | `%teamcity.build.branch%` |
| `env.VISUALCI_PR` | `%teamcity.pullRequest.number%` (with the Pull Requests build feature) |

Then a command-line step:

```sh
curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
echo "<sha256>  visualci.tar.gz" | sha256sum -c
mkdir -p "$PWD/bin" && tar xzf visualci.tar.gz --strip-components=1 -C "$PWD/bin" visualci-x86_64-unknown-linux-musl/visualci
export PATH="$PWD/bin:$PATH"
export VISUALCI_BUILD_ID=$(visualci build create)
npm test -- -u   # write snapshots instead of failing; see the snapshot guides
visualci upload --from auto src tests
visualci build finalize
```

Without the Pull Requests build feature, set `env.VISUALCI_PR` to `false`.

See [Other CI providers](https://visualci.com/docs/ci/other.md) for the environment variables and how shards work.

This skill is the page https://visualci.com/docs/ci/teamcity.md. All of VisualCI's documentation: https://visualci.com/llms.txt
