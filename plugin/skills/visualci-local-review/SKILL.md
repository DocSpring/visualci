---
name: visualci-local-review
description: "Runs visualci review, which compares the tests' screenshots and PDFs with the references committed to the repository and opens the result in the browser on 127.0.0.1 - approving writes each new file over its reference and stages it in git, rejecting leaves it for a fix, and \"Also accept this version\" adds a variant. Covers what each kind of local.snapshots mapping writes, against git, a file that changes during the review, the exit statuses and the flags. Use when the user wants to look at or approve Local VisualCI changes by hand. Not for the hosted service's builds, or for coding agents (visualci mcp --local)."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/local/review.md
---

<!-- Generated from frontend/content/docs/local/review.md by frontend/scripts/skills.mjs. Edit the page. -->

# visualci review

`visualci review` compares your tests' files with their references, as [`visualci verify`](https://visualci.com/docs/local.md) does, then opens the result in your browser. You look at each change and approve it or reject it. Approving writes the new file over its reference and stages it in git, so what's left is a commit.

```console
$ visualci review
Review 2 of 2 snapshots: http://127.0.0.1:4417/#t=…
Press Ctrl-C to stop.
```

It opens the link in your browser (`--no-open` only prints it). Review serves the page from your machine only, at 127.0.0.1, and the link carries a token the page needs: another program on your machine can't approve without it. Review uses port 4417, or another when that one's taken.

## The screens

The build page lists every snapshot, grouped as changed, added or removed. Its title is the branch and commit you're reviewing, or "Uncommitted changes on" your branch when the working tree has some. Below it, "against" says what the files were compared with: the references' folder, or a commit for a mapping that compares with git.

![visualci review's build page for a CI run fetched with visualci fetch: 1 changed, 1 added, 1 unchanged, with Approve all and Reject](https://visualci.com/docs/local/review-build.png)

Open a snapshot to see each changed page: the reference, the new file and the difference, as in the hosted app. A PDF's pages are drawn with MuPDF and compared page by page.

![A changed snapshot in visualci review: the reference and CI's new screenshot side by side, the changed region boxed and two moved blocks marked](https://visualci.com/docs/local/review-snapshot.png)

## Approve or reject

**Approve** makes the new file the reference. **Approve all** approves every snapshot waiting. When a build has both changed and new snapshots, each group has its own button too (**Approve all changed**, **Approve all added**). **Reject** marks a change you'll fix in the code.

What each one writes depends on the snapshot's mapping in visualci.yml's `local.snapshots`:

| Mapping | Approve | Reject |
| --- | --- | --- |
| Two folders, or beside the reference | Copies the new file over the reference and stages it. | Writes nothing: the new file stays where the tests wrote it. |
| In place, against git | The test tool already rewrote the reference: stages it as it is. | Puts the reference back as git has it. A new reference, which git doesn't have, is left for you. |
| A removed snapshot | Deletes the reference and its variants, and stages that. | Writes nothing. |

Rejecting a snapshot you approved earlier in the same review takes the approval back: its reference returns to what your last commit has.

After the first approval, the page says what's staged, and shows the command to commit it (`git commit -m "Update visual references"`) with a button that copies it:

![After Approve all: every snapshot approved, and the notice that 3 files in screenshots are staged, with the git commit command and its Copy button](https://visualci.com/docs/local/review-staged.png)

## Two right answers: variants

Some pages draw two right ways, such as a font that renders a little differently on a Mac and on Linux. **Also accept this version** saves the new page beside its reference as a variant (`home.v2.png`, then `home.v3.png`) and stages it. The reference stays, and a later run that draws either one passes. With an in-place mapping, the reference goes back to what git has, since the new file is now the variant. The toast that confirms it has an **Undo**.

## A file that changes during the review

Review approves the exact bytes it compared. If your tests write a file again while the page is open, approving that snapshot is refused, and the page says why:

> Changed since you looked: screenshots/home.png is no longer the file this review compared (did the tests run again?).

Stop review and start it again to compare the new file.

## When you stop

Press Ctrl-C. Review says what it staged, and lists what you rejected:

```console
Approved 1 snapshot: its reference is updated and staged. Commit it with your change.

Rejected 1 to fix:
  references/invoice
```

Then commit the staged references with your change. Review exits with:

| Exit status | Meaning |
| --- | --- |
| 0 | Nothing was rejected. |
| 1 | You rejected a snapshot. |
| 2 | An error: no visualci.yml, a mapping that doesn't parse, a file it can't read. |

## Comparing with git

A mapping with `against: git` compares the working tree with a commit, `HEAD` by default. `--against <commit>` compares with another one, such as the branch you started from:

```sh
visualci review --against main
```

## A CI run's results

When `visualci fetch` has downloaded a CI run's results, review shows those instead of comparing your tests' files: see [Review a CI run's results](https://visualci.com/docs/local/fetch.md). `--fresh` compares your tests' files here as usual.

## Flags

| Flag | What it does |
| --- | --- |
| `--against <commit>` | The commit that mappings with `against: git` compare with. Default `HEAD`. |
| `--port <port>` | The port on 127.0.0.1, 4417 by default. Another is chosen when it's taken; 0 picks any. |
| `--fresh` | Compare your tests' files here, setting aside a CI run `visualci fetch` brought. |
| `--any-commit` | Review a fetched CI run when your checkout isn't at the run's commit ([more](https://visualci.com/docs/local/fetch.md#a-checkout-at-another-commit)). |
| `--trust-fork` | Draw the PDFs of a fetched run that may be from a fork without asking ([more](https://visualci.com/docs/local/fetch.md#pull-requests-from-forks)). |

This skill is the page https://visualci.com/docs/local/review.md. All of VisualCI's documentation: https://visualci.com/llms.txt
