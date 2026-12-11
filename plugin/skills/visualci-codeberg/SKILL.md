---
name: visualci-codeberg
description: "Sets up VisualCI for a repository on Codeberg, or on a Forgejo or Gitea you run yourself. Covers adding VisualCI's bot as a collaborator and linking the repository, linking a repository on your own Forgejo with a token, the webhook, and the commit status and pull request comment it posts. Also covers Forgejo Actions and Woodpecker pipelines (the token as a secret, installing the CLI, creating the build, uploading snapshots and finalizing) and making the status block merges. Use when the user wants visual or snapshot review on Codeberg, Forgejo or Gitea, or a project has .forgejo/workflows or .woodpecker and VisualCI. Not for GitHub or GitLab, or for writing the tests themselves."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/ci/codeberg.md
---

<!-- Generated from frontend/content/docs/ci/codeberg.md by frontend/scripts/skills.mjs. Edit the page. -->

# Codeberg and Forgejo

Replace x.y.z below with the newest release of the VisualCI CLI (https://github.com/DocSpring/visualci/releases/latest), and <sha256> with the checksum in that release's visualci-x86_64-unknown-linux-musl.tar.gz.sha256. The snippet checks the download against it before anything runs. The snippets are for x86_64 Linux: on arm64 Linux, use visualci-aarch64-unknown-linux-musl.tar.gz and its checksum instead.

A repository on [Codeberg](https://codeberg.org) links to VisualCI through VisualCI's bot, `visualci`. Once it's linked:

- each commit VisualCI builds gets a `VisualCI` commit status, which waits while changes need review;
- each pull request gets a comment listing what changed;
- approvals carry to the target branch when a pull request merges;
- a closed pull request or a deleted branch stops its builds waiting for review;
- people who signed in with Codeberg get roles from their permission on the repository (see
  [Access](https://visualci.com/docs/reference/access.md)), checked every hour.

A repository on a Forgejo or Gitea you run yourself links with a token instead: see
[Your own Forgejo](#your-own-forgejo).

## Link the repository

1. Sign in to [VisualCI](https://app.visualci.com) with Codeberg. You need to be an admin of the repository: its owner,
   or an organization owner on Codeberg. Codeberg's consent page says every app will be able to write to all your
   account information, whatever the app asks for. VisualCI asks only for the scopes listed under that line:
   `read:user` and `read:repository`.
2. On Codeberg, add `visualci` to the repository as a collaborator with Write access (**Settings → Collaborators**).
3. In your VisualCI organization, choose **Add a Codeberg repository** and paste the repository's address.

The project opens on its **Settings** tab, where the webhook is the next step.

VisualCI asks Codeberg only to read your profile and your repositories when you sign in. It checks your permission on
each repository with your own sign-in, every hour. If you revoke VisualCI on Codeberg (**Settings → Applications**),
the roles Codeberg gave you on VisualCI go at the next check.

## The webhook

The webhook tells VisualCI when a pull request merges or closes, and when a branch is deleted. Without it, VisualCI
still posts its status and comment, and catches up with merges and deleted branches within the hour.

Codeberg lets only a repository's admins add webhooks. On the project's **Settings** tab, an admin chooses **Add the
webhook**. Codeberg then asks once for permission to change the repository's settings. VisualCI adds the webhook with
that permission and doesn't keep it.

To add it by hand instead, open **Settings → Webhooks → Add webhook → Forgejo** on Codeberg and fill in:

- **Target URL**: the webhook URL from VisualCI's **Settings** tab;
- **Secret**: the secret from the same place;
- **Trigger on**: custom events, with **Pull request** and **Delete** ticked.

The **Settings** tab shows when VisualCI last received a delivery.

## Your own Forgejo

A Forgejo or Gitea you run yourself works the same way once an organization admin adds it. VisualCI's bot isn't on
it, so each repository links with a token you make there.

1. In your Forgejo, create an OAuth2 application named VisualCI (**Site administration → Integrations →
   Applications**), confidential.
2. In your VisualCI organization's **Settings**, under **Your own GitLab or Forgejo**, choose **Add a server**. Pick
   **Forgejo or Gitea**, then enter its address and the application's client ID and secret. VisualCI then shows the
   redirect URI to set on the application.
3. Choose **Link your account there**, and sign in with your account on it.
4. Make a user on your Forgejo for VisualCI, add it to the repository as a collaborator with Write access, and make it a
   token with the scopes `write:repository`, `write:issue` and `read:user`.
5. Choose **Add a Codeberg repository**, and paste the repository's address and the token. You need to be an admin of
   the repository.

VisualCI stores the token encrypted and never shows it again. If that user is an admin of the repository, VisualCI adds
the webhook with its token; otherwise add it by hand as above.

VisualCI reaches your Forgejo over the internet, from its public addresses: a Forgejo only on a private network can't
be linked.

## Forgejo Actions

The CLI reads the commit, branch and pull request from the variables Forgejo Actions sets (`GITHUB_SHA`,
`GITHUB_HEAD_REF` and `GITHUB_REF`).

```yaml
on: [push, pull_request]
jobs:
  visual:
    runs-on: docker
    container: node:26-trixie
    steps:
      - uses: https://code.forgejo.org/actions/checkout@v4
        with:
          fetch-depth: 0 # VisualCI finds the baseline through the commit's ancestors
      - run: |
          curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
          echo "<sha256>  visualci.tar.gz" | sha256sum -c
          tar xzf visualci.tar.gz --strip-components=1 -C /usr/local/bin visualci-x86_64-unknown-linux-musl/visualci
      - run: |
          export VISUALCI_BUILD_ID=$(visualci build create)
          npm test -- -u
          visualci upload --from auto src tests
          visualci build finalize
        env:
          VISUALCI_TOKEN: ${{ secrets.VISUALCI_TOKEN }}
```

Add `VISUALCI_TOKEN` (a project token) as a repository secret (**Settings → Actions → Secrets**). On Codeberg, Forgejo
Actions needs a runner. Codeberg's hosted runners are limited, so many projects bring their own or use Woodpecker.

Pin the image the tests run in to a fixed release (`node:26-trixie`, what `node:lts` is today): the fonts and system
libraries a browser draws screenshots with come with the OS, so when a floating tag moves to a new release, every
screenshot changes against its baseline.

## Woodpecker

[Codeberg's CI](https://docs.codeberg.org/ci/) runs Woodpecker. The CLI reads the commit, branch and pull request from
its variables (`CI_COMMIT_SHA`, `CI_COMMIT_SOURCE_BRANCH` and `CI_COMMIT_PULL_REQUEST`).

```yaml
when:
  - event: [push, pull_request]
clone:
  git:
    image: woodpeckerci/plugin-git
    settings:
      partial: false # VisualCI finds the baseline through the commit's ancestors
steps:
  visual:
    image: node:26-trixie
    environment:
      VISUALCI_TOKEN:
        from_secret: visualci_token
    commands:
      - curl -fsSLo visualci.tar.gz https://github.com/DocSpring/visualci/releases/download/vx.y.z/visualci-x86_64-unknown-linux-musl.tar.gz
      - echo "<sha256>  visualci.tar.gz" | sha256sum -c
      - tar xzf visualci.tar.gz --strip-components=1 -C /usr/local/bin visualci-x86_64-unknown-linux-musl/visualci
      - export VISUALCI_BUILD_ID=$(visualci build create)
      - npm test -- -u
      - visualci upload --from auto src tests
      - visualci build finalize
```

Add `visualci_token` (a project token) as a secret in the repository's Woodpecker settings.

## Make the status block merges

On Codeberg, open **Settings → Branches**, add a protection rule for the default branch, turn on **Enable status
check** and add `VisualCI`. A pull request then can't merge while its changes wait for review, or after they were
rejected.

## Without the bot

A repository that isn't linked gets no status or comment. Choose how the pipeline learns the result with the project's
CI mode (on its **Settings** tab, or `update_project` over MCP), and end the job with `visualci build finalize --wait`:

- `wait`: `visualci build finalize --wait` waits until the changes are approved or rejected, then passes or fails.
- `strict`: the job fails on any change that hasn't been approved.
- `review` (the default): the job passes, and the changes wait on VisualCI for your agent to review.

`finalize --wait` exits 0 when CI should pass, 1 when it should fail, and 3 when it timed out (after 900 seconds, or
`--timeout`).

This skill is the page https://visualci.com/docs/ci/codeberg.md. All of VisualCI's documentation: https://visualci.com/llms.txt
