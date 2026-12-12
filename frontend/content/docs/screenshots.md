---
title: Screenshots
description: Send browser and mobile screenshots to VisualCI, with a baseline per platform and thresholds for anti-aliasing.
---

VisualCI compares PNG, JPEG and WebP images. Send the screenshots your tests already take, from Playwright, Capybara, Cypress, XCUITest or anything else:

```sh
visualci upload tmp/screenshots
```

Each file's path, relative to the directory you upload, without the extension, is its snapshot name. The CLI sends each image's SHA-256 first, so a file VisualCI already has isn't uploaded again. VisualCI fingerprints new images by their pixels, so a re-encoded screenshot with the same pixels (after a browser upgrade, say) is uploaded once and compares unchanged, without a diff.

## Platforms

Screenshots of the same page differ between browsers, operating systems and devices. Give each its own baseline with a platform tag:

```sh
visualci upload --platform chromium-linux tmp/screenshots/chrome
visualci upload --platform ios-26.1/iphone-16 tmp/screenshots/ios
```

The platform is part of the baseline's key: `signup_form` on `chromium-linux` and `signup_form` on `ios-26.1/iphone-16` are compared separately. The tag is a name you choose: name the browser and the operating system, and keep it the same in every run.

Screenshots are taken on the machine that runs the tests, so a laptop's screenshots won't match CI's pixel for pixel. Compare screenshots from CI with each other.

## Thresholds

Browsers draw text and edges with anti-aliasing that varies slightly between runs. So by default a screenshot is compared at a threshold of 0.05, and pixels that look like anti-aliasing (an edge drawn a shade lighter or darker) don't count. A PDF's pages are compared exactly.

The threshold is the colour difference (0 to 1) below which two pixels count as the same, as in pixelmatch. At 0.05 a grey may move about 13 levels out of 255, so a real change of colour still shows. To choose your own, pass it with the upload:

```sh
visualci upload --threshold 0.1 tmp/screenshots
```

Or set it in the project's **Settings** tab, or by snapshot glob with `threshold` and `anti_aliasing` in [visualci.yml](/docs/reference/config/#fields). `anti_aliasing: count` counts anti-aliased pixels too, and `threshold: 0` with `anti_aliasing: ignore` compares colours exactly while still skipping anti-aliasing. `get_snapshot` says which threshold and anti-aliasing setting a snapshot was compared with, and where each came from.

On a pull request, small changes can't add up unseen. A screenshot or PDF page that passed because it's under the threshold is measured from the last version someone reviewed, or the base branch's. A PDF counts that version only when the same renderer, engine and DPI drew it. Two steps each under the threshold that add up to more wait for review.

A threshold is for small, scattered differences. A solid area whose colour changed a little everywhere (a fill going from light grey to white) still counts as a change, even when every pixel is under the threshold. It has to be at least 32 × 32 px, with three quarters of its pixels about 4 grey levels apart or more. The page outlines it with a dashed line and counts it as one region, and hovering the outline says what it is. `get_snapshot` lists each area as `faint`.

When a change pushes the rest of a page down (a line of text added, a banner shown above the content), the content below it hasn't changed, only moved. VisualCI finds blocks that moved up or down and compares them with where they came from. The snapshot page outlines each one in green with how far it moved ("↓ 20 px").

Only what's left is boxed and counted, the tolerance below included: rows added, removed or changed, and anything inside a moved block that also changed. A block has to be at least 8 rows tall, and only whole rows moving up or down are found, not content moving sideways. In an exact comparison (a PDF page's default), a block may also move by a fraction of a pixel.

A screenshot may change 4 pixels without a review, for the specks a GPU leaves in one render and not the next. Its page shows as within tolerance, marked as the default; `max_changed: 0px` turns it off.

When more pixels still differ after the threshold, a tolerance lets those pages pass: `max_changed: 200px` (or `0.5%` of the page) in [visualci.yml](/docs/reference/config/#tolerance), or **Tolerance** in the project's settings. Pages within it show as within tolerance and their snapshots aren't changes to review. Keep the tolerance small, because a small real change can fit inside it.

Screenshots that differ between runs of the same commit show up as changes. [Deterministic screenshots](/docs/screenshots/deterministic/) covers the usual causes (the clock, randomness, fonts, animations, the network) and how to pin each one.

## When the code under test crashes

A test that crashes before its screenshot shows that snapshot as removed. Report the crash under the snapshot's name instead:

```sh
visualci fail checkout/desktop --kind image --message "TimeoutError: waiting for #pay"
```

The build shows `checkout/desktop` as **failed**, with your message beside the last approved screenshot, and the build fails with "1 snapshot failed". The last approved screenshot stays the baseline. A name ending in `.png`, `.jpg` or `.webp` is an image without `--kind`. A test helper that writes a manifest adds `{"name": "checkout/desktop", "kind": "image", "error": "..."}` with no `path`.

## Your test tool

- [Playwright](/docs/screenshots/playwright/), with the `@visualci-com/playwright` fixture and reporter
- [Cypress](/docs/screenshots/cypress/), with the `@visualci-com/cypress` command and plugin
- [Storybook](/docs/screenshots/storybook/): every story at each viewport, with `@visualci-com/storybook`
- [Mobile apps](/docs/screenshots/mobile/): XCUITest, swift-snapshot-testing, Espresso, Paparazzi, Maestro, Detox and Flutter golden tests
- [RSpec feature specs](/docs/screenshots/rspec/), with the `visualci` gem's helpers for screenshots, PDFs, JSON, HTML and text
