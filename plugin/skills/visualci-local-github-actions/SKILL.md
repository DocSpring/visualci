---
name: visualci-local-github-actions
description: "Sets up Local VisualCI in GitHub Actions with VisualCI's action in local mode (mode local) - visualci verify in the runner, the visualci-results artifact and its HTML report, the pull request comment and its images on the visualci-images branch, and a workflow_run workflow for pull requests from forks. Use when the user keeps references in git and wants visual checks or pull request comments in GitHub Actions without a VisualCI account. Not for the hosted service's builds (see visualci-github-actions)."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/local/github-actions.md
---

<!-- Generated from frontend/content/docs/local/github-actions.md by frontend/scripts/skills.mjs. Edit the page. -->

# Local VisualCI in GitHub Actions

VisualCI's action with `mode: local` runs [`visualci verify`](https://visualci.com/docs/local.md#visualci-verify) in the runner after your tests. It needs no VisualCI token. It:

- uploads the results folder and its [HTML report](https://visualci.com/docs/local/report.md) as the `visualci-results-<name>` artifact;
- comments on the pull request with what changed, as VisualCI's hosted comment does, with its images;
- fails the step when a snapshot changed, was added or was removed.

```yaml
name: Visual
on:
  pull_request:
  push:
    branches: [main]
permissions:
  contents: read
jobs:
  visual:
    runs-on: ubuntu-24.04
    permissions:
      contents: write # the comment's images, on the visualci-images branch
      pull-requests: write # the comment
    steps:
      - uses: actions/checkout@v7
        with:
          persist-credentials: false # the tests run with a token that can push
      # Your test command: whatever writes the screenshots and PDFs visualci.yml maps
      - run: npm ci && npx playwright install --with-deps chromium && npx playwright test
      - uses: DocSpring/visualci-action@v1
        with:
          mode: local
```

The `run` step is an example for Playwright with npm: put your own test command there (`bundle exec rspec`, `pytest`, `cargo test`), after whatever installs your tools. VisualCI's step only needs the files the tests wrote and visualci.yml.

Tests that compare with Playwright's `toHaveScreenshot` fail on any difference, so the job would stop before VisualCI's step. Run them with `npx playwright test --update-snapshots=changed`: Playwright rewrites the references, and VisualCI decides what changed (the [in-place mapping](https://visualci.com/docs/local.md#mappings)).

Pin the runner that takes the screenshots to an Ubuntu release (`ubuntu-24.04`), not `ubuntu-latest`: the fonts a browser draws with come with the OS, so a new release changes every screenshot.

## The comment

![Local VisualCI's comment on a pull request for run #28: the changed button boxed on the home page with a before and after close-up, the added sign-up page, and how to approve](https://visualci.com/docs/local/comment.png)

Its first line names the project, links the run that compared (`run #12`, the workflow's run number) and counts what changed, then says `waiting for approval` while there are changes, until a push with approved references compares clean. Nothing goes to VisualCI: the run is the workflow's own, with no VisualCI build or account behind it.

The comment shows each changed page with the changed area boxed, a close-up, and links to the full before and after images, then the added and removed snapshots. It links the run, where the artifact holds the results and the report. Each push to the pull request edits the same comment. A pull request where nothing changed gets no comment, unless it already has one to update.

The images go on a `visualci-images` branch, one folder per pull request, and the comment links them by the repository's own URLs, so they work in private repositories for anyone who can read the repository. The branch is one commit, replaced on each push: it holds only what open pull requests show and never grows. Closed pull requests' folders are dropped.

To comment as yourself or a bot account, pass a fine-grained token with Contents and Pull requests write access as `github-token`. The action edits only comments its own user wrote.

## Pull requests from forks

A fork's comment shows what the fork's run reported, so it's not a sign the change is safe or passed: anyone who opens a pull request controls that run. Your review, and checks that run in your repository, decide what merges.

GitHub gives a fork's pull request a read-only token, so its run can upload the results but not comment. The action notes that and uploads them. A second workflow, which runs in your repository with write access after the first, fetches the results and comments:

```yaml
name: Visual comment
on:
  workflow_run:
    workflows: [Visual]
    types: [completed]
permissions:
  contents: read
jobs:
  comment:
    if: github.event.workflow_run.event == 'pull_request' && github.event.workflow_run.head_repository.full_name != github.repository
    runs-on: ubuntu-24.04
    permissions:
      actions: read
      contents: write
      pull-requests: write
    steps:
      - uses: actions/checkout@v7
        with:
          persist-credentials: false
      - uses: DocSpring/visualci-action@v1
        with:
          mode: local
```

Keep it a job of its own, with only the permissions above, and check out only your repository's own commit, as here: never the pull request's head, and never run anything from it.

The action doesn't run the fork's code either: [`visualci fetch`](https://visualci.com/docs/local/fetch.md) downloads the artifact and checks every path in it against your repository's visualci.yml before anything is written, and the comment is built from those results, with every image decoded and drawn again. A run that stopped before VisualCI's step (its tests crashed) uploaded nothing, so the workflow notes that and passes.

## Inputs

| Input | What it does |
| --- | --- |
| `mode` | `local` compares in the runner. Default `hosted`, which sends the snapshots to VisualCI. |
| `name` | The suite's name, when a repository has more than one: each gets its own artifact and comment. Default `default`. |
| `working-directory` | The folder with visualci.yml. Default `.`. |
| `results` | visualci.yml's `local.results`, relative to `working-directory`. Default `.visualci`: when visualci.yml sets `local.results`, set this to the same folder. |
| `against` | The commit mappings with `against: git` compare with. Default `HEAD`. |
| `comment` | Comment on the pull request. Default `true`. |
| `fail` | Fail the step when a snapshot changed, was added or was removed. Default `true`. |
| `github-token` | The token that comments and pushes the images. Default the workflow's token. |

## Approving what CI found

When the step fails, approve the changes on your machine, then push the new references. With the pull request's branch checked out:

```sh
visualci fetch
visualci review
```

[`visualci fetch`](https://visualci.com/docs/local/fetch.md) finds the newest run for the commit you have checked out and downloads its results (`visualci fetch --run <the run's link>` fetches a particular run), and [`visualci review`](https://visualci.com/docs/local/review.md) shows CI's new files beside your references: approving writes them over the references and stages them. Or run the tests locally and use `visualci verify --update`.

For a fork's pull request, check out its branch first (`gh pr checkout <number>`), then fetch, review and commit as above. Push the commit to the fork's branch when its author allowed edits by maintainers, or ask the author to run the tests and `visualci verify --update` themselves.

This skill is the page https://visualci.com/docs/local/github-actions.md. All of VisualCI's documentation: https://visualci.com/llms.txt
