---
name: visualci-storybook
description: "Screenshots every Storybook story for VisualCI with the @visualci-com/storybook runner (visualci-storybook): a static build or running Storybook, a viewport list, skipping stories by tag or id, stories that throw reported as failed, and uploading from CI. Use when a project has Storybook (.storybook/, *.stories.*) and wants visual review of its components. Not for Playwright or Cypress end-to-end tests."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/storybook.md
---

<!-- Generated from frontend/content/docs/screenshots/storybook.md by frontend/scripts/skills.mjs. Edit the page. -->

# Storybook

`@visualci-com/storybook` opens every story of a Storybook build alone, at each viewport you list, and sends the screenshots to VisualCI. Install it with Playwright and Chromium:

```sh
npm install --save-dev @visualci-com/storybook playwright
npx playwright install chromium
```

Build the Storybook, then run it over the build:

```sh
npx --no-install storybook build --quiet
npx --no-install visualci-storybook storybook-static --viewports 1280x800,375x812
```

Each story is a snapshot named by its title and name (`Forms/Signup/Empty`), with `/1280x800` added when you list more than one viewport. It runs in Chromium with steady settings: one pixel per CSS pixel, the UTC time zone, `en-US`, light colours, reduced motion, `Date` fixed at one moment and `Math.random` seeded.

It waits for each story's play function to finish. A story that throws, or takes longer than `--story-timeout` (30 seconds), is sent as failed with its error, which fails the build on VisualCI. The command still exits 0 unless you pass `--fail-on-error`.

Then it takes screenshots until two in a row match, and sends the steady one. The second comes at once. While they differ, it waits 100, 250, then 500 ms before each next one. A page still loading settles within that, and its snapshot's meta says how many it took. One that never settles is sent marked unstable, for someone to check. The second screenshot adds about 100 ms to each story. On a large Storybook, `--no-settle` takes one screenshot a story.

In CI, set `VISUALCI_TOKEN`, and the run uploads its screenshots with the [CLI](https://visualci.com/docs/quick-start.md) and finalizes the build. Run it in the same pinned image each time: see [Platforms](https://visualci.com/docs/screenshots.md#platforms).

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
TZ=UTC npx --no-install visualci-storybook storybook-static
```

Without a token nothing is sent, and the screenshots stay in `visualci-snapshots/`. A failed upload (no CLI, a bad token) is a warning, not a failure. The runner also takes a running Storybook's address (`http://127.0.0.1:6006`) in place of the build's folder.

## Choosing stories

Leave a story out with a tag:

```js
export const Loading = { tags: ['visualci-skip'] }
```

Or pick stories by id, with `*` for any text: `--include 'forms-*'`, `--exclude '*--animated'`. Docs pages are never shot.

## Data that changes

Stories that make up data (faker, a random id) should seed it when a test runner drives the browser, so they still show live data when you browse them:

```ts
// .storybook/preview.ts
import { faker } from '@faker-js/faker'

if (navigator.webdriver) faker.seed(1)
```

Mock network calls in the stories themselves (Mock Service Worker's Storybook addon does it per story), so every run shows the same data.

## From a script

`run` does the same as the command, and returns what it shot:

```js
import { run } from '@visualci-com/storybook'

const { shot, failed } = await run({
  storybook: 'storybook-static',
  viewports: [{ width: 1280, height: 800 }],
})
```

This skill is the page https://visualci.com/docs/screenshots/storybook.md. All of VisualCI's documentation: https://visualci.com/llms.txt
