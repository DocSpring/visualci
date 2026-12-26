---
name: visualci-github-actions
description: "Sets up VisualCI in GitHub Actions, including Blacksmith and Depot runners, with VisualCI's action (DocSpring/visualci-action): no secret (the run's OIDC ID token, `id-token: write`), what to upload, and matrix and parallel jobs, or with the CLI directly. Use when the user wants visual or snapshot review in GitHub Actions, or a project has .github/workflows and VisualCI. Not for other CI providers, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/github-actions.md
---

<!-- Generated from frontend/content/docs/ci/github-actions.md by frontend/scripts/skills.mjs. Edit the page. -->

# GitHub Actions

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

Install the VisualCI GitHub App on the repository ([Quick start](https://visualci.com/docs/quick-start.md#1-install-the-github-app)). It
signs you in and sets up your VisualCI organization. Then add VisualCI's action to the job that runs your tests, after
them. There's no secret to add, and no project to make first: the first run makes the repository's project
([First run](#first-run)).

```yaml
name: CI
on:
  pull_request: # one build per pull request commit
  push:
    branches: [main] # and one per merge to main: the baselines
permissions:
  id-token: write # VisualCI checks each run with GitHub: no token needed
  contents: read
jobs:
  test:
    runs-on: ubuntu-24.04 # fixed release: a new ubuntu-latest changes fonts, and every screenshot with it
    steps:
      - uses: actions/checkout@v7
      - run: make test # your test command, writing snapshots instead of failing
      - uses: DocSpring/visualci-action@v1
        if: ${{ !cancelled() }} # after failed tests too, never after a cancelled run
        with:
          upload: screenshots # the folder your tests write screenshots or PDFs to
```

`upload` names what to send, one `visualci upload` per line: a folder of PNGs or PDFs, or `src --from auto` for
Jest, Vitest, insta, syrupy or rspec-snapshot files. Leave it out to send the `uploads` in
[visualci.yml](https://visualci.com/docs/reference/config.md).

Pin the runner that takes the screenshots to an Ubuntu release (`ubuntu-24.04`), not `ubuntu-latest`: the fonts and system libraries a browser draws with come with the OS, so when GitHub moves `ubuntu-latest` to a new release, every screenshot changes against its baseline. Jobs that only send or finalize a build can stay on `ubuntu-latest`.

The action is [on the GitHub Marketplace](https://github.com/marketplace/actions/visualci-visual-review). `@v1` follows each new release of the action and its CLI. To keep a new release from changing a build, pin one of [its release tags](https://github.com/DocSpring/visualci-action/tags) (`@v1.0.0`) in its place, as you would `VISUALCI_VERSION` in other CIs.

Run it on `pull_request` and on pushes to your main branch only: with `push` on every branch too, each commit to a pull request runs twice and sends two builds.

The action installs the CLI, creates the build, uploads and finalizes it. It fetches the history VisualCI needs
itself, so `actions/checkout` needs no `fetch-depth` or `ref` ([Commit, branch and pull request](#commit-branch-and-pull-request)). It downloads the CLI from its GitHub release and runs `gh attestation verify` first, so it only runs an archive DocSpring/visualci's release workflow built. It uses the runner's GitHub CLI, or in a job whose `container:` image has none, downloads the GitHub CLI release the action pins and checks its SHA-256 first. Steps in an Alpine container need `bash` and `curl` installed. `upload` takes one `visualci upload` per line, as its arguments (paths, `--from`, `--prefix`, `--platform`, `--format`); leave it out to send the `uploads` in [visualci.yml](https://visualci.com/docs/reference/config.md). It signs in with the run's ID token ([How it signs in](#how-it-signs-in)), or with a project token from `token` or from `VISUALCI_TOKEN` in the workflow's or job's `env`, which wins when it's set. With neither `id-token: write` nor a token the step fails, naming both. The exceptions are where GitHub passes no repository secrets: a fork's pull request and runs in a fork get none (a fork with VisualCI set up [signs in with its ID token](#how-it-signs-in)), and Dependabot's pull requests get only Dependabot secrets. On a public repository whose project is open source, a fork's pull request is [sent without a token](#pull-requests-from-forks). The action skips the rest with a notice; [send a private repository's fork pull requests from a second workflow](#from-a-second-workflow), and add `VISUALCI_TOKEN` to the Dependabot secrets to review Dependabot's.

| Input | What it does |
| --- | --- |
| `token` | A project token, else `VISUALCI_TOKEN` from `env`. Not needed with `id-token: write` (see above for the runs it skips). |
| `upload` | What to send, one `visualci upload` argument line per line. |
| `name` | The build's name, one per suite, each with its own GitHub check. Default `default`. |
| `wait` | Wait for the result, and fail the step when the project's CI mode says CI should fail. |
| `allow-empty` | The build may have no snapshots on purpose. |
| `finalize`, `finalize-only` | For several jobs sharing one build (below). |
| `version` | The CLI release to install (0.2.34 or later, 0.2.35 on Windows: earlier releases have no attestation). Default: the release that tag of the action came with. |

### Several jobs, one build

Every job of a workflow run that uses the same `name` joins one build. Send from each job with `finalize: false`, then finish the build in a job that needs them:

```yaml
  shots:
    runs-on: ubuntu-24.04
    strategy:
      matrix:
        browser: [chromium, webkit]
    steps:
      # ... checkout and tests ...
      - uses: DocSpring/visualci-action@v1
        with:
          finalize: false
          upload: screenshots/${{ matrix.browser }} --platform ${{ matrix.browser }}-linux
  visualci:
    needs: shots
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: DocSpring/visualci-action@v1
        with:
          finalize-only: true
```

Each job signs in with its own ID token, and all of a run's jobs with the same `name` get the same build.

## How it signs in

With `permissions: id-token: write`, a job can ask GitHub for an OIDC ID token: a short-lived token, signed by GitHub,
that names the repository, the run, the event, the branch and the commit. With no project token set, the action asks
for one whose audience is VisualCI's API (`https://api.visualci.com`, or `VISUALCI_API_URL` for a self-hosted
install) and sends it to VisualCI. VisualCI checks:

- the signature, with GitHub's published keys, the issuer (`https://token.actions.githubusercontent.com`), the
  audience, and that the token is current and at most 15 minutes old;
- that the repository, by GitHub's repository id (which renames keep), is linked to a project, and that the project's
  VisualCI GitHub App installation can see it with the owner the token names;
- that the run's event is `push`, `pull_request`, `merge_group`, `workflow_dispatch` or `schedule`, which only people
  who can write to the repository (or GitHub itself) start. Every other event is refused: anyone can start an
  `issue_comment`, `issues` or `watch` run by commenting or starring;
- that the build is the run's own: its commit and branch, and on a pull request, its number and the head commit the
  run was made for, from the repository itself, not a fork.

Any workflow in the linked repository with `id-token: write` and one of those events can send builds to the project:
linking a repository to a project trusts the workflows its writers add.

### First run

When no project is linked to the repository yet, a run that passes the other checks makes one. The GitHub App's
installation on the repository's owner must be set up for one VisualCI organization and must see the repository. The
project goes in that organization, made as the repository picker makes one, with the organization's defaults. It's
linked as an admin there who maintains the repository on GitHub and has signed in to VisualCI. A fork's pull request
never makes one.

When any of that doesn't hold, the run is refused with what to do next and a link to the repository picker. The
installation may not be set up for an organization yet, several organizations may use it, or no admin who maintains
the repository has signed in. If GitHub's installation can't see the repository, add it to the App's repositories on
GitHub.

Then it makes the run's build, billed to the project's organization as any build is, and gives the job a token for
that build alone, good for six hours, to upload to and finalize it. That token can't approve changes, read other
builds or change settings. A run attempt makes at most 20 builds, one per `name`.

A fork's pull request gets no ID token in its `pull_request` run, so it never signs in this way: it uses the
[fork path](#pull-requests-from-forks) on a public open-source project, or a [second workflow](#from-a-second-workflow).

A repository that GitHub still lists as a fork, such as a project that took over from its original, signs in this way
like any other, and its contributors' pull requests take the fork path. In someone's own fork, where no project is
linked and none can be made, the action skips with a notice instead of failing.

A project token still works everywhere, and wins when it's set. You need one for events outside the list above
(`pull_request_target` and `workflow_run` run with your secrets for events a fork can start), in other CI providers,
on GitHub Enterprise Cloud with a custom OIDC issuer (not supported yet), and for the
[CLI directly](#with-the-cli-directly) outside the action, unless you pass `--token-file` as shown there.

To add one, create it on the project's **Tokens** tab, add it as the Actions secret
`VISUALCI_TOKEN` (`gh secret set VISUALCI_TOKEN`), and pass `token: ${{ secrets.VISUALCI_TOKEN }}` to the action.

## Pull requests from forks

A fork's pull request runs without the repository's secrets, so it has no VisualCI token.

On a public GitHub repository whose project is [open source](https://visualci.com/docs/reference/credits.md#open-source-projects), the
action sends it anyway, with nothing to set up. VisualCI asks GitHub (through the VisualCI GitHub App installed on the
repository) whether the run is a fork's pull request on that repository, still running, on the pull request's latest
commit.

If so, the action proves the request comes from the run itself: it uploads a small artifact VisualCI names (kept one
day), which only the run can do. Then VisualCI makes the build and gives the run a token for that build alone, good
for six hours, to upload and finalize it. The build uses the base branch's newest visualci.yml (or the project's
settings when the base branch has none yet), never the fork's, and says so.

A fork's build never passes by itself: someone with review rights approves it, even when nothing changed, since its
images come from code nobody has reviewed. It comes from one job (a suite split across jobs, a matrix or `finalize:
false`, is skipped with a notice), its suite must be one the base branch has, its baseline comes from the base branch,
and it spends only part of the open source pool. Builds from forks are limited per pull request and per organization.

### From a second workflow

On a private repository, or a project that isn't open source, split the work in two: the pull request's workflow runs
the tests and saves the snapshots as an artifact, and a `workflow_run` workflow, which has the secrets, sends them.

```yaml
# .github/workflows/test.yml: runs the fork's code, with no secrets
on: pull_request
jobs:
  test:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - run: npm test -- -u
      - uses: actions/upload-artifact@v4
        with:
          name: visualci
          path: screenshots
```

```yaml
# .github/workflows/visualci.yml: sends the snapshots, never runs the fork's code
on:
  workflow_run:
    workflows: [test]
    types: [completed]
permissions:
  actions: read # download the artifact
  pull-requests: read # find the pull request
  contents: read
jobs:
  visualci:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7 # your default branch: the fork's commits are only fetched
      - uses: DocSpring/visualci-action@v1
        with:
          token: ${{ secrets.VISUALCI_TOKEN }}
          artifact: visualci
          upload: . --platform chromium-linux
```

The action builds for the pull request's commit, not the `workflow_run` commit. It looks up the pull request by the
fork's branch and checks it against that commit, and fetches the pull request's commits (without checking them out)
so VisualCI finds the baseline. `upload` paths are relative to the artifact. A fork's branch is named with its owner
(`octocat:main`), so it's never taken for your default branch.

Don't check out or run the fork's code in the `workflow_run` workflow: it has your secrets. The action only uploads
the artifact's files; it never runs anything from it.

## Commit, branch and pull request

On a `pull_request` event, `GITHUB_SHA` is a merge commit GitHub made. The CLI reads the branch's own commit and the pull request number from the event payload (`GITHUB_EVENT_PATH`) instead, so the check lands on the branch's commit. On other events it reads `GITHUB_SHA`. The branch comes from `GITHUB_HEAD_REF` on pull requests and `GITHUB_REF_NAME` otherwise. On a `merge_group` event it reads the group's commit from the payload, and the branch is the queue's own (`gh-readonly-queue/main/pr-7-…`), which names the pull request: it sends no pull request number ([GitHub merge queue](#github-merge-queue)).

`actions/checkout` checks out GitHub's merge commit on a pull request (the pull request merged into its base branch),
so the tests run on what would merge. The CLI sends the pull request head's ancestors, then the base branch's newer
commits, so VisualCI finds the nearest approved ancestor and counts the base branch's newer approvals too.

`actions/checkout` fetches only that one commit. In GitHub Actions the CLI then fetches the rest of its history itself
(`git fetch --unshallow`, with the credentials checkout leaves for later steps), so the workflow needs no
`fetch-depth: 0`. If that fetch fails (a checkout with `persist-credentials: false` on a private repository, say), the
build goes on with a warning, and VisualCI compares with what it can find: give `actions/checkout` `fetch-depth: 0` in
that case.

## Make the check required

VisualCI's check stays pending until someone, or an agent, approves the build's changes. The check needs the VisualCI
GitHub App on the repository, and a required check needs GitHub Pro, Team or Enterprise for a private repository. To
stop pull requests merging before the review:

1. Let one pull request run VisualCI first, so GitHub has seen the check.
2. In the repository, open **Settings → Rules → Rulesets** and choose **New ruleset → New branch ruleset**.
3. Name it, set **Enforcement status** to **Active**, and under **Target branches** add the default branch.
4. Tick **Require status checks to pass**, choose **Add checks**, and pick `VisualCI` (or `VisualCI: <name>` for
   each named suite). Set its source to the VisualCI app, so a workflow can't post a check with the same name.
5. Choose **Create**.

To add the same ruleset from the command line, see [Make the check block merges](https://visualci.com/docs/agents.md#make-the-check-block-merges).

The older **Settings → Branches → Branch protection rules** page works the same way: **Require status checks to pass
before merging**, then search for the check by name.

## GitHub merge queue

With a [merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue), GitHub tests each queued pull request on a commit of its own before it merges, and requires the same checks there. Run your workflow on `merge_group` too, so VisualCI's check runs on that commit:

```yaml
on:
  pull_request:
  merge_group: # each merge queue entry's commit
  push:
    branches: [main]
```

`actions/checkout` already checks out the queue's commit: `github.sha` is that commit on a `merge_group` run. Then, in the ruleset from [Make the check required](#make-the-check-required), tick **Require merge queue** as well.

A queue's build compares with the branch the queue merges into, and carries the approvals its pull requests' builds made. A change approved on its pull request, and the same in the queue, is approved there, so the queue doesn't wait for a second review. That includes a change approved in steps, such as a fix approved over the pull request's earlier version. So is an approved `visualci.yml` item: the same settings against the same base settings.

A screenshot that several queued pull requests changed in different places settles the same way. A change no queued pull request approved as it is (two pull requests that changed the same part of a screenshot, say) waits for review, and its pull request says so.

## Skipping the tests on some pull requests

A required check that never arrives blocks the pull request forever. So don't use `paths:` on the workflow's
trigger to skip VisualCI: when the workflow doesn't run, the check never appears. Run the workflow on every pull
request, decide inside it whether the visual tests need to run, and when they don't, send an empty build that
carries the baseline forward:

```yaml
jobs:
  test:
    runs-on: ubuntu-24.04
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
    steps:
      - uses: actions/checkout@v7
      - uses: dorny/paths-filter@v3
        id: changes
        with:
          filters: |
            visual:
              - 'src/**'
              - 'templates/**'
      - name: Install VisualCI
        run: |
          curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
          echo "<sha256>  visualci.tar.gz" | sha256sum -c
          mkdir -p "$RUNNER_TEMP" && tar xzf visualci.tar.gz --strip-components=1 -C "$RUNNER_TEMP" visualci-x86_64-unknown-linux-musl/visualci
          echo "$RUNNER_TEMP" >> "$GITHUB_PATH"
      - name: Start a VisualCI build
        # A skipped run sends nothing: --subset carries every snapshot forward.
        run: echo "VISUALCI_BUILD_ID=$(visualci build create ${{ steps.changes.outputs.visual != 'true' && '--subset' || '' }})" >> "$GITHUB_ENV"
      - if: steps.changes.outputs.visual == 'true'
        run: npm test -- -u
      - name: Send snapshots
        if: ${{ !cancelled() }}
        run: |
          if [ "${{ steps.changes.outputs.visual }}" = true ]; then
            visualci upload --from auto src tests
            visualci build finalize
          else
            visualci build finalize --allow-empty
          fi
```

When the tests are skipped, the build is created with `--subset`, so the snapshots it wasn't sent keep their last result instead of counting as removed, and it's finalized with `--allow-empty`, so a build with no snapshots passes.
Its check passes as unchanged. A run that does test sends every snapshot, so one that disappears still shows as
removed, and an upload that finds nothing still fails.

The skipped build passes only when the branch's last build of the suite is approved (or had nothing to approve). If
that build is still being compared, waiting for review, rejected or failed, the skipped build shows its result
instead, with a warning naming it, and turns green when that build is approved: a skipped push can't pass on the old
baseline while the branch has a change nobody approved. When the skipped build's visualci.yml compares differently
from that build's (a pull request that changed only the file), it doesn't show that build's result, which is the old
file's: it compares every snapshot of that build that wasn't approved under the new file, unchanged ones too, so a
stricter file brings back a change the old one tolerated, and the build page lists what the new file's threshold or
masks hide, beside the file's own change. A failed last build is still followed. A subset build that sent some snapshots carries the branch's
last unapproved version of each snapshot it wasn't sent, for review in this build (a rejected one stays rejected),
waiting up to 30 minutes for that build to finish comparing. A last build superseded by a pull request's review goes by
that review: only an approval lets the skipped build pass. A last build that was sent its snapshots but never
finalized is finalized by the skipped build (once it's been quiet for 5 minutes), which then stands on its review.

Only a build in the commit's history counts: after a rebase or a force-push, the branch's builds from before it aren't
followed or carried, since their versions may be the old branch's. If the newest of them still has a change nobody
approved, the skipped build waits for a review instead, with a warning naming that build: approve it, or run the suite
again. A shallow clone (`actions/checkout`'s default `fetch-depth: 1`) still follows the branch's last build.

### CI skippers

Some tools skip a whole job when its inputs haven't changed since a run that passed: Nx affected, Turborepo, a
planner job that compares hashes. When the skipped job is the one that sends VisualCI its snapshots, no build is made
for the commit, and a required check waits forever. Run a small job in its place that sends an empty build with the
skipper's reason:

```yaml
jobs:
  plan:
    runs-on: ubuntu-24.04
    outputs:
      visual: ${{ steps.plan.outputs.visual }} # "run" or "skip", from your skipper
      reason: ${{ steps.plan.outputs.reason }} # "inputs unchanged since 1a2b3c4"
    steps:
      - id: plan
        run: ./scripts/plan.sh >> "$GITHUB_OUTPUT"
  visual:
    needs: plan
    if: needs.plan.outputs.visual == 'run'
    # …runs the tests and sends the snapshots, as above
  visual-skipped:
    needs: plan
    if: needs.plan.outputs.visual == 'skip'
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - uses: DocSpring/visualci-action@v1
        with:
          skip-reason: ${{ needs.plan.outputs.reason }}
```

With `skip-reason`, the action sends nothing and finishes the build with the reason. Its check posts like the skipped
build above: it passes on the baseline, or shows the branch's last build's result while that build isn't approved. The
build page and the check read "No snapshots this run (inputs unchanged since 1a2b3c4): baseline from #12".

Test on the skipper's own decision, as `visual-skipped` does, never on `visual` being skipped. A job is also skipped
when a job it needs failed, and an empty build then would pass a commit whose snapshots nobody compared.

## Blacksmith, Depot and other runners

Blacksmith, Depot and other GitHub Actions runner providers run the same workflow with a different `runs-on`. Nothing else changes on x86_64 runners. On an arm64 runner, the action installs the arm64 CLI itself; the snippets that download the CLI directly need `visualci-aarch64-unknown-linux-musl.tar.gz` and that file's checksum from the [release](https://github.com/DocSpring/visualci/releases/tag/vx.y.z).

The action works on `windows-latest` and `macos-latest` too, so tests that run only on Windows or macOS send their snapshots from the job that made them. On Windows it runs in Git Bash and installs `visualci.exe` (`visualci-x86_64-pc-windows-msvc.zip` in the release). Write `upload` paths with `/`, as on Linux: a snapshot's name is the same on every runner, so a Windows build compares with the same baselines.

## With the CLI directly

The same steps without the action, for a workflow that needs them spelled out:

```yaml
jobs:
  test:
    runs-on: ubuntu-24.04
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
    steps:
      - uses: actions/checkout@v7
      - name: Install VisualCI
        run: |
          curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
          echo "<sha256>  visualci.tar.gz" | sha256sum -c
          mkdir -p "$RUNNER_TEMP" && tar xzf visualci.tar.gz --strip-components=1 -C "$RUNNER_TEMP" visualci-x86_64-unknown-linux-musl/visualci
          echo "$RUNNER_TEMP" >> "$GITHUB_PATH"
      - name: Start a VisualCI build
        run: echo "VISUALCI_BUILD_ID=$(visualci build create)" >> "$GITHUB_ENV"
      - run: npm test -- -u
      - name: Send snapshots
        if: ${{ !cancelled() }}
        run: |
          visualci upload --from auto src tests
          visualci build finalize
```

Without the secret, give the job `permissions: id-token: write` and create the build with
`visualci build create --token-file "$RUNNER_TEMP/visualci-token"`: it signs in with the run's ID token and writes
the build's own token to that file, for the later steps' `VISUALCI_TOKEN`.

### Parallel jobs

Matrix or sharded jobs can share one build. Each job creates the build with the same nonce, and finalizes its own shard:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --nonce "$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT" --shards 4)
# ... tests and uploads ...
visualci build finalize --shard "$SHARD_INDEX" # 0 to 3
```

See [Other CI providers](https://visualci.com/docs/ci/other.md#parallel-jobs).

### Re-running failed jobs

"Re-run failed jobs" starts a new attempt (`$GITHUB_RUN_ATTEMPT`), and only the failed jobs run in it. A suite whose jobs passed the first time gets a new build that is sent nothing. That build doesn't fail: VisualCI sees that an earlier build of the same suite (the same `--name`) already compared this commit on this branch, and gives the new build that build's result. Its check shows the earlier build's result, and a review of the earlier build reaches it too. The new build has a warning naming the earlier build. If the earlier build is still being compared, the new one waits for it. If the first run's finalizing job never ran (a job before it failed), its build was never finalized: the new build finalizes it and follows it, once nothing has arrived for it for 5 minutes, even after VisualCI closed it because the run failed. Re-runs need no changes to the workflow.

A `--nonce` built from `$GITHUB_RUN_ID` without the attempt makes the re-run join the first attempt's build. If that build already timed out or was closed when the run failed, the re-run's `build create` reopens it, and the re-run's snapshots replace the ones its job sent before (CLI 0.2.102 and later).

A matrix's legs all have the same job name, so the action also tells VisualCI each leg's index (`strategy.job-index`). A re-run then replaces only its own leg's snapshots. If you run the CLI yourself in a matrix, set `VISUALCI_CI_JOB: ${{ strategy.job-index }}` in the step's `env`.

### Forks and missing secrets

Pull requests from forks don't get the repository's secrets, so `VISUALCI_TOKEN` is empty there. Decide at the job level, not in a step: a step's `if` can't read the `env` that same step sets, so `if: env.VISUALCI_TOKEN != ''` on a step that sets it never sees the token. Either set `env` on the job and test it in each VisualCI step, or skip the steps for forks:

```yaml
jobs:
  test:
    env:
      VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
    steps:
      - name: Start a VisualCI build
        if: env.VISUALCI_TOKEN != ''
        run: echo "VISUALCI_BUILD_ID=$(visualci build create)" >> "$GITHUB_ENV"
      # ...
      - name: Send snapshots
        if: ${{ !cancelled() && env.VISUALCI_TOKEN != '' }}
        run: |
          visualci upload --from auto src tests
          visualci build finalize
```

When the tests are skipped on purpose but the commit should still get a check, create the build with `--subset` and finalize it with `--allow-empty` (see [Skipping the tests on some pull requests](#skipping-the-tests-on-some-pull-requests)).

This skill is the page https://visualci.com/docs/ci/github-actions.md. All of VisualCI's documentation: https://visualci.com/llms.txt
