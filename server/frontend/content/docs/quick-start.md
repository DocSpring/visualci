---
title: Quick start
description: Install the GitHub App, which makes your projects, then the visualci CLI, and send your first build from CI.
skill: visualci
skill_description: Sets up VisualCI, visual regression and snapshot review for PDFs, screenshots, images, JSON, HTML and text: installs the GitHub App (which makes a project per repository) and the CLI, creates a CI token, sends the first build, and picks the visualci-* skill for the user's CI provider and test tools. Use when the user mentions VisualCI, wants visual regression testing, screenshot or PDF comparison, or snapshot changes that wait for review instead of failing CI. Not for a specific CI provider or test tool once VisualCI is set up: use that skill.
---

To see what a review looks like first, open the [demo build](https://app.visualci.com/visualci/demo): no sign-in needed.

## 1. Install the GitHub App

Sign in at [app.visualci.com](https://app.visualci.com) with GitHub, then choose **Install on GitHub** in the setup steps and pick the repositories to test. VisualCI makes a project for each repository you can maintain (an admin or maintainer on GitHub), linked to it, so its pull requests get a VisualCI check. Installed on your own account, the projects go into your personal organization; installed on a GitHub organization, into a VisualCI organization named after it, which your teammates join from their permission on the repositories when they sign in. See [Members and access](/docs/reference/access/).

Repositories you can't maintain are listed with the reason: ask an admin of the repository to set it up. Already installed the App? The setup steps offer that installation: choose **Set it up**.

Then create a project token on the project's **Tokens** tab (the **Add VisualCI to CI** step does it for you). Project tokens start with `vci_`.

Not on GitHub? Create a project by hand from the organization's page, or let a coding agent do it over MCP with `create_project` and `create_project_token`. See [Coding agents](/docs/agents/).

## 2. Install the CLI

On Linux (x86_64 or arm64) or macOS:

```sh
curl -fsSL https://visualci.com/install.sh | sh
```

It installs to `/usr/local/bin`, or to `$VISUALCI_INSTALL_DIR`, and checks the download's SHA-256. In CI, pin the version with `VISUALCI_VERSION=0.2.12`, so a new release never changes a build by surprise. It downloads the latest [GitHub release](https://github.com/DocSpring/visualci/releases) for Linux (x86_64 and arm64) or macOS. Anywhere else with Rust, build it from source:

```sh
cargo install --git https://github.com/DocSpring/visualci visualci-cli
```

## 3. Send a build

Set `VISUALCI_TOKEN` to the project token in your CI provider's secrets. Then, in the CI job:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
# run your tests, then:
visualci upload spec/artifacts               # PDFs, screenshots, .json, .html and .txt files
visualci upload --from auto src tests        # snapshot files from Jest, Vitest, insta, syrupy or rspec-snapshot
visualci build finalize
```

Snapshot names come from file paths. `visualci build create` reads the commit, branch and pull request from your CI provider's environment, or from git. See [Other CI providers](/docs/ci/other/) for the variables.

## 4. Review the changes

The first build on your default branch has nothing to compare against, so it's approved automatically and becomes the baseline. After that, each build is compared with the approved build of its nearest ancestor commit, or the default branch's latest approved build. Nothing else becomes a baseline without a review: a pull request's first build, with nothing on the default branch to compare against, waits for review like any change.

When something changed, the CI job still passes and the GitHub check stays pending. Your agent reads the changes with `get_build` and `get_snapshot`, then approves them with `review`, or fixes the code and pushes again. Approved snapshots become the baseline for later builds on that branch, and reach the default branch when the pull request merges (squash merges too). Other branches never compare with them before then.

Two things make that loop hold: [require the VisualCI check](/docs/agents/#make-the-check-block-merges), so a pull request can't merge before its review, and [add a VisualCI section to AGENTS.md](/docs/agents/#add-a-visualci-section-to-agents-md), so every agent working in the repository reviews its own builds.

## Next

- [Set up your CI provider](/docs/ci/github-actions/)
- [Connect your coding agent](/docs/agents/)
- [Send your snapshot tests](/docs/snapshots/jest/)
- [Keep settings in visualci.yml](/docs/reference/config/)
- [Install the agent skills](/docs/skills/)
