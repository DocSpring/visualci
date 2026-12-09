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
  await page.screenshot({ path: `screenshots/${testInfo.project.name}/signup_form.png`, fullPage: true })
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

Use this instead of `toHaveScreenshot`: the baselines live on VisualCI, a change waits for review instead of failing the test, and no PNGs are committed. Hide content that changes on every run (times, avatars) with Playwright's `mask` option, or wait for animations to finish, before the screenshot. [Deterministic screenshots](https://visualci.com/docs/screenshots/deterministic.md#playwright) has a fixture that pins the clock, randomness and network. Launch Chromium with the [steady rasterising flags](https://visualci.com/docs/screenshots/deterministic.md#steady-rasterising) too, or rounded corners and icons can differ by a shade between runs.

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
