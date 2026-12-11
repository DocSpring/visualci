---
title: Moving from Lost Pixel
description: Move a Lost Pixel setup to VisualCI. Keep Lost Pixel's engine for screenshots, import your baselines as the first build, and match its thresholds in visualci.yml.
---

Lost Pixel announced on [22 April 2026](https://lost-pixel.com/blog/lost-pixel-team-is-joining-figma) that its team
is joining Figma and the product is being sunset. Its repository is archived. Lost Pixel hasn't announced an end date
for its hosted platform. Its engine is MIT-licensed and still installs from npm, so you can keep it for taking
screenshots and use VisualCI to compare and review them.

The one difference to know first: Lost Pixel takes the screenshots (from Storybook, Ladle, Histoire or a list of
pages). VisualCI compares the images your tests or any tool write, so the move keeps Lost Pixel for capture and swaps out
the comparing. For Storybook, VisualCI can also take them: see [Storybook](/docs/screenshots/storybook/).

## 1. Set up VisualCI

Follow the [Quick start](/docs/quick-start/) to install the GitHub App and pick the repository, then add the project's
token to the repository's Actions secrets as `VISUALCI_TOKEN`.

## 2. Match Lost Pixel's strictness

Lost Pixel compares colours exactly and skips anti-aliasing, and its `threshold` counts pixels. In VisualCI,
`threshold` is how far a pixel's colour may drift, and the pixel count is `max_changed`. This `visualci.yml` keeps
what counts as a change the same as before:

```yaml
project: acme/web
threshold: 0
anti_aliasing: ignore
max_changed: 20px
```

| Lost Pixel `threshold` | VisualCI |
| --- | --- |
| `0` (the default) | `max_changed: 0px` (without it, a screenshot may change 4 pixels) |
| `20` (a pixel count, 1 or more) | `max_changed: 20px` |
| `0.005` (a share of the image, under 1) | `max_changed: 0.5%` |
| A page's or story's own `threshold` | A glob map: `max_changed: { "pricing*": 200px }` |

Check the file with `visualci config check`. You can relax it to VisualCI's defaults later: screenshots compare at a
`threshold` of 0.05 with anti-aliasing ignored, and 4 changed pixels allowed ([Thresholds](/docs/screenshots/#thresholds)).

## 3. Import your baselines as the first build

If your baselines are committed in `.lostpixel/baseline/`, send them as the project's first build. The first CI build
on the default branch has nothing to compare with, so it's approved as it was sent and becomes the baseline. Run it
from CI on `main` once, with a manual workflow: a build from your laptop is a local build, which sets no baselines for
`main`.

```yaml
name: Import Lost Pixel baselines
on: workflow_dispatch
jobs:
  import:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
      - uses: DocSpring/visualci-action@v1
        with:
          token: ${{ secrets.VISUALCI_TOKEN }}
          upload: .lostpixel/baseline
```

Each file's name, without `.png`, becomes the snapshot's name: `example-button--primary`, `app__[w768px]`. Lost
Pixel's width and browser labels stay in the names, which is fine. In a `visualci.yml` glob, `[...]` matches one
character from a set, so match those names with `*w768px*` rather than writing the brackets.

On Lost Pixel's hosted platform there's no baseline folder to import. Skip this step: your first build on `main` from
step 4 becomes the baseline.

## 4. Replace the CI step

Keep Lost Pixel's engine to take the screenshots, and let VisualCI compare them. Run Lost Pixel without
`failOnDifference`, so it writes `.lostpixel/current/` and exits 0, then upload that folder:

```yaml
on:
  pull_request:
  push:
    branches: [main]
jobs:
  visual:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0 # VisualCI finds the baseline through the commit's ancestors
      # build and serve your Storybook, Ladle or app as before
      - run: npx lost-pixel@3.22.0
      - uses: DocSpring/visualci-action@v1
        if: ${{ !cancelled() }}
        with:
          token: ${{ secrets.VISUALCI_TOKEN }}
          upload: .lostpixel/current
```

Remove `uses: lost-pixel/lost-pixel`. That action ran in Docker, so its config reached your server at `172.17.0.1`;
`npx lost-pixel` on the runner itself reaches it at `localhost`.

The first pull request may show changes if the runner draws pages a little differently from where your baselines were
made (Lost Pixel's Docker image, say). Approve them once, and later builds compare cleanly.

## 5. Clean up

Once a pull request's build compares cleanly:

- Delete `.lostpixel/baseline/` from the repository.
- Remove the workflow that updated baselines, its `GH_TOKEN` secret, and `LOST_PIXEL_API_KEY`.
- [Require the VisualCI check](/docs/agents/#make-the-check-block-merges) on `main`, so nothing merges before review.

Changes are now reviewed on the build page, or by your agent over MCP. There are no baseline files to update: you
approve the build, and the approval carries to `main` when the pull request merges.

## What maps to what

| Lost Pixel | VisualCI |
| --- | --- |
| `lostPixelProjectId`, `apiKey` | The project, and its token in `VISUALCI_TOKEN` |
| `.lostpixel/baseline/` | Approved builds on VisualCI, per branch |
| `.lostpixel/current/`, `customShots.currentShotsPath` | The folder you upload |
| `.lostpixel/difference/` | The build page, or `visualci build download` |
| `failOnDifference: true` | `ci_mode: strict` in [visualci.yml](/docs/reference/config/). By default CI passes and the VisualCI check waits for a review |
| `lost-pixel update` | Approving the build |
| Approve, reject or remove on Lost Pixel's platform | Approve or reject on the build page, or `review` over MCP |
| `flakynessRetries` | `visualci stability` finds flaky screenshots ([Deterministic screenshots](/docs/screenshots/deterministic/)) |
| `mask` (CSS selectors) | Keep masking when the screenshot is taken. VisualCI's `ignore` masks areas by position |
| `browser: [...]` | Kept in the names; or upload each browser with its own `--platform` |
| Images of different sizes, compared after resizing | A page that changes size always counts as a change |

Storybook, Ladle, Histoire and page options (`storybookShots`, `pageShots`, waits, `beforeScreenshot`) are all about
taking screenshots, so they stay in Lost Pixel's config. If you later move capture to
[Playwright](/docs/screenshots/playwright/) or [`@visualci-com/storybook`](/docs/screenshots/storybook/),
the snapshot names change once: approve that build, and the old names are removed.
