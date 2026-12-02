// VisualCI's own screenshots: the landing page, the docs home and the app, against a server seeded with
// `visualci-server task screenshots:seed` (server/src/tasks/screenshots_seed.rs). Each page is taken at 1440 and 390 px
// wide, light and dark, as `<page>/<width>-<theme>.png` under the output folder, for `visualci upload`.
//
//   node capture.mjs [--base-url http://127.0.0.1:5151] [--out out/shots] [--only <substring>]
//
// Pages must come out the same on every run of unchanged code (`node stable.mjs` checks): the browser's clock is frozen
// at the seed's NOW, animations and transitions are off, and each shot waits for the network, fonts and images.
import { mkdir } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { chromium } from 'playwright'

import { EMAIL, NOW, pages } from './pages.mjs'

const NO_MOTION = `*, *::before, *::after {
  animation: none !important; transition: none !important; caret-color: transparent !important;
  scroll-behavior: auto !important;
}`

function args() {
  const out = { baseUrl: 'http://127.0.0.1:5151', out: 'out/shots', only: null }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, '').replace(/-(\w)/g, (_, c) => c.toUpperCase())
    if (!(key in out)) throw new Error(`unknown option ${argv[i]}`)
    out[key] = argv[++i]
  }
  return out
}

async function settle(page) {
  await page.waitForLoadState('networkidle')
  // Lazy images below the fold (or hidden by the other theme) never load on their own: load them all now, so a full-page
  // shot doesn't catch them half-loaded.
  const pending = await page.evaluate(async () => {
    await document.fonts.ready
    const waits = [...document.images].map((img) => {
      img.loading = 'eager'
      if (img.complete) return null
      return new Promise((resolve) => {
        img.addEventListener('load', resolve, { once: true })
        img.addEventListener('error', resolve, { once: true })
      })
    })
    const timeout = new Promise((resolve) => setTimeout(() => resolve('timeout'), 10_000))
    const result = await Promise.race([Promise.all(waits), timeout])
    return result === 'timeout' ? [...document.images].filter((i) => !i.complete).map((i) => i.src) : []
  })
  if (pending.length) throw new Error(`images still loading after 10s: ${pending.join(', ')}`)
  await page.waitForLoadState('networkidle')
  // Loading states that outlast network idle (a query retrying) would make a flaky shot: wait them out.
  await page.waitForFunction(() => !document.querySelector('.spinner, .skeleton, [aria-busy="true"]'), null, { timeout: 15_000 })
  // Two frames, so layout after the last image or font has painted.
  await page.evaluate(
    () =>
      new Promise((r) => {
        requestAnimationFrame(() => requestAnimationFrame(r))
        setTimeout(r, 1000)
      }),
  )
}

/** A full-page shot stitches the page as if the viewport were the whole page tall, so a sticky bar (the settings page's
 * Save bar, the review bar) is drawn wherever the first viewport ended, over the content there. Sticky elements become
 * static (they stay in the flow, at their own place in the page) and fixed ones absolute, so nothing covers anything. */
async function unstick(page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll('body *')) {
      const pos = getComputedStyle(el).position
      if (pos === 'sticky') el.style.setProperty('position', 'static', 'important')
      else if (pos === 'fixed') el.style.setProperty('position', 'absolute', 'important')
    }
  })
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
}

async function main() {
  const opts = args()
  // Software rasterising on one thread, one colour profile and greyscale text: with the GPU and partial raster, small SVG
  // icons came out a few pixels different from run to run.
  const browser = await chromium.launch({
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {}),
    args: [
      '--disable-gpu',
      '--force-color-profile=srgb',
      '--disable-partial-raster',
      '--disable-skia-runtime-opts',
      '--disable-lcd-text',
      '--font-render-hinting=none',
      '--num-raster-threads=1',
    ],
  })
  const contexts = new Map()
  async function context(variant, signedIn, scale = 1) {
    const key = `${variant}/${signedIn}/${scale}`
    if (contexts.has(key)) return contexts.get(key)
    const [width, theme] = variant.split('-')
    const ctx = await browser.newContext({
      baseURL: opts.baseUrl,
      viewport: { width: Number(width), height: 900 },
      deviceScaleFactor: scale,
      colorScheme: theme,
      reducedMotion: 'reduce',
      locale: 'en-US',
      timezoneId: 'UTC',
    })
    // The site's figures come from VisualCI's own production gallery, which changes when its screenshots are approved:
    // a screenshot of them would follow production. Each is refused here, so the page shows its description in their
    // place, the same every run.
    await ctx.route('https://app.visualci.com/g/**', (route) => route.fulfill({ status: 404, body: '' }))
    await ctx.addInitScript((css) => {
      document.addEventListener('DOMContentLoaded', () => {
        const style = document.createElement('style')
        style.textContent = css
        document.head.appendChild(style)
      })
    }, NO_MOTION)
    // The clock reads NOW, without Playwright's fake timers: those also take over requestAnimationFrame and
    // setTimeout, which the app and the waits below need running.
    await ctx.addInitScript((now) => {
      const fixed = new Date(now).getTime()
      const RealDate = Date
      class FixedDate extends RealDate {
        constructor(...args) {
          super(...(args.length ? args : [fixed]))
        }
        static now() {
          return fixed
        }
      }
      globalThis.Date = FixedDate
    }, NOW)
    if (signedIn) {
      const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
      if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    }
    contexts.set(key, ctx)
    return ctx
  }

  let count = 0
  for (const [name, target, signedIn, variants] of pages()) {
    if (opts.only && !name.includes(opts.only)) continue
    // Each screenshot at 1x (the baseline VisualCI compares). The app's, which the public gallery publishes, again at 2x
    // (`<variant>-2x`) for high-density screens: visualci.com's own pages use it in their srcset.
    const scales = name.startsWith('app/') ? [1, 2] : [1]
    for (const [variant, scale] of variants.flatMap((v) => scales.map((x) => [v, x]))) {
      const ctx = await context(variant, signedIn, scale)
      const page = await ctx.newPage()
      const api = async (path) => {
        const res = await ctx.request.get(path)
        if (!res.ok()) throw new Error(`${path}: HTTP ${res.status()}`)
        return res.json()
      }
      const path = typeof target === 'function' ? await target(api) : target
      const response = await page.goto(path, { waitUntil: 'load' })
      if (!response || response.status() >= 400) throw new Error(`${name}: ${path} gave HTTP ${response?.status()}`)
      await settle(page)
      await unstick(page)
      const file = join(opts.out, `${name}/${variant}${scale === 2 ? '-2x' : ''}.png`)
      await mkdir(dirname(file), { recursive: true })
      await page.screenshot({ path: file, fullPage: true, animations: 'disabled', caret: 'hide' })
      await page.close()
      count++
    }
  }
  await browser.close()
  console.log(`${count} screenshots in ${opts.out}`)
}

main().catch((e) => {
  console.error(e)
  process.exit(1)
})
