---
name: visualci-local
description: "Sets up and runs Local VisualCI, which compares the screenshots and PDFs tests write with references committed to the repository, with no VisualCI account - visualci init, visualci.yml's local.snapshots, visualci verify and its exit statuses, --update, variants. Use when the user keeps reference images or PDFs in git (Playwright's toHaveScreenshot snapshots, approval tests, a screenshots folder), wants visual checks without a hosted service, or runs visualci verify. Not for the hosted service's builds and baselines."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/local.md
---

<!-- Generated from frontend/content/docs/local.md by frontend/scripts/skills.mjs. Edit the page. -->

# Local VisualCI

Local VisualCI compares the screenshots and PDFs your tests write with references your repository commits. It runs in the `visualci` CLI, on your machine and in CI. You don't need an account, and nothing is uploaded: the references live in git, next to the tests, and approving a change is a commit.

It uses VisualCI's own comparison: the same thresholds, anti-aliasing handling and masks as the hosted service, read from the same [visualci.yml](https://visualci.com/docs/reference/config.md). PDFs are drawn with your installed MuPDF.

1. Install the CLI: `curl -fsSL https://visualci.com/install.sh | sh`. It installs `visualci` in `/usr/local/bin`, and says which version it replaces if one is there. If you can't write there without sudo, install it in your home folder instead with `curl -fsSL https://visualci.com/install.sh | VISUALCI_INSTALL_DIR=$HOME/.local/bin sh`, and put `$HOME/.local/bin` on your `PATH`. More ways are in the [CLI reference](https://visualci.com/docs/reference/cli.md).
2. Run your tests, then `visualci init` in your repository. It finds where your tests write files and where their references are, and writes visualci.yml. Commit visualci.yml with your references: `visualci verify` reads it in CI too.
3. Change something, run your tests again, then `visualci verify`.
4. Look at what changed with [`visualci review`](https://visualci.com/docs/local/review.md), or have an agent do it with [`visualci mcp --local`](https://visualci.com/docs/local/agents.md).
5. In CI, add the [GitHub Action in local mode](https://visualci.com/docs/local/github-actions.md): it comments on each pull request with what changed.

## visualci init

`visualci init` looks at every image and PDF in the repository, whether git tracks it, and the files that name test tools (`package.json`, `playwright.config.ts`, `Cargo.toml`, `composer.json`, `Gemfile`). It proposes one mapping for each place a test tool keeps references, then for folders of new files that mirror committed ones, then for folders of new files with no references yet. It writes them to visualci.yml's `local.snapshots` and changes nothing else.

In a repository whose Playwright tests save screenshots into `screenshots/`, with references committed in `references/`:

```console
$ visualci init
Found:
  screenshots/: 2 references, 3 new files
    References committed in references/

Wrote local.snapshots to visualci.yml. Next: run your tests, then `visualci verify`.
```

```yaml
# Local VisualCI: where your tests write screenshots and PDFs, and their references
local:
  snapshots:
    # screenshots/
    - new: "screenshots/{path}"
      reference: "references/{path}"
      complete: true
```

Each mapping has a comment saying what it found. Commit visualci.yml: CI's `visualci verify` and `visualci fetch` read it.

`visualci init --print` prints the mappings without writing anything. Run your tests once first, so there are new files for it to find.

## Mappings

Each mapping in `local.snapshots` says where new files come from and where each one's reference is. There are three kinds.

**Two folders.** The tests write into one folder and the references live in another, with the same names:

```yaml
local:
  snapshots:
    - new: screenshots/{path}
      reference: references/{path}
      complete: true
```

`{path}` is the file's path below the folder. `complete: true` says the tests write every file on every run, so a reference with no new file was removed. Leave it out for tools that write a file only when something differs.

**Beside the reference.** Approval-test tools write the new file next to the committed one:

```yaml
    - new: "**/{name}.received.{ext}"
      reference: "{dir}/{name}.verified.{ext}"
```

**In place, against git.** Tools such as Playwright's `toHaveScreenshot` rewrite the committed file when run with their update flag. Run them with it (`npx playwright test --update-snapshots=changed`): a plain run fails on any difference before VisualCI sees it, while with the flag Playwright rewrites the references and Local VisualCI decides what changed. It compares the working tree with a commit:

```yaml
    - references: "tests/**/*-snapshots/**/*.png"
      against: git
```

`visualci verify --against <commit>` picks the commit. Default `HEAD`.

`local.results` is where verify writes what it found, relative to visualci.yml. Default `.visualci`, which ignores itself in git.

Patterns and templates can't leave the repository, and verify never reads or writes through a symbolic link.

## visualci verify

`visualci verify` compares each new file with its reference and prints what it found:

```console
$ visualci verify
visualci verify: 3 snapshots, 2 changed, 1 added
  changed  references/card (5,216 pixels, 2.04%)
  changed  references/home (1,013 pixels, 0.40%)
  added    references/pricing

Look at them with `visualci review`, which approves each one, or make them all the references with `visualci verify --update`. The results are in .visualci.
```

| Exit status | Meaning |
| --- | --- |
| 0 | Everything matches. |
| 1 | Something changed, was added or was removed. |
| 2 | An error: no visualci.yml, a mapping that doesn't parse, a file it can't read. |

Images are compared pixel by pixel, under the threshold for their name in visualci.yml (default 0.05 for a screenshot, with anti-aliasing ignored). PDFs are drawn page by page with MuPDF (`mutool`, from `brew install mupdf` or `sudo apt install mupdf-tools`) and the pages compared exactly. A changed page records its diff in the results folder.

`visualci verify --update` makes every changed and new file its reference, deletes the references of removed snapshots, and stages them all in git. Review the staged files, then commit them with your change. `--json` prints the results as JSON instead of the summary, and `--report html` also writes [the report](https://visualci.com/docs/local/report.md).

## Variants

Some screenshots have more than one right answer: a page that draws one way on a Mac and another on Linux. A file beside the reference named `home.v2.png` (then `home.v3.png`) is a variant. A new file that matches any variant passes, and verify says which one it matched. `visualci review` and the agent tools add a variant with one click; `--update` leaves variants as they are.

This skill is the page https://visualci.com/docs/local.md. All of VisualCI's documentation: https://visualci.com/llms.txt
