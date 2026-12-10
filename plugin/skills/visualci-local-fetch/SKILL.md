---
name: visualci-local-fetch
description: "Reviews the results of a CI run's visualci verify on the developer's machine - visualci fetch downloads the run's visualci-results artifacts from GitHub Actions or CircleCI, and visualci review compares the run's new files with this checkout's references and approves them into git. Covers tokens, --run, --suite, the fork question and --trust-fork, --any-commit, --fresh and what approving stages. Use when Local VisualCI failed in CI and the user wants to see or approve the changes without running the tests again. Not for the hosted service's builds."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/local/fetch.md
---

<!-- Generated from frontend/content/docs/local/fetch.md by frontend/scripts/skills.mjs. Edit the page. -->

# Review a CI run's results

When `visualci verify` finds changes in CI, you don't need to run the tests again on your machine to see them. `visualci fetch` downloads the run's results, and `visualci review` shows them in your browser, where approving a change writes the new file over its reference.

```sh
visualci fetch
visualci review
```

## Fetch a run's results

`visualci fetch` finds the newest GitHub Actions or CircleCI run for the commit you have checked out, and downloads the results `visualci verify` wrote there into your results folder (`.visualci` by default):

```console
$ visualci fetch
visualci fetch: 2 snapshots from https://github.com/acme/my-app/actions/runs/12345678 (2 waiting for approval), in .visualci.
  The run: pull_request on fix-invoice-total.
```

To fetch another run, give its link with `--run`: a GitHub Actions run, or a CircleCI pipeline, workflow or job. Fetching replaces whatever was in the results folder.

