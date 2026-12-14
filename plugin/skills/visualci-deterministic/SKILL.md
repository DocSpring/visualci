---
name: visualci-deterministic
description: "Makes browser screenshots deterministic so VisualCI shows only real changes, covering seeded randomness, loaded and self-hosted fonts, reduced motion, frozen animations, GIFs and videos, a pinned clock and timezone, a hermetic network, and a fixed viewport, scrollbar and device pixel ratio. Gives recipes for Playwright, Cypress, Storybook, Vitest browser mode, jest-image-snapshot, pytest-mpl and pytest-playwright. Use when screenshots differ between runs of the same commit (flaky diffs), or when setting up visual tests. Not for uploading screenshots or setting up the CI provider."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/screenshots/deterministic.md
---

<!-- Generated from frontend/content/docs/screenshots/deterministic.md by frontend/scripts/skills.mjs. Edit the page. -->

# Deterministic screenshots

A screenshot test is only useful when the same code gives the same pixels. Anything that changes between runs of
the same commit (the time, a random avatar, an animation caught halfway, a font that loaded late) shows up in VisualCI
as a change somebody has to look at. Fix these in the tests, once, rather than approving the same noise every week.

## Checklist

| Source of noise | Fix |
| --- | --- |
| `Math.random`, generated test data | Seed it: the same seed gives the same data |
| Web fonts | Self-host them, and wait for `document.fonts.ready` |
| System fonts and emoji | Run in a pinned CI image with the fonts installed |
| CSS animations and transitions | Reduced motion, and turn them off for the screenshot |
| GIFs, videos, canvases | Replace them with a still, or pause them on a fixed frame |
| `Date.now()`, "3 minutes ago" | Pin the clock |
| Dates and numbers | Pin the timezone and locale |
| API calls, third-party scripts | Answer from fixtures, and block everything else |
| Lazy-loaded images | Wait for every image to finish loading |
| Viewport, scrollbars, pixel ratio | Fix the viewport size, hide scrollbars, use a device pixel ratio of 1 |
| Text cursor, hover, focus | Hide the caret, and move the mouse away |
| Anti-aliased edges and icons a shade off | Launch Chromium with software raster on one thread ([flags](#steady-rasterising)) |
| Scroll position | Scroll once the page has stopped changing, never while it still lays out |
| WebGL jitter and noise textures | Seed `Math.random` before each test, not once per file |
| Library versions | Pin them in the lockfile: an upgrade (a projection library, a font, a renderer) moves every image it touches |
| Printed objects (`<Foo object at 0x7f…>`) | Give the class a `__repr__` without the address, or leave that page out |

What's left after this (anti-aliasing that still differs slightly between runs, as between two machines) is what a
[threshold](https://visualci.com/docs/screenshots.md#thresholds) is for. A threshold can't fix a clock or an animation: those change far
more pixels than anti-aliasing does.

## Find what's flaky

Run the suite twice on the same commit and compare what came out. Each snapshot that differs has something on this
list. The CLI does it for you:

```sh
visualci stability -- npx --no-install playwright test
visualci stability --runs 5 --upload -- npm test   # a runner that writes files listed in visualci.yml's uploads
```

It runs the command, keeps each run's snapshots instead of sending them, and lists the ones that came out differently,
compared the way VisualCI compares: images by their pixels, PDFs by what they draw, text after its ignore rules.
`visualci test --runs 2 -- …` does the same and then sends the last run as a build. By hand:

```sh
npx --no-install playwright test && mv screenshots run1
npx --no-install playwright test && mv screenshots run2
diff <(cd run1 && find . -name '*.png' | sort | xargs sha256sum) \
     <(cd run2 && find . -name '*.png' | sort | xargs sha256sum)
```

Run it in CI's image, since that's where the baselines come from. Run it more than twice when a difference comes and
goes: five or more runs show whether a screenshot has two versions or a different one every time.

If files differ but look the same, compare their pixels before hunting for a cause: a tool that crops or resizes a
screenshot (ImageMagick does) can write the time into the PNG, so the same pixels make a different file on every run.
VisualCI compares pixels, so those show as unchanged; strip the timestamp (`magick … -strip -define
png:exclude-chunks=date,time`) to make the files themselves the same.

VisualCI points at likely suspects too. A change is marked **flaky?** on the build page and `flaky: true` in
`get_build` when another run of the same commit gave other content, or when its content came back to a version it had
before (A, B, A) over the recent builds of its branch or of the default branch, against a baseline no newer than that
version. A version the comparison found the same as its baseline counts as the baseline, so runs a few anti-aliased
pixels apart are one version. A page that keeps changing (a changelog that grows with every merge) isn't flaky, and
neither is one a revert brings back: the revert is compared with a newer approved baseline. It's only a hint: nothing
is ignored or approved because of it.

A reviewer can mark a change flaky too, by rejecting it as flaky (an agent's `review` with `reason: "flaky"`). It's then
marked flaky, and the check reads "rejected as flaky: re-capture". It's still a rejection: the suite's check fails, in
later builds that skip the suite too, until a build sends the suite's snapshots again. So re-run the suite's capture
on the newest commit, and fix the test when the change comes back.

The hint leans towards silence, because calling a real change flaky could get it approved unseen. It catches a flake
when the commit is built twice, or when a pull request's builds come back to an earlier version against the same
baseline. It mostly misses one on a default branch where each build's baseline is the pull request it merged: there
every build has a newer baseline, so a version coming back looks like a revert. So a change without the hint isn't
proof the test is deterministic. To check, run the same commit twice: the second build marks every snapshot that
came out differently.

That's how a flaky page gets approved both ways in turn: each pull request approves whichever version came up, and
the next one shows the other. Once reviewers have approved two versions in turn twice over, a change back to one of
them says **Switches between two versions** (`flip_of_build` in `get_build`, naming the build that last approved it)
in place of flaky? and the revert hint. One return to an approved version still reads as a revert.

Approving a switching change again only moves the baseline. Accept both with **Also accept this version**
(`review_page` with `action: "variant"`), then make the test deterministic.

A snapshot known to differ between runs is marked unstable, which is a finding rather than a hint: `unstable: "runs"`
in `get_build` when `visualci test --runs N` found it, and `unstable: "rerun"` when another build of the same commit,
name and environment had other content for it, marked in both builds. A snapshot unchanged from its baseline counts as
the baseline's content; two changed versions count as the same only when they're identical. Like the hint, it never
changes a build's result.

## When a change is flaky or unstable

A change marked **unstable** came out differently in two captures of the same commit, so its test isn't steady yet.
One marked **flaky?** may not be steady. To find out, re-run the CI job on the same commit: VisualCI compares the
rerun's build with the first and marks each snapshot that came out differently as unstable, in both builds. Neither
mark approves or ignores anything.

When the two captures show what likely happened, VisualCI says so: in the unstable pill's (?), in `unstable_fix` from
`get_snapshot`, and in the check. Today it recognises an image that hadn't loaded when one capture was taken.

How to capture again depends on what takes the screenshots:

| What takes them | How to capture again |
| --- | --- |
| VisualCI's Playwright, Cypress or Storybook client | Nothing to add. Each screenshot is taken until two in a row match, and one that never settles is marked unstable. |
| Your own script | Take each screenshot [once the page stops changing](#take-a-screenshot-when-the-page-has-stopped-changing). To catch the rest in one job, run `visualci test --runs 2 --upload -- <command>`. |
| A mobile app | Run `visualci test --runs 2 --upload -- <command>` around the test command, and mask the [parts that differ on every run](https://visualci.com/docs/screenshots/mobile.md#parts-that-differ-on-every-run). |
| PDFs | Run the tests twice and compare the output with `visualci compare-runs <dir1> <dir2>`. Mask the [dates and times the PDF prints](https://visualci.com/docs/pdfs.md#fingerprints). |

`visualci test --runs 2` runs the command twice, marks each snapshot that differed as unstable, and sends the last
run. It takes twice as long, so use it while you look for the cause.

## Fonts

Text is most of a screenshot, and fonts are the most common difference between machines.

- **Self-host web fonts.** Serve the font files with the app instead of loading them from Google Fonts or another CDN,
  so a slow or blocked request can't fall back to another font.
- **Wait for them.** `document.fonts.ready` resolves when the fonts the page uses have loaded. Take the screenshot
  after it.
- **Pin the machine.** System fonts, emoji and font rendering differ between operating systems and between versions of
  the same one. Take screenshots in a pinned Docker image (for example `mcr.microsoft.com/playwright:v1.65.0-noble`,
  matching your Playwright version) rather than whatever the CI runner has today. Install any font the app relies on
  (`fonts-noto-color-emoji` for emoji) in that image.

## Motion

Turn on reduced motion (`prefers-reduced-motion: reduce`), so a well-behaved app skips its own animations, then
turn off what's left with CSS:

```css
*, *::before, *::after {
  animation-duration: 0s !important;
  animation-delay: 0s !important;
  transition-duration: 0s !important;
  transition-delay: 0s !important;
  caret-color: transparent !important;
}
```

Zero durations end each animation at once, rather than leaving it wherever it was when the screenshot was taken.

CSS doesn't stop a GIF, a video or a canvas:

- **GIFs:** serve a still image in their place in tests (a route that answers `*.gif` with a PNG of the first frame),
  or hide them.
- **Videos:** pause each one on a fixed frame, and wait for that frame to load:
  `video.pause(); video.currentTime = 0`. A `poster` image with `preload="none"` is simpler still.
- **Canvases and WebGL:** pin the data they draw, the clock they animate by, and the random numbers they use, or hide
  them.

## Time

Pin the clock to a fixed instant, so "today", "3 minutes ago", copyright years and countdowns render the same on
every run. Pin the timezone and locale too: the same instant is a different date in Auckland and in London, and
`1,000.50` is `1.000,50` in Germany.

Pin a time of day that's far from midnight in every timezone your tests use, so a date never depends on which side of
midnight the run lands.

## Randomness and data

Seed everything random: generated test data (`faker.seed(1)`), shuffled lists, random avatars and colours, and
`Math.random` itself (replace it with a seeded generator before the app loads; the recipes below do this). Create
test records in the same order with the same values, so IDs and sort orders don't move between runs.

## Network

A screenshot should depend only on the code under test:

- answer the app's API calls from fixtures, or from a test server seeded the same way every run;
- block third-party requests (analytics, chat widgets, ads, maps, embeds), which load late or not at all, and change
  without warning;
- wait for the network to go quiet, and for lazy images to load, before the screenshot.

## Viewport and pixels

Fix the viewport's width and height, and the device pixel ratio (1, unless you're testing high-density screens on
purpose: a screenshot from a Retina laptop is twice the size of one from CI). Hide scrollbars, which differ between
operating systems and appear only when content overflows. Hide the text cursor, and move the mouse away from
anything with a hover state.

### Steady rasterising

Chromium rasterises on the GPU, in tiles and on several threads, so the anti-aliased edges of rounded corners, borders
and small SVG icons can come out a shade different from one run to the next on the same machine: a handful of pixels,
one colour step off, with nothing else changed. Launch it with software rasterising on one thread, one colour profile
and greyscale text, and those edges come out the same every run:

```ts
// playwright.config.ts
use: {
  launchOptions: {
    args: [
      '--disable-gpu',
      '--force-color-profile=srgb',
      '--disable-partial-raster',
      '--disable-skia-runtime-opts',
      '--disable-lcd-text',
      '--font-render-hinting=none',
      '--num-raster-threads=1',
    ],
  },
},
```

The same flags work with `chromium.launch({ args })` and Puppeteer's `launch({ args })`. Switching them on changes
every screenshot slightly once (greyscale text instead of subpixel text), so approve that build as the new baseline.

### Scroll position

A test that scrolls an element into view before the screenshot gets a different scroll position on each run when the
page is still laying out: a banner appearing, an image loading above the element, a font arriving late. Both the
window and any box that scrolls inside the page move, so the whole screenshot shifts by a few pixels. Wait for the
page to stop changing (fonts loaded, no more layout), then scroll, then take the screenshot. Scroll the window back to
the top first, so the starting point is the same every time:

```js
await page.evaluate(() => document.fonts.ready)
// ... wait until the page stops changing ...
await page.evaluate((selector) => {
  window.scrollTo(0, 0)
  document.querySelector(selector).scrollIntoView({ block: 'center', behavior: 'instant' })
}, '#signature')
```

## Playwright

Most of this is configuration. In `playwright.config.ts`:

```ts
import { defineConfig } from '@playwright/test'

export default defineConfig({
  use: {
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 1,
    timezoneId: 'UTC',
    locale: 'en-US',
    colorScheme: 'light',
    reducedMotion: 'reduce',
  },
})
```

Then a fixture that pins the clock and `Math.random`, blocks third parties and waits before each screenshot:

```ts
// tests/fixtures.ts
import { test as base, type Page } from '@playwright/test'

export const test = base.extend({
  page: async ({ page }, use) => {
    await page.clock.install({ time: new Date('2026-01-15T12:00:00Z') })
    await page.addInitScript(() => {
      let seed = 1
      Math.random = () => {
        seed = (seed + 0x6d2b79f5) | 0
        let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296
      }
    })
    // Abort everything but the app under test (change localhost to its host).
    await page.route(/^https?:\/\/(?!localhost[:/])/, (route) => route.abort())
    await use(page)
  },
})

export async function screenshot(page: Page, name: string) {
  await page.evaluate(() => document.fonts.ready)
  await page.waitForLoadState('networkidle')
  await page.addStyleTag({ content: '::-webkit-scrollbar { display: none } html { scrollbar-width: none }' })
  await page.mouse.move(0, 0)
  await page.screenshot({ path: `screenshots/${name}.png`, fullPage: true, animations: 'disabled', caret: 'hide' })
}
```

`animations: 'disabled'` finishes CSS animations and transitions (and cancels infinite ones) just for the
screenshot. To hide one element that can't be made stable, pass `mask: [page.locator('.live-chart')]`.

`page.clock.install` starts the page's clock at that instant and lets it run, so the app's timers still fire and a
page that shows seconds still shows the same ones. To stop time altogether (a clock that ticks every millisecond),
call `page.clock.pauseAt(...)` after it, and move time on with `page.clock.runFor(1000)` when the app needs a timer to
fire.

## Cypress

In `cypress.config.js`, fix the viewport and turn on reduced motion and a pixel ratio of 1 in Chrome:

```js
const { defineConfig } = require('cypress')

module.exports = defineConfig({
  screenshotOnRunFailure: false,
  e2e: {
    viewportWidth: 1280,
    viewportHeight: 800,
    setupNodeEvents(on) {
      on('before:browser:launch', (browser, launchOptions) => {
        if (browser.family === 'chromium') {
          launchOptions.args.push('--force-prefers-reduced-motion', '--force-device-scale-factor=1', '--hide-scrollbars')
        }
        return launchOptions
      })
    },
  },
})
```

Run it with the timezone pinned, since Cypress's browser uses the machine's: `TZ=UTC npx --no-install cypress run --browser chrome`.

In `cypress/support/e2e.js`, pin the clock, seed `Math.random` and block third parties before every test (change
`localhost` to the app's host):

```js
beforeEach(() => {
  cy.clock(Date.UTC(2026, 0, 15, 12), ['Date'])
  cy.intercept({ url: /^https?:\/\/(?!localhost[:/])/ }, { statusCode: 204, body: '' })
  cy.on('window:before:load', (win) => {
    let seed = 1
    win.Math.random = () => {
      seed = (seed * 16807) % 2147483647
      return (seed - 1) / 2147483646
    }
  })
})

Cypress.Commands.add('stableScreenshot', (name) => {
  cy.document().its('fonts.status').should('equal', 'loaded')
  cy.document().then((doc) => {
    const style = doc.createElement('style')
    style.textContent = '*, *::before, *::after { animation-duration: 0s !important; transition-duration: 0s !important; caret-color: transparent !important }'
    doc.head.appendChild(style)
  })
  cy.screenshot(name, { capture: 'fullPage' })
})
```

`cy.clock(now, ['Date'])` pins only `Date`, so the app's own timers still run. `cy.screenshot` already pauses timers
and animations while it captures (`disableTimersAndAnimations`, on by default). Answer API calls with
`cy.intercept('GET', '/api/**', { fixture: '…' })`.

## Storybook

[`@visualci-com/storybook`](https://visualci.com/docs/screenshots/storybook.md) shoots every story with these settings already: the viewport,
time zone, locale, reduced motion, a fixed `Date`, a seeded `Math.random` and the steady rasterising flags. Seed the
data your stories make up yourself.

## Vitest browser mode

Seed `Math.random` in a setup file, before each test rather than once. Each test then gets the same numbers whatever
ran before it, and a test that draws with random numbers (a WebGL volume renderer filling its jitter texture, a
generated data set) draws the same pixels every run:

```js
// vitest.setup.js, listed in test.setupFiles
import { beforeEach } from 'vitest'

beforeEach(() => {
  let seed = 1
  Math.random = () => {
    seed = (seed + 0x6d2b79f5) | 0
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
})
```

To send the images a test already compares with its own references, write each one to a folder from the test, with
`commands.writeFile` from `vitest/browser`. The browser can't write files itself: the command runs on the Vitest
server, which resolves the path from the project root (since Vitest 3.2) and needs write access (`api.allowWrite`).
Name each image after its test, so the name stays put when tests are added or reordered:

```js
import { commands } from 'vitest/browser'
import { expect } from 'vitest'

export async function saveImage(dataUrl) {
  const name = expect.getState().currentTestName.replace(/[^A-Za-z0-9._-]+/g, '-')
  await commands.writeFile(`screenshots/${name}.png`, dataUrl.slice(dataUrl.indexOf(',') + 1), 'base64')
}
```

Run WebGL tests on the same rendering path every time. On CI that's Chromium with SwiftShader, its software GPU,
which draws the same on every run; a machine with a real GPU draws differently, so compare CI's images with CI's.

## jest-image-snapshot

`toMatchImageSnapshot` writes `__image_snapshots__/<test file>-<test name>-<n>-snap.png`. To send every image to
VisualCI, run the tests with `-u` in the job that uploads, so each file is that commit's own render (on CI, or with
`--ci`, a missing snapshot fails instead of being written). Upload the snapshot folders, not `__diff_output__`:

```sh
npx --no-install vitest run -u     # or: npx --no-install jest -u
visualci upload --threshold 0.1 test/__image_snapshots__
```

The `<n>` counts calls within a test, so give images a name of their own (`customSnapshotIdentifier`) when a test
takes several and their order can change. Load fonts from files in the repository, not from the system, so CI and a
laptop lay out text the same way. `failureThreshold` decides only whether the test passes; VisualCI compares with
its own `--threshold`, so a change the tests let through still shows up for review.

## pytest-mpl

pytest-mpl writes every figure without comparing when it's given `--mpl-generate-path`:

```sh
pytest -m mpl_image_compare --mpl --mpl-generate-path=screenshots
visualci upload --threshold 0.1 screenshots
```

Matplotlib's text depends on its FreeType build and its version, so pin `matplotlib` (and the libraries that place
what it draws: `pyproj` and PROJ, `cartopy`, GMT) in the lockfile, and update them in a PR of their own. A projection
library's minor release can move every gridline. Seed NumPy (`np.random.default_rng(0)`) in each test that draws
random data, and cache downloaded data (Natural Earth, remote grids) so a changed upstream file can't change a
figure. With `pytest-randomly` installed, pass `-p no:randomly`: it reseeds `random`, NumPy and Faker before each
test with a new seed on every run.

## pytest-playwright

Set the context's options once, with pytest-playwright's `browser_context_args` fixture, and pin the clock and
randomness in an init script:

```python
# conftest.py
import pytest

SEED_RANDOM = """
let seed = 1
Math.random = () => {
  seed = (seed + 0x6d2b79f5) | 0
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296
}
"""

@pytest.fixture(scope="session")
def browser_context_args(browser_context_args):
    return {
        **browser_context_args,
        "viewport": {"width": 1280, "height": 800},
        "device_scale_factor": 1,
        "timezone_id": "UTC",
        "locale": "en-US",
        "reduced_motion": "reduce",
    }

@pytest.fixture
def page(page):
    page.clock.install(time="2026-01-15T12:00:00Z")
    page.add_init_script(SEED_RANDOM)
    page.route("**/*", lambda route: route.continue_()
               if route.request.url.startswith("http://localhost") else route.abort())
    return page

def screenshot(page, name):
    page.evaluate("document.fonts.ready")
    page.wait_for_load_state("networkidle")
    page.mouse.move(0, 0)
    page.screenshot(path=f"screenshots/{name}.png", full_page=True, animations="disabled", caret="hide")
```

For a documentation site (Sphinx, MkDocs), build it once and serve the built files, rather than screenshotting a dev
server that rebuilds while you look.

## Take a screenshot when the page has stopped changing

Playwright's `toHaveScreenshot` takes screenshots until two in a row match. `page.screenshot` takes one, so a chart
still drawing or a list still loading is caught halfway. Do the same yourself:

```ts
import { writeFile } from 'node:fs/promises'

export async function steadyScreenshot(page, path, tries = 5) {
  let previous
  for (let i = 0; i < tries; i++) {
    const shot = await page.screenshot({ fullPage: true, animations: 'disabled', caret: 'hide' })
    if (previous?.equals(shot)) return writeFile(path, shot)
    previous = shot
    await page.waitForTimeout(200)
  }
  console.warn(`${path}: still changing after ${tries} screenshots`)
  await writeFile(path, previous)
}
```

A page that is still changing after five tries changes on its own (a ticking counter, an autoplaying carousel): pin
it, or leave it out.

## Then

- Give each browser and operating system its own baseline with `--platform`: see [Platforms](https://visualci.com/docs/screenshots.md#platforms).
- Set a small [threshold](https://visualci.com/docs/screenshots.md#thresholds) for anti-aliasing.
- Send the screenshots: [Playwright](https://visualci.com/docs/screenshots/playwright.md), [Cypress](https://visualci.com/docs/screenshots/cypress.md), or any
  folder of PNGs with `visualci upload`.

This skill is the page https://visualci.com/docs/screenshots/deterministic.md. All of VisualCI's documentation: https://visualci.com/llms.txt
