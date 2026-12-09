---
name: visualci-playwright
description: "Sends Playwright screenshots to VisualCI instead of toHaveScreenshot baselines in the repository: saving screenshots in tests, uploading them with a platform per browser project and a threshold, and reviewing changes. Use when a project uses Playwright (playwright.config, @playwright/test) and wants visual review with VisualCI. Not for Cypress or Capybara."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/playwright.md
---

<!-- Generated from frontend/content/docs/screenshots/playwright.md by frontend/scripts/skills.mjs. Edit the page. -->

# Playwright

Save screenshots in your tests where VisualCI can find them. The path, without `.png`, becomes the snapshot's name:

```ts
import { test } from '@playwright/test'

test('signup form', async ({ page }, testInfo) => {
  await page.goto('/signup')
  await page.evaluate(() => document.fonts.ready)
  await page.screenshot({
    path: `screenshots/${testInfo.project.name}/signup_form.png`,
    fullPage: true,
    animations: 'disabled',
    caret: 'hide',
  })
})
```

Upload each browser project as its own platform, after the tests:

```sh
export VISUALCI_BUILD_ID=$(visualci build create)
npx playwright test
visualci upload --platform chromium-linux --threshold 0.1 screenshots/chromium
visualci upload --platform webkit-linux --threshold 0.1 screenshots/webkit
visualci build finalize
```

Use this instead of `toHaveScreenshot`: the baselines live on VisualCI, a change waits for review instead of failing the test, and no PNGs are committed. `caret: 'hide'` keeps a blinking text cursor out of a focused field, `animations: 'disabled'` finishes animations and transitions, and waiting for `document.fonts.ready` keeps a late font out: each otherwise shows up as a change in one run and not the next. Hide content that changes on every run (times, avatars) with Playwright's `mask` option, or wait for animations to finish, before the screenshot. [Deterministic screenshots](https://visualci.com/docs/screenshots/deterministic.md#playwright) has a fixture that pins the clock, randomness and network. Launch Chromium with the [steady rasterising flags](https://visualci.com/docs/screenshots/deterministic.md#steady-rasterising) too, or rounded corners and icons can differ by a shade between runs.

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

With `retries` on, a test that fails and passes on a retry saves its screenshot again on each attempt, so the file
`page.screenshot({ path })` leaves is the last attempt's: the one that passed.

If you keep `toHaveScreenshot` and its committed snapshots, don't collect images for VisualCI with
`--update-snapshots`. In that mode a screenshot that differs is written over the snapshot and the test passes, so
retries never run, and a first attempt caught in the wrong state (a tooltip open, a list still loading) becomes the
snapshot. Run the tests as usual, with
retries, and send the committed snapshot of each test that passed and the `-actual.png` from `test-results/` of each
test that failed in the end (the JSON reporter's final `status` says which).

Run the tests in CI's browsers, not on a laptop: see [Platforms](https://visualci.com/docs/screenshots.md#platforms) and [Local runs](https://visualci.com/docs/local-runs.md).

This skill is the page https://visualci.com/docs/screenshots/playwright.md. All of VisualCI's documentation: https://visualci.com/llms.txt
