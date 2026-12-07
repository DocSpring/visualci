---
title: Publish from your laptop
description: Feed a public gallery with screenshots you take anywhere, a laptop, a design tool or a native app's export, and push them with one CLI command, without CI or even a git repository.
---

A gallery doesn't need a CI run. If you take your screenshots on your own machine (a Playwright script, a native app's screenshot export, a design tool's export), push the folder with `visualci publish`. The push is a build like any other, in the project's builds list: review it, approve it, and the gallery serves the new screenshots. This page goes from no account to screenshots on your site.

## 1. Make a project

Sign in at [app.visualci.com](https://app.visualci.com). If your code is on GitHub, install the GitHub App and pick the repository: it becomes a project. Otherwise, choose **Create a project by hand** on your organization's page. A new project opens on its **Tokens** tab: create a project token there (it starts with `vci_`) and keep it for step 4.

## 2. Name the files

Each file's path in the folder, without its extension, is its screenshot's name, so name them by the gallery's [naming rules](/docs/gallery/options/#naming-screenshots):

```text
screenshots/
  billing/1440-light.png
  billing/1440-dark.png
  billing/390-light.png
  billing/390-dark.png
```

## 3. Say which environment the gallery shows

VisualCI keeps a set of screenshots per environment, because the same screen drawn on two machines differs in its pixels. Name yours in `visualci.yml`, with the gallery's groups:

<!-- example: crates/visualci-cli/examples/gallery-laptop/visualci.yml -->
```yaml
gallery:
  environment: laptop
  groups:
    - name: App
      include: ["billing/**", "settings/**"]
```

`environment` is lowercase letters, digits and dashes. Without it, a gallery shows `ci`, the environment CI runs send. Put `visualci.yml` in the folder you'll run the CLI from, or any folder above it.

## 4. Push

[Install the CLI](/docs/quick-start/#doing-it-yourself) and set `VISUALCI_TOKEN` to the project token (or sign in with `visualci login` and pass `--project <org>/<project>`). Then:

```sh
visualci publish screenshots
```

`publish` sends everything in the folder as one full build: a screenshot you no longer send shows as removed. It runs in the gallery's environment from `visualci.yml` (`--environment <name>` to choose another), as a suite of its own called `gallery` (`--name` to change it), so it never mixes with your CI builds.

Inside a git repository it takes the commit and branch from git, so run it from your checkout of the default branch: a push from another branch is a build like any other, but the gallery only serves the default branch's. Outside a git repository there's nothing to ask: the build goes to the project's default branch, under a commit made from the files' contents, so sending the same files twice is the same commit. `VISUALCI_BRANCH` and `VISUALCI_COMMIT` override both.

It waits for the result and prints the build's link. The first push on the default branch has nothing to compare against, so it's approved as it is and published at once. After that, a push that changes something waits for review: approve it on the build's page, or let your coding agent review it over MCP. Once it's approved, the gallery serves the new screenshots.

It doesn't wait for the review itself, whatever the project's `ci_mode`, and it posts no GitHub check: the commit may never have been pushed. A screenshot that CI's suite also publishes is served from whichever suite built it last.

`publish` exits 0 when the build completed, changed or not, 1 when it failed, 2 on an error (no `gallery` section in visualci.yml, nothing in the folder, a refused request), 3 when the result didn't come in time and 4 when the organization is out of credits.

## 5. Turn the gallery on

A new project's gallery is off, so nothing is public yet. Someone with admin rights switches it on in the project's **Settings** tab ([Choose what's public](/docs/gallery/#choose-whats-public)). Then open the manifest, `https://app.visualci.com/g/<org>/<project>/gallery.json`: it lists each published screenshot with its stable URL. Any of those URLs works in an `<img>` tag as it is.

## 6. Show it on your site

For a screenshots page, with a tab per group, light and dark, desktop and phone, pick the [library for your site's stack](/docs/gallery/#show-it-on-your-site). For one picture in a page or a README, see [One screenshot](/docs/gallery/screenshot/). From then on, each approved push changes what your site shows, with no images in your site's repository.

## From an agent, without the CLI

An agent with VisualCI's MCP server can do the same with `create_build` (`environment` set to the gallery's, `name: gallery`, `mode: ci`, on the default branch, and `config` with the `gallery` section, since the groups come from it), `upload_snapshots` with the images as base64, and `finalize_build`.
