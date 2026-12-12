// A steady screenshot of a page, queued for VisualCI. Only types come from Playwright here (`import type`, erased
// when built), which is why @playwright/test can be an optional peer: the Storybook runner uses this module with
// `playwright` and no test runner.

import { captureMeta, platformFor, queue, steady } from '@visualci-com/core'
import { settleImages } from '@visualci-com/core/browser'
import type { Locator, Page } from '@playwright/test'

export interface ScreenshotOptions {
  /** The whole scrollable page (the default), or `false` for the viewport only. */
  fullPage?: boolean
  /**
   * What to cover with a solid box, so content that changes on every run (a time, an avatar, a chart fed live data)
   * isn't a change: CSS selectors or locators.
   */
  mask?: Array<string | Locator>
  /** How different a pixel's colour must be to count, 0 to 1 (the project's setting by default). */
  threshold?: number
  /** Where it ran, with its own baseline: the browser and OS by default (`chromium-linux`). */
  platform?: string
  /** CSS applied only while the screenshot is taken. */
  css?: string
  /** Wait until the network has been quiet for half a second first (a page that polls never is). */
  waitForNetworkIdle?: boolean
  /**
   * Take screenshots until two in a row match, and send the steady one (the default). `false` takes one: a little
   * faster, but a page still loading can then show as a change.
   */
  settle?: boolean
}

/** Scrollbars differ between machines and appear mid-run: they're hidden for the screenshot. */
const STEADY_CSS = '::-webkit-scrollbar { display: none !important } html { scrollbar-width: none !important }'

/**
 * Chromium's launch flags for anti-aliased edges that come out the same every run: software rasterising on one
 * thread, one colour profile and greyscale text (https://visualci.com/docs/screenshots/deterministic/).
 */
export const STEADY_CHROMIUM_ARGS = [
  '--disable-gpu',
  '--force-color-profile=srgb',
  '--disable-partial-raster',
  '--disable-skia-runtime-opts',
  '--disable-lcd-text',
  '--font-render-hinting=none',
  '--num-raster-threads=1',
]

/**
 * Take a screenshot once the page is steady and queue it for VisualCI: fonts and images loaded (lazy images too), the
 * pointer out of the way, CSS animations and transitions finished, the text cursor and scrollbars hidden. Screenshots
 * are taken until two in a row match (`settle`), and the snapshot's meta says when that took more than two. Returns the
 * queued file's path.
 */
export async function screenshot(page: Page, name: string, options: ScreenshotOptions = {}): Promise<string> {
  await page.evaluate(() => document.fonts.ready)
  await page.evaluate(settleImages, 10_000)
  if (options.waitForNetworkIdle) await page.waitForLoadState('networkidle')
  // A pointer left over a link or button shows its hover state in one run and not the next.
  await page.mouse.move(0, 0)
  const mask = (options.mask ?? []).map((m) => (typeof m === 'string' ? page.locator(m) : m))
  const take = () =>
    page.screenshot({
      fullPage: options.fullPage ?? true,
      animations: 'disabled',
      caret: 'hide',
      mask,
      style: `${STEADY_CSS}\n${options.css ?? ''}`,
    })
  const captured = await steady(take, options.settle ?? true)
  const browser = page.context().browser()?.browserType().name() ?? 'chromium'
  const meta = captureMeta(captured)
  return queue(
    {
      name,
      platform: options.platform ?? platformFor(browser),
      threshold: options.threshold,
      ...(Object.keys(meta).length ? { meta } : {}),
    },
    captured.image,
  )
}

export interface StabilizeOptions {
  /** The moment `Date` always returns. Timers still run, so animations and debounces finish. */
  time?: Date | string | number
  /** The seed for `Math.random`. */
  seed?: number
}

/**
 * Pin what changes between runs before the page loads: `Date` returns one moment, and `Math.random` is seeded. Call
 * it before `page.goto`. Network calls to other sites are the app's to block (`page.route`).
 */
export async function stabilize(page: Page, options: StabilizeOptions = {}): Promise<void> {
  await page.clock.setFixedTime(new Date(options.time ?? '2026-01-15T12:00:00Z'))
  await page.addInitScript((initial: number) => {
    let seed = initial
    // mulberry32: the same sequence on every run
    Math.random = () => {
      seed = (seed + 0x6d2b79f5) | 0
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296
    }
  }, options.seed ?? 1)
}
