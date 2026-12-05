---
title: Changelog
description: What changed in VisualCI for the people and agents using it, newest first.
---

What changed in VisualCI for the people and agents using it, newest first. Dates are New Zealand time. Follow along with the [Atom feed](/changelog/feed.xml), and see the [blog](/blog/) for the longer stories.

## 2026-12-05

- **Gallery for Hugo:** the `visualci-gallery` Hugo module, a shortcode for any page and a partial for layouts. It renders the gallery into the page when the site builds, publishes the gallery's script and stylesheet with your site, and fails the build when the manifest can't be read. [Gallery in Hugo](/docs/gallery/hugo/)
- **Gallery libraries 0.3.0:** dimensions. Theme and size become two of a gallery's dimensions, and the `dimensions` option adds your own (a language, a plan) or changes theirs (a high-contrast theme, a tablet size). The words in a screenshot's name pick its values, in any order. A switch with four values or more is a drop-down list that follows the WAI-ARIA select-only combobox pattern. A screen without the chosen language shows its first, a screen without the chosen size is hidden, and every screen needs every theme. The "Screenshots by VisualCI" line is off by default; `credit: true` shows it. The markup's attributes change (`data-vg-for`, `data-vg-shown`), so update the JS library with the server libraries. [Dimensions](/docs/gallery/options/#dimensions)
- The sign-in page, the GitHub App setup pages ("Finding your GitHub repositories…" and the rest), the waitlist page and the 404 on VisualCI's other hosts are a card in the app's look, light and dark, with a progress bar while VisualCI lists your repositories.
- A CI build that skipped a suite's jobs (`--subset`, finalized with `--allow-empty` or `--empty-reason`) no longer passes on the old baseline while the branch's last build of that suite is waiting for review, rejected or failed: it shows that build's result and turns green when it's approved. A build superseded by a pull request's review counts as that review, and a last build that was never finalized is finalized and followed. A build that skipped some jobs carries the branch's unapproved changes for the snapshots it wasn't sent, for review there, waiting up to 30 minutes for the branch's last build to finish comparing. [CircleCI](/docs/ci/circleci/#parallel-jobs)
- Docs links to headings with an apostrophe work: a heading like "Choose what's public" is at `#choose-whats-public`, where the page used to give it `#choose-what-39-s-public`. The Ruby gem's documentation link goes to the RSpec screenshots page.
- A rerun of only the failed jobs no longer fails a suite as empty when the first run's finalizing job never ran: the rerun's empty build finalizes the first run's build, once nothing has arrived for it for 5 minutes (or after VisualCI gave up on it), and shows its result. [CircleCI](/docs/ci/circleci/#rerunning-failed-jobs)
- **Gallery libraries 0.2.2, for React, Next.js, Docusaurus, VitePress and MkDocs:** `visualci-gallery-react` (a server component for Next.js's app router), `visualci-gallery-docusaurus`, `visualci-gallery-vitepress`, and an MkDocs plugin in the `visualci-gallery` Python package. Each renders the gallery into the page when the site builds, and fails the build when the manifest can't be read. [Gallery guides](/docs/gallery/#show-it-on-your-site)
- A public repository whose licence GitHub can't name (NOASSERTION, as for pdfmake's MIT licence) qualifies as open source when its licence file is an OSI-approved licence word for word (apart from its copyright lines), and a project that doesn't qualify says what GitHub reported and what its licence file matched. [Credits](/docs/reference/credits/)
- **CLI 0.2.29: a gallery without CI.** `visualci publish <folder>` pushes a full set of screenshots from your laptop (or any machine) as a build in the builds list; once it's approved on the default branch, the gallery serves it. `gallery.environment` in visualci.yml names the environment a gallery shows, and `build create --environment` sets a build's. [Publish from your laptop](/docs/gallery/without-ci/)
- **Gallery thumbnails:** each published screenshot wider than 640 px gets a 640 px WebP thumbnail at a stable URL beside it (`<name>.thumb.webp`), and the manifest lists it with each screenshot's size in bytes, so a page can show small cards and preload by size. [Gallery](/docs/gallery/)
- **Gallery libraries 0.2.1:** the gallery keeps its layout under docs themes' heavier article styles (Material for MkDocs, VitePress), and works in sites whose bundler transpiles dependencies loosely (Docusaurus, for one), where a spread of a Map dropped the gallery from the page. Every package carries the Apache-2.0 licence text. [Gallery options](/docs/gallery/options/#theming)
- **Gallery libraries 0.2.0:** predictive preloading. In idle time after the page loads, a few requests at a time, the gallery fetches what a reader is likely to open next: the current tab's thumbnails first, then other tabs, the other theme and the full-size images, within caps on count and bytes. Saving data, a slow connection or a slow measured rate keeps it to the current tab. On by default; `preload: false` turns it off, or set your own caps. Cards use the manifest's thumbnails when it has them. [Preloading](/docs/gallery/options/#preloading)
- **Screenshots gallery libraries 0.1.0:** embed a project's gallery on your own site with `visualci-gallery` for JS, Astro, Ruby, Python or Rust: a tab per group, light and dark, desktop and phone, and a full-size view, styled with your site's colours. [Gallery guides](/docs/gallery/#show-it-on-your-site)
- The CI guides download a pinned CLI release and check it against its SHA-256, instead of piping `install.sh` to a shell, and the Storybook and Cypress guides install pinned packages and run them with `npx --no-install`. `install.sh` checks a pinned release against `VISUALCI_SHA256`. The plugin installs only its skills and the MCP server's settings, Markdown and JSON with no code. [GitHub Actions](/docs/ci/github-actions/), [Skills and plugin](/docs/skills/)
- **CLI 0.2.28:** a batch of more than 200 new files goes up as one bundle, a single compressed upload, instead of a request per file. VisualCI checks every file in it against its SHA-256 before storing any. [API](/docs/reference/api/)
- Team starts once its first payment succeeds: a Checkout paid by a method that settles later, such as a bank debit, moves the organization to Team when the payment goes through. The open source credits renew on the 1st on every plan, so moving to Team mid-month keeps the month's open source credits. A failed-payment notice that Stripe delivers after the invoice was paid no longer shows. [Credits](/docs/reference/credits/)
- **Sign-ups are open.** Anyone can sign in with GitHub and start a project, with no waitlist.
- **CLI 0.2.27:** a snapshot that fails to generate is reported under its own name, instead of as a general failure.
- **CLI 0.2.26:** builds send the pull request's base branch from every CI provider, so a pull request into a release branch compares with what that branch approved (`VISUALCI_BASE_BRANCH` overrides it). API calls try again through a deploy's 502, 503 or 504.
- **GitHub Action:** use `DocSpring/visualci/clients/github-action@v0`, which follows each release, or pin a release tag. [GitHub Actions docs](/docs/ci/github-actions/)
- **Delete a project over MCP:** `delete_project`, for organization admins, with the project's full `org/project` name to confirm. Support can restore it for 7 days.
- **Credits:** an organization out of credits gets a failed build that says so, and its billing contact an email once a month. Team's credits now renew on the subscription's billing day, not on the 1st. Automatic credit pack reloads are back, off until an admin turns them on. [Credits](/docs/reference/credits/)
- Retention keeps the current baselines of every branch pull requests merge into, however old, so release branches keep theirs.
- When the `pull_request` run of a commit sends a build the `push` run already sent, it shows that build's result instead of comparing again.
- A new project's public gallery starts off, and a build says when its `visualci.yml` names a gallery that's off. [Gallery](/docs/gallery/)
- A PDF whose page count changed leads with its old and new page counts.
- The repository picker takes up to 500 repositories at once, and says when an account's list was cut short so search can find the rest.

## 2026-12-04

- **Delete a project:** admins delete a project at the bottom of its Settings tab. It disappears at once, open pull requests' VisualCI checks complete as neutral so they can merge, and it's deleted for good 7 days later. [Access](/docs/reference/access/)
- **Organization settings page,** and the setup steps can be shown again once they're done.
- A pull request build only ever compares with an approved build of its base branch, never an unapproved one.
- **GitHub Action:** a missing token fails the step instead of passing quietly, and `VISUALCI_TOKEN` from the job's `env` works too.
- Signing in with GitHub redirects at once: the repository listing moved to a background job (the sign-in callback went from 6.3 s to under 1 s).
- **Onboarding through the GitHub App:** pick repositories to make them projects, then connect your coding agent, which adds VisualCI to CI from a prompt.
- **CLI 0.2.25:** each distinct file is uploaded once, with retries, and PDF fingerprints ignore font subset timestamps, so an unchanged PDF stays unchanged.
- Rerunning a failed CI job passes: an empty build on a commit its suite already compared follows that build.
- **Live updates (CLI 0.2.23):** the review pages and the CLI's `--wait` follow a build as it's processed.
- A cancelled, failed or timed-out GitHub Actions run closes the builds it was sending.
- A stored `visualci.yml` that no longer validates fails the build, instead of being dropped quietly.
- **Ignore regions for images (CLI 0.2.22)** in `visualci.yml`: leave a rectangle out of a screenshot's diff. [visualci.yml](/docs/reference/config/)

## 2026-12-03

- VisualCI's server moved to [Laravel Rust](/blog/laravel-rust-rewrite/).
- **Storage rebuild,** with the move: page text is stored once by hash, page rows are written only for comparisons that found something, and an unchanged group points at the build that holds its baselines instead of copying them. Measured on production, page rows take about 39 times less space per build (about 241 KiB to about 6.2 KiB), and stored page text went from about 59 MiB to 1.3 MiB.
- **No pull request comment when nothing changed:** a pull request whose suites' newest builds are all unchanged gets no VisualCI comment.
- **Download a build's images** as one `.tar.zst`, over the API or MCP (`download_build`).
- A build finished empty on purpose says why, and which build its baseline came from (`--empty-reason`).
- **Large suites** are charged per group: an unchanged group costs one credit. [Credits](/docs/reference/credits/)
