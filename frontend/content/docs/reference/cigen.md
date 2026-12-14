---
title: cigen's pass store
description: VisualCI keeps cigen's passes for GitHub Actions, so cigen can skip jobs whose inputs already passed. What a pass holds, who can read it, and the limits.
---

[cigen](https://github.com/DocSpring/cigen) skips a CI job when the same inputs passed before. It needs somewhere to keep those passes between runs. VisualCI keeps them for GitHub Actions workflows, so there's no bucket or server to set up. The store is free.

## Set it up

Point cigen's config at the store:

```yaml
pass_store:
  url: https://api.visualci.com/cigen
```

There's no VisualCI account or token to create. The workflows cigen writes give the planner and the jobs that record `permissions: id-token: write`. Each run asks GitHub for an ID token minted for `cigen`, and the store reads who's asking from that token.

The store needs the repository's default branch to know which passes to trust. It reads a public repository's from GitHub. For a private repository, install the [GitHub App](/docs/quick-start/#1-install-the-github-app) on its owner, or list the default branch in the repository's [trusted refs](#trusted-refs). Without either, every pass stays in its own branch's scope: nothing is skipped on the default branch, and pull requests can't use its passes.

## What a pass holds

- The key cigen computed: a hash of the job's inputs.
- The job's name.
- The commit and ref from the run's ID token.
- A link to the run, the run's attempt number and cigen's version.
- When the pass was recorded, and when a run last found it.

A pass holds nothing from the job itself: no logs, artifacts or source code.

## Who reads which passes

A push to the default branch records trusted passes. Any other run records into its own ref's scope, such as `refs/pull/7/merge`. A run reads its own scope first, then the trusted passes. So a pull request skips the jobs the default branch already passed. The default branch never reads a pull request's passes, and pull requests can't read each other's.

When a pull request merges into the default branch, the store can promote the pull request's passes to trusted. The default branch then skips the jobs the pull request just ran. A pull request's runs test the commit GitHub makes for `refs/pull/7/merge`. When the merge commit has the same file tree as that tested commit, the store copies the passes into trusted, recorded for the merge commit. Squash and rebase merges count too when the tree matches.

If the default branch moved before the merge, the trees differ and nothing is copied. Promotion needs the [GitHub App](/docs/quick-start/#1-install-the-github-app) on the repository. A trusted pass that already exists is never replaced, and copies count toward the owner's limit on passes held.

Only `push`, `pull_request`, `merge_group`, `workflow_dispatch` and `schedule` runs may record. Other events, such as `pull_request_target` and `workflow_run`, run a trusted workflow on input from outside the repository. They may read passes but never record them.

A pull request from a fork gets no ID token. Its lookup names the repository by GitHub's ID, and it reads a public repository's trusted passes only. For a private repository, the store refuses the lookup, the same as for a repository that doesn't use the store, and cigen runs every job.

Passes belong to a repository by GitHub's ID, never its name. A renamed repository keeps them, and a new repository with an old one's name can't read them.

## See and purge passes

Your account menu's **cigen passes** page lists the passes each owner holds, by repository, once the first one is recorded. It shows your own account's passes, which you manage. It also shows the passes of each GitHub account with the GitHub App installed, if you belong to the VisualCI organization that installation is set up for. That organization's admins can purge passes and change trusted refs, and its members can only look.

This holds for a personal account too. When you set up its installation for a shared VisualCI organization, that organization's admins manage the account's passes. An owner without the App isn't listed.

A purge deletes every pass of the owner, of one repository, of one job (every entry of a matrix job), or of keys that start with a prefix. The jobs those passes skipped run again on their next push, and record new passes when they pass. Purge a job's passes when it passed but shouldn't have, such as a test that was broken at the time.

To find out why a job ran, look up its key, which cigen prints in the plan job's log. The page says whether the store holds a pass for it, or whether the pass expired or was purged, and by whom. When the job's newest trusted pass has another key, the job's inputs changed since then. The store keeps this history for 30 days.

### Trusted refs

Pushes to a repository's default branch record trusted passes. On the cigen passes page, the owner's admins can list other branches whose pushes do, such as `release/*` for every branch starting with `release/`. A pattern names a branch, with at most one `*`, at the end. Only pushes count: a pull request's runs never record trusted passes, whatever its branch is called.

## Limits

Each repository owner (a GitHub user or organization) has these limits:

| Limit | |
| --- | --- |
| Passes held | 50,000 |
| Records an hour | 5,000 |
| Lookups a minute | 600 |

Lookups without a token never count against the owner's limits. They have their own: 300 a minute for each repository, and 60 a minute from each address.

Over a limit, a record isn't kept, and a lookup is answered 429. cigen then runs the jobs it would have skipped. A limit never fails a build, and neither does an error in the store.

A pass is deleted 30 days after it was recorded or last found.

A [self-hosted](/docs/self-hosting/) server runs the store at its own API URL. Its limits are [settings](/docs/self-hosting/environment-variables/) starting `VISUALCI_CIGEN_`.