The run has to upload the results folder as an artifact whose name starts with `visualci-results`. A run with several suites names each one `visualci-results-<suite>`, as the [GitHub Action](https://visualci.com/docs/local/github-actions.md) does with its `name` input; `--suite` fetches one of them. Without it, fetch merges every `visualci-results*` artifact of the run, as the shards of one suite.

Writing the upload step yourself? On GitHub Actions, `actions/upload-artifact` skips the hidden `.visualci` folder unless you set `include-hidden-files: true`. On CircleCI, `store_artifacts` needs a `destination` starting with `visualci-results`.

## Sign in to your CI

Fetch downloads with a token from your environment or from your CI's own command-line tool:

| CI | Token |
| --- | --- |
| GitHub Actions | `GITHUB_TOKEN` or `GH_TOKEN`, else the token `gh auth login` saved |
| GitHub Enterprise Server | `GH_HOST` set to the server, with `GH_ENTERPRISE_TOKEN`, else `gh auth login --hostname <server>` |
| CircleCI | `CIRCLE_TOKEN` or `CIRCLECI_TOKEN`, else the token `circleci setup` saved |

Fetch sends these tokens only to github.com, or to the GitHub Enterprise server `GH_HOST` names, never to a server that only a `--run` link names.

## Review on your own machine

[`visualci review`](https://visualci.com/docs/local/review.md) opens the run's changes in your browser:

```console
$ visualci review
visualci: reviewing the new files of CI's run https://github.com/acme/my-app/actions/runs/12345678 (commit 0200e861fb1a), compared here with this checkout's references; `--fresh` compares the tests' files here instead
Review 2 of 2 snapshots: http://127.0.0.1:4417/#t=…
Press Ctrl-C to stop.
```

Review takes only the new files from the run and compares each one with your checkout's reference again, so a run can't hide a change or make it look smaller.

Each file has to match the hash `visualci verify` recorded for it, be at most 64 MiB, and an image at most 16,384 pixels a side and 80 megapixels. A file that doesn't pass these checks isn't reviewed, and review says which one. Results written by an older CLI don't record what review needs: update visualci in CI.

A whole run may have at most 200 PDFs to draw and take at most 20 minutes to compare.

## What approving does

Approving a change writes the new file over its reference and stages it in git. Review checks the file against the run's hash again as it writes, so a file changed in the results folder after the comparison is refused, not approved. When you stop review, it says what it staged:

```console
Approved 2 snapshots: their references are updated and staged. Commit them with your change.
$ git status --short
M  references/home.png
M  references/invoice.pdf
```

Commit them with your change, and the next CI run passes.

A snapshot the run no longer writes shows as removed, but only when its reference exists in your checkout. Approving a removed snapshot deletes its reference. Approving everything at once leaves removed snapshots alone: approve each one on its own.

## A checkout at another commit

Review compares the run's files with the references in your checkout, so it expects your checkout to be at the commit the run built. When it isn't, review stops:

```console
$ visualci review
visualci: this checkout is at 83302ddea7ad, but the run built 0200e861fb1a: check it out (`git checkout 0200e861fb1afd1fead8eec3bb6503173d5b6514`), compare here instead with `--fresh`, or pass `--any-commit` to review the run's files against these references
```

Check out the run's commit, or pass `--any-commit` to review the run's files against the references you have. The page and the terminal then say that the checkout isn't at the run's commit:

```console
visualci: warning: this checkout is at 83302ddea7ad, not 0200e861fb1a
```

## Pull requests from forks

A run on a pull request from a fork built files that anyone may have made. Review draws a run's PDFs on your machine, so before it draws the PDFs of a run that may be from a fork, a person decides. In a terminal, review asks:

```console
$ visualci review
This run may be from a fork's pull request. Draw its 1 new document on this machine? [y/N]
```

Anywhere else, such as a script or a coding agent, it refuses:

```console
visualci: this run may be from a fork's pull request, so its 1 new document wasn't drawn here: anyone may have made it. A person must decide to draw it on this machine: run this in a terminal and answer its question, or have that person pass `--trust-fork` themselves
```

Answering no stops review:

```console
visualci: you answered no, so the run's 1 new document wasn't drawn and there's nothing to review
```

`--trust-fork` draws them without asking. Pass it only when you've decided to.

A run counts as one from a fork unless fetch could tell that it ran in the repository's own branches: GitHub says the pull request's repository is the run's own, or CircleCI names the pipeline's repository and the one it built, and they're the same. Fetch says so when it downloads one:

```console
  The run: pull_request on fix-invoice-total, from a fork.
```

Review then marks the page with "May be from a fork's pull request" and prints a warning: look at every change before you approve it. MuPDF draws its PDFs no larger than their pages and in small bands, to limit what a crafted PDF can make your machine do. With a renderer other than MuPDF, review refuses a fork's PDFs unless you pass `--trust-fork`.

## Compare the tests' files instead

`--fresh` leaves the fetched run aside and compares the files your own test run wrote, as `visualci verify` does. The next `visualci verify` deletes the fetched run.

## Share a run as a page

[`visualci report`](https://visualci.com/docs/local/report.md) writes a fetched run as one HTML file anyone can open, with the same comparison review makes. It takes `--any-commit` and `--trust-fork` too.

## Flags

`visualci fetch`:

| Flag | What it does |
| --- | --- |
| `--run <link>` | Fetch this GitHub Actions run, or CircleCI pipeline, workflow or job. Default: the newest run for your checkout's commit. |
| `--suite <suite>` | Fetch only the `visualci-results-<suite>` artifact. Default: every `visualci-results*` artifact, merged. |

`visualci review`, for a fetched run:

| Flag | What it does |
| --- | --- |
| `--any-commit` | Review the run's files when your checkout isn't at the run's commit, against the references you have. |
| `--trust-fork` | Draw the PDFs of a run that may be from a fork without asking. |
| `--fresh` | Compare the files your tests wrote here instead of the fetched run. |
| `--port <port>` | The port on 127.0.0.1, 4417 by default. Another is chosen when it's taken; 0 picks any. |

This skill is the page https://visualci.com/docs/local/fetch.md. All of VisualCI's documentation: https://visualci.com/llms.txt
