---
name: visualci-playwright
description: "Sends Playwright screenshots to VisualCI instead of toHaveScreenshot baselines in the repository, with the @visualci-com/playwright package (a visualci.screenshot fixture with masks, and a reporter that uploads), or with page.screenshot and the CLI; sharded builds and reviewing changes. Use when a project uses Playwright (playwright.config, @playwright/test) and wants visual review with VisualCI. Not for Cypress or Capybara."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/playwright.md
---

<!-- Generated from frontend/content/docs/screenshots/playwright.md by frontend/scripts/skills.mjs. Edit the page. -->

# Playwright

Install `@visualci-com/playwright` and add its reporter beside your usual one:

```sh
npm install --save-dev @visualci-com/playwright
```

```ts
// playwright.config.ts
export default defineConfig({
  reporter: [['list'], ['@visualci-com/playwright/reporter']],
})
```

Import `test` from the package instead of `@playwright/test`, and take each screenshot with the `visualci` fixture:

```ts
import { test, expect } from '@visualci-com/playwright'

test('signup form', async ({ page, visualci }) => {
  await page.goto('/signup')
  await visualci.screenshot('signup/form', { mask: ['.avatar', '[data-testid=clock]'] })
})
```

`visualci.screenshot` waits for the page's fonts and images (lazy ones too), moves the pointer aside, finishes animations and transitions, hides the text cursor and scrollbars, and covers each `mask` selector with a box. It takes the whole page; pass `fullPage: false` for the viewport. Each Playwright project is its own platform (`chromium-linux`, `webkit-linux`), with its own baseline.

Then it takes screenshots until two in a row match, and sends the steady one. The second comes at once. While they differ, it waits 100, 250, then 500 ms before each next one. A page still loading settles within that, and its snapshot's meta says how many it took. One that never settles is sent marked unstable, for someone to check. The second screenshot adds about 100 ms to each one. On a large suite, `settle: false` takes one screenshot.

The reporter uploads the run's screenshots with the [CLI](https://visualci.com/docs/quick-start.md) when the tests end. In CI, set `VISUALCI_TOKEN` and create the build first, so every shard's screenshots go to one build:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --shards 4)
npx playwright test --shard 1/4   # each shard finalizes its own part
```

Without `VISUALCI_BUILD_ID`, a run with `VISUALCI_TOKEN` makes a [local build](https://visualci.com/docs/local-runs.md). Without a token nothing is sent, and the screenshots stay in `visualci-snapshots/`. A failed upload (no CLI, a bad token) is a warning: the tests' result stands, and the build on VisualCI shows what arrived.

Use this instead of `toHaveScreenshot`: the baselines live on VisualCI, a change waits for review instead of failing the test, and no PNGs are committed. `stabilize(page)` from the package pins `Date` and seeds `Math.random` before the page loads, and `STEADY_CHROMIUM_ARGS` are the [steady rasterising flags](https://visualci.com/docs/screenshots/deterministic.md#steady-rasterising) for `launchOptions.args`:

```ts
import { stabilize, STEADY_CHROMIUM_ARGS } from '@visualci-com/playwright'

// playwright.config.ts: use: { launchOptions: { args: STEADY_CHROMIUM_ARGS } }
test.beforeEach(async ({ page }) => stabilize(page))
```

[Deterministic screenshots](https://visualci.com/docs/screenshots/deterministic.md#playwright) covers the rest: the viewport, time zone, locale and blocking other sites.

### Without the package

Save screenshots where the CLI can find them; the path, without `.png`, becomes the snapshot's name. Then upload each browser project as its own platform:

```ts
await page.screenshot({
  path: `screenshots/${testInfo.project.name}/signup_form.png`,
  fullPage: true,
  animations: 'disabled',
  caret: 'hide',
})
```

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npx playwright test
visualci upload --platform chromium-linux --threshold 0.1 screenshots/chromium
visualci build finalize
```

## Pictures of other screens

When a page shows screenshots of your app, such as a landing page with a gallery of your screens, list it under [`derived`](https://visualci.com/docs/reference/config.md#derived-snapshots) in visualci.yml. Then send where it draws them: each image's box in the screenshot's pixels, with the name of the snapshot it shows, in an upload manifest's `meta`.

```ts
import fs from 'node:fs'
import { test } from '@playwright/test'

test('landing page', async ({ page }) => {
  await page.goto('/')
  // Each gallery image says which of your screenshots it shows: <img data-shot="dashboard" …>
  const boxes = await page.locator('.gallery img:visible').evaluateAll((imgs) =>
    imgs.map((img) => {
      const r = img.getBoundingClientRect()
      const k = devicePixelRatio
      return [(r.left + scrollX) * k, (r.top + scrollY) * k, r.width * k, r.height * k, img.dataset.shot]
    }),
  )
  const path = 'screenshots/chromium/landing.png'
  await page.screenshot({ path, fullPage: true, animations: 'disabled', caret: 'hide' })
  const entry = { name: 'landing', path, platform: 'chromium-linux', threshold: 0.1, meta: { derived_rects: boxes } }
  fs.appendFileSync('derived.jsonl', JSON.stringify(entry) + '\n')
})
```

```sh
visualci upload --platform chromium-linux --threshold 0.1 screenshots/chromium
visualci upload --manifest derived.jsonl   # the same files again, with their rectangles
```

The second upload replaces the first's settings for those snapshots, so give the manifest entry the same `threshold`.

The page's change then settles once the screens' changes are approved, as long as nothing outside those boxes changed, and only boxes whose screens changed did. The first time, and whenever the boxes move, it waits for a review. A change to the page's own copy still waits for a review. Keep the manifest file outside the folder you upload, or it's sent as a snapshot.

## Retries

With `retries` on, a test that fails and passes on a retry takes its screenshot again on each attempt, and the last
one taken is sent: the attempt that passed.

If you keep `toHaveScreenshot` and its committed snapshots, don't collect images for VisualCI with
`--update-snapshots`. In that mode a screenshot that differs is written over the snapshot and the test passes, so
retries never run, and a first attempt caught in the wrong state (a tooltip open, a list still loading) becomes the
snapshot. Run the tests as usual, with
retries, and send the committed snapshot of each test that passed and the `-actual.png` from `test-results/` of each
test that failed in the end (the JSON reporter's final `status` says which).

Run the tests in CI's browsers, not on a laptop: see [Platforms](https://visualci.com/docs/screenshots.md#platforms) and [Local runs on the hosted service](https://visualci.com/docs/local-runs.md).

This skill is the page https://visualci.com/docs/screenshots/playwright.md. All of VisualCI's documentation: https://visualci.com/llms.txt
